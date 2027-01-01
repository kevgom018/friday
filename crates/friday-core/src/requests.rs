//! Answers requests that get exactly one reply. Each arm is thin: convert, call the use
//! case, convert back.

use std::sync::Arc;

use anyhow::{Context, Result, bail};
use friday_application::advice::Searches;
use friday_application::agent::said_by_user;
use friday_application::planning::NewTime;
use friday_application::refresh::refresh;
use friday_domain::Title;
use friday_domain::audit::AuditQuery;
use friday_domain::cloud::Seen;
use friday_domain::conversations::{ConversationQuery, PrivateSources, unfinished_question};
use friday_infrastructure::accounts::Purpose;
use friday_infrastructure::backups::PASSPHRASE;
use friday_infrastructure::cloud::{CONNECTION, PASSPHRASE_TO_TAKE_OVER};
use friday_protocol::{ActiveTurn, ClientMessage, DaemonMessage, PROTOCOL_VERSION};

use crate::convert::{backups, cloud, devices, plan::plan_reply};
use crate::permissions::Caller;
use crate::{Friday, convert};

const DEFAULT_CONVERSATIONS: u32 = 50;
const DEFAULT_AUDIT_ENTRIES: u32 = 50;

pub async fn answer(friday: &Arc<Friday>, caller: &Caller, request: ClientMessage) -> Result<DaemonMessage> {
    Ok(match request {
        ClientMessage::Status => {
            let status = friday.status().await;
            DaemonMessage::Status {
                state: status.state,
                problem: status.problem,
                provider: status.provider,
                model: status.model,
                used_up: status.used_up.into_iter().map(convert::used_up).collect(),
                unreachable: status.unreachable,
                key: status.key.map(convert::key_source),
                search_key: status.search_key.map(convert::key_source),
                backup: match caller.is_device() {
                    true => None,
                    false => friday.backups.summary().await.ok().map(backups::status),
                },
                cloud: friday
                    .cloud
                    .progress()
                    .await
                    .ok()
                    .and_then(|progress| match caller.is_device() {
                        true => cloud::status_for_device(progress),
                        false => Some(cloud::status(progress)),
                    }),
                remote: match caller.is_device() {
                    true => None,
                    false => friday.devices.view().await.ok().map(devices::remote),
                },
                planning: friday.plans.review_state().await.ok().map(convert::plan::review),
                version: env!("CARGO_PKG_VERSION").into(),
                protocol: PROTOCOL_VERSION,
            }
        }
        ClientMessage::CancelTurn { conversation } => {
            let id = friday.conversations.resolve(&conversation).await?;
            friday.turns.stop(id)?;
            DaemonMessage::Ok
        }
        ClientMessage::ListConversations {
            limit,
            search,
            include_archived,
        } => {
            let query = ConversationQuery {
                limit: limit.unwrap_or(DEFAULT_CONVERSATIONS),
                search,
                include_archived,
            };
            let found = friday.conversations.list(query).await?;
            DaemonMessage::Conversations {
                items: found.iter().map(convert::summary).collect(),
            }
        }
        ClientMessage::GetConversation { conversation } => {
            let (conversation, messages) = friday.conversations.read(&conversation).await?;
            let user_wrote: Vec<_> = said_by_user(messages.iter().map(|stored| &stored.message)).collect();
            let known_links = |answer: &str| friday.known_addresses.links_in(answer, conversation.id, &user_wrote);
            // Only what the model still sees can be carried on with.
            let seen = messages
                .iter()
                .filter(|stored| stored.seq >= conversation.context_start);
            DaemonMessage::Conversation {
                summary: convert::summary(&conversation),
                unfinished: unfinished_question(seen.map(|stored| &stored.message)),
                transcript: convert::transcript(&messages, known_links),
                active_turn: friday.turns.active(conversation.id).map(|turn| ActiveTurn {
                    text: turn.text,
                    source: turn.source.to_string(),
                }),
            }
        }
        ClientMessage::RenameConversation { conversation, title } => {
            friday.conversations.rename(&conversation, &title).await?;
            DaemonMessage::Ok
        }
        ClientMessage::ArchiveConversation { conversation, archived } => {
            friday.conversations.set_archived(&conversation, archived).await?;
            DaemonMessage::Ok
        }
        ClientMessage::DeleteConversation { conversation } => {
            let id = friday.conversations.resolve(&conversation).await?;
            friday.turns.delete_conversation(id).await?;
            DaemonMessage::Ok
        }
        ClientMessage::ListApprovals => DaemonMessage::Approvals {
            items: friday.approvals.list().iter().map(convert::approval).collect(),
        },
        ClientMessage::AnswerApproval {
            approval,
            approve,
            source,
        } => {
            friday.approvals.answer(&approval, approve, caller.signs(source))?;
            DaemonMessage::Ok
        }
        ClientMessage::ListWork { include_closed } => {
            let board = friday.work.board(include_closed).await?;
            DaemonMessage::Work {
                goals: board.goals.iter().map(convert::goal).collect(),
                tasks: board.tasks.iter().map(convert::task).collect(),
            }
        }
        ClientMessage::SaveGoal(changes) => DaemonMessage::Goal {
            goal: convert::save_goal(&friday.work, changes, &PrivateSources::default()).await?,
        },
        ClientMessage::SaveTask(changes) => DaemonMessage::Task {
            task: convert::save_task(&friday.work, changes, &PrivateSources::default()).await?,
        },
        ClientMessage::PlaceTask { task, before } => {
            let id = friday.work.resolve_task(&task).await?;
            let before = match before {
                Some(before) => Some(friday.work.resolve_task(&before).await?),
                None => None,
            };
            DaemonMessage::Task {
                task: convert::task(&friday.work.place_task(id, before).await?),
            }
        }
        ClientMessage::SortTasks { status } => {
            friday.work.sort_tasks(convert::to_task_status(status)).await?;
            DaemonMessage::Ok
        }
        ClientMessage::SuggestMilestones { goal } => {
            let agent = friday.agent().await?;
            let milestones = friday.advice.milestones(agent.models(), &goal).await?;
            DaemonMessage::Milestones {
                milestones: milestones.iter().map(convert::milestone).collect(),
            }
        }
        ClientMessage::SuggestSearches { task } => {
            let agent = friday.agent().await?;
            let Searches { theory, practice } = friday.advice.searches(agent.models(), &task).await?;
            DaemonMessage::Searches { theory, practice }
        }
        ClientMessage::FindMaterial { task, theory, practice } => {
            let (agent, web) = (friday.agent().await?, friday.web()?);
            let searches = Searches { theory, practice };
            let task = friday
                .advice
                .find_material(agent.models(), &web, &task, &searches)
                .await?;
            DaemonMessage::Task {
                task: convert::task(&task),
            }
        }
        ClientMessage::DropMaterial { task, link } => DaemonMessage::Task {
            task: convert::task(&friday.advice.drop_material(&task, &link).await?),
        },
        ClientMessage::ListSchedule {
            from,
            days,
            include_cancelled,
        } => {
            friday.plan_copy.look_soon();
            let schedule = friday.schedule.list(from.as_deref(), days, include_cancelled).await?;
            DaemonMessage::Schedule {
                events: schedule.events.iter().map(convert::event).collect(),
                routines: schedule.routines.iter().map(convert::routine).collect(),
            }
        }
        ClientMessage::SetEventBusy { event, busy } => DaemonMessage::CalendarEvent {
            event: convert::set_event_busy(&friday.schedule, &event, busy).await?,
        },
        ClientMessage::GetPlan { from, days } => {
            friday.plan_copy.look_soon();
            plan_reply(friday.plans.view(from.as_deref(), days).await)?
        }
        ClientMessage::MakePlan(limits) => plan_reply(friday.plans.make(convert::plan::to_limits(limits)).await)?,
        ClientMessage::Prepare { item } => {
            let agent = friday.agent().await?;
            plan_reply(friday.plans.prepare(agent.models(), &item).await)?
        }
        ClientMessage::EditSuggestion {
            plan,
            version,
            task,
            title,
            minutes,
        } => {
            let title = title.map(|title| Title::new(&title)).transpose()?;
            let change = (title.is_some() || minutes.is_some()).then_some((title, minutes));
            plan_reply(friday.plans.edit_suggestion(&plan, version, &task, change).await)?
        }
        ClientMessage::EditPlan {
            plan,
            version,
            block,
            start,
            minutes,
        } => {
            let time = (start.is_some() || minutes.is_some()).then_some(NewTime { start, minutes });
            plan_reply(friday.plans.edit(&plan, version, &block, time.as_ref()).await)?
        }
        ClientMessage::ApprovePlan { plan, version } => {
            plan_reply(friday.plans.approve(&plan, version, caller.known()).await)?
        }
        ClientMessage::DeclinePlan { plan, version } => {
            plan_reply(friday.plans.decline(&plan, version, caller.known()).await)?
        }
        ClientMessage::UndoPlan => plan_reply(friday.plans.undo(caller.known()).await)?,
        ClientMessage::SetPlanCalendar { on } => {
            // The same, for the sign-in that writes.
            friday.secrets.changed(Some(Purpose::CopyPlan.as_str()));
            friday.plan_copy.turn(on).await?;
            plan_reply(friday.plans.view(None, None).await)?
        }
        ClientMessage::ListLeftovers => DaemonMessage::Leftovers {
            items: friday
                .plan_copy
                .leftovers()
                .await?
                .iter()
                .map(convert::plan::leftover)
                .collect(),
        },
        ClientMessage::DeleteLeftover { block } => {
            convert::plan::cleared(friday.plan_copy.delete_leftover(&block, caller.known()).await?)
        }
        ClientMessage::AnswerLeftover {
            block,
            question,
            choice,
        } => {
            let (choice, by) = (choice.as_deref(), caller.known());
            convert::plan::cleared(friday.plan_copy.answer(&block, &question, choice, by).await?)
        }
        ClientMessage::SetBlock { block, status } => plan_reply(
            friday
                .plans
                .edit_block(&block, convert::plan::block_edit(status)?)
                .await,
        )?,
        ClientMessage::MoveBlock { block, start, minutes } => {
            plan_reply(friday.plans.move_block(&block, &NewTime { start, minutes }).await)?
        }
        ClientMessage::ListAudit {
            limit,
            before,
            conversation,
            outcome,
        } => {
            let query = AuditQuery {
                limit: limit.unwrap_or(DEFAULT_AUDIT_ENTRIES),
                before,
                conversation: match conversation {
                    Some(given) => Some(friday.conversations.resolve(&given).await?),
                    None => None,
                },
                outcome: outcome.map(convert::to_audit_outcome),
            };
            DaemonMessage::Audit {
                items: friday
                    .audit
                    .list(query)
                    .await?
                    .iter()
                    .map(convert::audit_entry)
                    .collect(),
            }
        }
        ClientMessage::GetSettings => settings(friday).await?,
        ClientMessage::UpdateSettings(changes) => {
            friday.settings.edit(&convert::settings_changes(changes)).await?;
            friday.reload();
            settings(friday).await?
        }
        ClientMessage::InitConfig => {
            if friday.settings.create_example().await? {
                friday.reload();
            }
            settings(friday).await?
        }
        ClientMessage::ReloadCredentials { name } => {
            friday.secrets.changed(name.as_deref());
            friday.backups.passphrase_changed();
            if name
                .as_deref()
                .is_none_or(|name| [CONNECTION, PASSPHRASE, PASSPHRASE_TO_TAKE_OVER].contains(&name))
            {
                friday.cloud.credentials_changed();
            }
            // `friday.toml` may have been edited too.
            friday.devices.settings_changed();
            friday.reload();
            DaemonMessage::Ok
        }
        ClientMessage::GetBackups => backups::reply(friday.backups.view().await?),
        ClientMessage::SetBackups(changes) => backups::reply(friday.backups.change(backups::changes(changes)).await?),
        ClientMessage::MakeBackup => backups::reply(friday.backups.make().await?),
        ClientMessage::ApplyRestore => {
            friday.apply_restore()?;
            DaemonMessage::Ok
        }
        ClientMessage::GetCloud => cloud::reply(friday.cloud.view().await?),
        ClientMessage::TurnOnCloud => cloud::reply(friday.cloud.turn_on().await?),
        ClientMessage::TurnOffCloud { delete } => cloud::reply(friday.cloud.turn_off(delete).await?),
        ClientMessage::CheckCloud => cloud::checked(&friday.cloud.check().await?),
        ClientMessage::FindCloud => cloud::found(friday.cloud.find().await?),
        ClientMessage::ListUnsent => cloud::unsent(friday.cloud.unsent().await?),
        ClientMessage::TakeOverCloud { seen } => {
            let taken = friday.cloud.take_over(Seen::parse(&seen)?).await?;
            friday.apply_restore()?;
            DaemonMessage::CloudTakenOver {
                aside: taken.aside,
                unsent: taken.unsent,
            }
        }
        ClientMessage::ReplaceCloud { seen, delete_first } => {
            cloud::reply(friday.cloud.replace(Seen::parse(&seen)?, delete_first).await?)
        }
        ClientMessage::ListDevices => devices::reply(friday.devices.view().await?),
        ClientMessage::PairDevice { name } => {
            let pairing = friday.devices.invite(&name).await?;
            let address = friday.devices.settings().await?.address;
            devices::pairing(&pairing, address.as_deref().context("remote access has no address")?)?
        }
        ClientMessage::CancelPairing => {
            friday.devices.cancel_pairing();
            DaemonMessage::Ok
        }
        ClientMessage::RevokeDevice { device } => devices::reply(friday.devices.revoke(&device).await?),
        ClientMessage::SetRemote(changes) => devices::reply(friday.devices.change(devices::changes(changes)).await?),
        ClientMessage::ListIntegrations => DaemonMessage::Integrations {
            items: friday
                .integrations
                .list()
                .await?
                .iter()
                .map(convert::integration_view)
                .collect(),
        },
        ClientMessage::ConnectIntegration { name } => {
            // The client has just saved its sign-in.
            friday.secrets.changed(Some(&name));
            DaemonMessage::Integration {
                integration: convert::integration_view(&friday.integrations.connect(&name).await?),
                plan_calendar: None,
            }
        }
        ClientMessage::ChooseCalendars { name, calendars } => DaemonMessage::Integration {
            integration: convert::integration_view(&friday.integrations.choose_calendars(&name, &calendars).await?),
            plan_calendar: None,
        },
        ClientMessage::ListMailAccounts => DaemonMessage::MailAccounts {
            items: friday
                .integrations
                .mail_accounts()
                .await?
                .iter()
                .map(convert::mail_account)
                .collect(),
        },
        ClientMessage::ChooseMailAccount { account, is_outlook } => DaemonMessage::Integration {
            integration: convert::integration_view(
                &friday.integrations.choose_mail_account(&account, is_outlook).await?,
            ),
            plan_calendar: None,
        },
        ClientMessage::PreviewDisconnect { name } => {
            let copied = friday.integrations.before_disconnecting(&name).await?;
            let chats = match copied {
                Some(_) => friday.conversations.with_content_of(&name).await?,
                None => Vec::new(),
            };
            let copied = copied.unwrap_or_default();
            DaemonMessage::DisconnectPreview {
                events: copied.events as u32,
                with_notes: copied.with_notes as u32,
                chats: chats.iter().map(convert::summary).collect(),
                stops_plan_copy: friday.plan_copy.stops_with(&name).await?,
            }
        }
        ClientMessage::DisconnectIntegration { name } => DaemonMessage::Integration {
            integration: convert::integration_view(&friday.integrations.disconnect(&name).await?),
            plan_calendar: None,
        },
        ClientMessage::RefreshIntegration { name } => {
            let refreshed = refresh(&friday.integrations, &friday.plan_copy, &name).await?;
            DaemonMessage::Integration {
                integration: convert::integration_view(&refreshed.integration),
                plan_calendar: refreshed.plan_calendar.as_ref().map(convert::plan::calendar),
            }
        }
        ClientMessage::Chat { .. } | ClientMessage::Subscribe => {
            bail!("this message isn't a request with a single reply")
        }
    })
}

async fn settings(friday: &Friday) -> Result<DaemonMessage> {
    let loaded = friday.settings.load().await?;
    Ok(DaemonMessage::Settings {
        settings: convert::settings(&loaded, friday.settings.location(), friday.settings.exists()),
    })
}
