//! Reading the user's mail. A use case of its own rather than part of a chat, so that a timer can
//! also call it one day. Mail is read when it's asked for, and never stored.
//!
//! What signs in to accounts is hidden by [`Email`] itself (`friday_domain::mail`).

use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use async_trait::async_trait;
use friday_domain::integrations::{Account, IntegrationState};
use friday_domain::mail::{Email, MailQuery};

use crate::integrations::Toolbox;

/// One account's mail. It can only be read.
#[async_trait]
pub trait Mailbox: Send + Sync {
    /// The newest that match, with their first words.
    async fn find(&self, query: &MailQuery) -> Result<Matches>;
    /// One email with all its text.
    async fn read(&self, id: &str) -> Result<Email>;
}

/// What one account answers.
#[derive(Debug, Default)]
pub struct Matches {
    pub mail: Vec<Email>,
    pub held_back: Option<HeldBack>,
    /// There can be more that match: there were too many to look through.
    pub stopped_early: bool,
    /// The program that has the mail was closed until now, so it may not have the newest yet.
    pub just_opened: bool,
}

/// Emails that match, and that the account doesn't let Friday read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldBack {
    /// It doesn't always count them all.
    pub at_least: usize,
    /// In words, such as "a suspicious sender".
    pub why: Vec<String>,
}

impl Matches {
    /// What the user should know, so that the answer doesn't look complete when it isn't.
    fn notes(&self) -> Vec<String> {
        let mut notes = Vec::new();
        if let Some(HeldBack { at_least, why }) = &self.held_back {
            let because = match why.is_empty() {
                true => String::new(),
                false => format!(" ({})", why.join(", ")),
            };
            notes.push(format!(
                "at least {at_least} more matched that Friday isn't allowed to read{because}; the user can look in \
                 their mail"
            ));
        }
        if self.stopped_early {
            notes.push("not everything was looked through; dates or other words would narrow it down".into());
        }
        if self.just_opened {
            notes.push("Mail was closed and has just been opened, so the newest emails may not be there yet".into());
        }
        notes
    }
}

#[derive(Debug, Default)]
pub struct FoundMail {
    /// Newest first.
    pub mail: Vec<(Account, Email)>,
    /// The accounts that couldn't be searched, and why.
    pub problems: Vec<(Account, String)>,
    /// What's missing from the accounts that were.
    pub notes: Vec<(Account, String)>,
}

pub struct MailService {
    toolbox: Arc<Toolbox>,
}

impl MailService {
    pub fn new(toolbox: Arc<Toolbox>) -> Self {
        Self { toolbox }
    }

    /// Looks in one account, or in all that are connected. One that fails doesn't hide what the
    /// others found.
    pub async fn find(&self, account: Option<Account>, query: &MailQuery) -> Result<FoundMail> {
        let mut found = FoundMail::default();
        for (account, mailbox) in self.mailboxes(account)? {
            match mailbox.find(query).await {
                Ok(matches) => {
                    let notes = matches.notes().into_iter().map(|note| (account, note));
                    found.notes.extend(notes);
                    found
                        .mail
                        .extend(matches.mail.into_iter().map(|email| (account, email)));
                }
                Err(err) => found.problems.push((account, format!("{err:#}"))),
            }
        }
        found.mail.sort_by_key(|(_, email)| std::cmp::Reverse(email.at));
        found.mail.truncate(query.most());
        match (found.mail.is_empty(), found.problems.first()) {
            (true, Some((account, problem))) => bail!("couldn't search {account}: {problem}"),
            _ => Ok(found),
        }
    }

    pub async fn read(&self, account: Account, id: &str) -> Result<Email> {
        let (_, mailbox) = self.mailboxes(Some(account))?.remove(0);
        let email = mailbox.read(id).await;
        email.with_context(|| format!("couldn't read that email from {account}"))
    }

    /// Whether the user's Outlook mail is the account that Friday reads in the Mail app.
    pub fn outlook_is_in_mail(&self) -> bool {
        let chosen = self
            .toolbox
            .connected(Account::Mail)
            .and_then(|mail| mail.mail_account.clone());
        chosen.is_some_and(|chosen| chosen.is_outlook)
    }

    /// Whether Friday reads an account in the Mail app.
    pub fn has_mail_app(&self) -> bool {
        self.toolbox.connected(Account::Mail).is_some()
    }

    /// At least one.
    fn mailboxes(&self, wanted: Option<Account>) -> Result<Vec<(Account, Arc<dyn Mailbox>)>> {
        let all = self.toolbox.mailboxes();
        let of = |wanted: Account| all.iter().find(|(account, _)| *account == wanted).cloned();
        let open = match wanted {
            None => all.clone(),
            Some(Account::Outlook) if self.outlook_is_in_mail() => {
                of(Account::Outlook).or_else(|| of(Account::Mail)).into_iter().collect()
            }
            Some(wanted) => of(wanted).into_iter().collect(),
        };
        match open.is_empty() {
            true => Err(self.why_none(wanted)),
            false => Ok(open),
        }
    }

    /// For the model, which passes it on.
    fn why_none(&self, wanted: Option<Account>) -> anyhow::Error {
        // One that's connected and has no mailbox isn't the same as one that isn't connected.
        let without_mail = |account: &Account| {
            let stands_in = *account == Account::Mail && self.outlook_is_in_mail();
            let asked = wanted.is_none_or(|wanted| wanted == *account || (wanted == Account::Outlook && stands_in));
            self.toolbox.connected(*account).filter(|_| asked && account.has_mail())
        };
        let connected: Vec<_> = Account::ALL.iter().filter_map(without_mail).collect();
        let failing = connected.iter().find(|one| one.state() == IntegrationState::Failing);
        if let Some(failing) = failing {
            let problem = failing.problem.as_deref().unwrap_or_default();
            return anyhow!("`{}` is connected, but it isn't working: {problem}", failing.name);
        }
        if connected.iter().any(|one| one.name == Account::Outlook.integration()) {
            return anyhow!(
                "Outlook is connected with a link that has only the calendar, not the mail. To add the mail, the user \
                 can let Friday read it from the Mail app, if Friday runs on a Mac that has the account there: \
                 Settings → Connections → Mail on this Mac, or `friday integrations connect mail`. The calendar stays \
                 connected as it is"
            );
        }
        let which = wanted.unwrap_or(Account::Google);
        anyhow!(
            "no mail is connected; the user can connect it in Settings → Connections, or with `friday integrations \
             connect {which}`"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use friday_domain::Timestamp;
    use friday_domain::integrations::{Integration, MailAccount};
    use friday_domain::mail::ReceivedEmail;

    struct Pretend(Result<&'static str, &'static str>);

    #[async_trait]
    impl Mailbox for Pretend {
        async fn find(&self, _query: &MailQuery) -> Result<Matches> {
            let subject = self.0.map_err(|err| anyhow!(err))?;
            let email = |day: u32| {
                Email::new(ReceivedEmail {
                    id: day.to_string(),
                    from: "someone".into(),
                    to: "me".into(),
                    subject: format!("{subject} {day}"),
                    at: Timestamp::parse(&format!("2027-01-0{day}T00:00:00Z")).unwrap(),
                    unread: false,
                    text: String::new(),
                    link: None,
                })
            };
            Ok(Matches {
                mail: vec![email(1), email(3)],
                held_back: Some(HeldBack {
                    at_least: 2,
                    why: vec!["encrypted".into()],
                }),
                stopped_early: subject == "many",
                just_opened: false,
            })
        }
        async fn read(&self, _id: &str) -> Result<Email> {
            bail!("no such email")
        }
    }

    fn query(most: usize) -> MailQuery {
        MailQuery::new("", None, Some(most)).unwrap()
    }

    /// As it's remembered when the user connects it.
    fn connected(account: Account, mail: Option<bool>) -> Integration {
        let mut integration = Integration::new(account.integration());
        integration.connect(Timestamp::parse("2027-01-01T00:00:00Z").unwrap());
        if let Some(is_outlook) = mail {
            integration.choose_mail_account(MailAccount {
                id: "school".into(),
                name: "School".into(),
                is_outlook,
            });
        }
        integration
    }

    #[tokio::test]
    async fn outlook_with_only_its_calendar_says_how_to_add_the_mail() {
        let toolbox = Arc::new(Toolbox::default());
        let service = MailService::new(toolbox.clone());
        let why = |found: Result<FoundMail>| found.unwrap_err().to_string();
        toolbox.note(&connected(Account::Outlook, None));
        for wanted in [Some(Account::Outlook), None] {
            let said = why(service.find(wanted, &query(5)).await);
            assert!(
                said.contains("only the calendar") && said.contains("connect mail"),
                "{said}"
            );
            assert!(!said.contains("no mail is connected"), "{said}");
        }
        // Asked for another, that isn't what matters.
        let google = why(service.find(Some(Account::Google), &query(5)).await);
        assert!(google.contains("connect google"), "{google}");

        // Microsoft's sign-in has the mail, so then something else is wrong.
        let mut failing = connected(Account::Outlook, None);
        failing.failed("sign in again").unwrap();
        toolbox.note(&failing);
        let said = why(service.find(Some(Account::Outlook), &query(5)).await);
        assert!(
            said.contains("isn't working: sign in again") && !said.contains("calendar"),
            "{said}"
        );
    }

    #[tokio::test]
    async fn the_mail_app_answers_for_outlook_if_the_user_said_so() {
        let toolbox = Arc::new(Toolbox::default());
        let service = MailService::new(toolbox.clone());
        toolbox.note(&connected(Account::Outlook, None));
        toolbox.note(&connected(Account::Mail, Some(false)));
        toolbox.set_mailbox(Account::Mail, Arc::new(Pretend(Ok("from Mail"))));
        assert!(
            service.find(Some(Account::Outlook), &query(5)).await.is_err(),
            "it's another account"
        );

        toolbox.note(&connected(Account::Mail, Some(true)));
        let found = service.find(Some(Account::Outlook), &query(5)).await.unwrap();
        let [(Account::Mail, email), _] = &found.mail[..] else {
            panic!("{:?}", found.mail);
        };
        assert_eq!(email.subject, "from Mail 3");

        let mut failing = connected(Account::Mail, Some(true));
        failing.failed("Mail didn't answer").unwrap();
        let without_mailbox = Arc::new(Toolbox::default());
        without_mailbox.note(&connected(Account::Outlook, None));
        without_mailbox.note(&failing);
        let said = MailService::new(without_mailbox)
            .find(Some(Account::Outlook), &query(5))
            .await;
        let said = said.unwrap_err().to_string();
        assert!(said.contains("Mail didn't answer"), "{said}");

        // Its own comes first, if it has one.
        toolbox.set_mailbox(Account::Outlook, Arc::new(Pretend(Ok("from Microsoft"))));
        let found = service.find(Some(Account::Outlook), &query(1)).await.unwrap();
        assert_eq!(found.mail[0].0, Account::Outlook);
    }

    #[tokio::test]
    async fn finds_the_newest_first_and_says_what_is_missing() {
        let toolbox = Arc::new(Toolbox::default());
        let service = MailService::new(toolbox.clone());
        let nothing = service.find(None, &query(5)).await.unwrap_err().to_string();
        assert!(nothing.contains("friday integrations connect google"), "{nothing}");

        toolbox.set_mailbox(Account::Google, Arc::new(Pretend(Ok("hello"))));
        let found = service.find(None, &query(5)).await.unwrap();
        let ids: Vec<_> = found.mail.iter().map(|(_, email)| email.id.as_str()).collect();
        assert_eq!(ids, ["3", "1"]);
        assert_eq!(service.find(None, &query(1)).await.unwrap().mail.len(), 1);
        let [(Account::Google, note)] = &found.notes[..] else {
            panic!("{:?}", found.notes);
        };
        assert!(
            note.contains("at least 2 more") && note.contains("(encrypted)"),
            "{note}"
        );
        let err = service.read(Account::Google, "9").await.unwrap_err();
        assert!(format!("{err:#}").contains("no such email"));

        toolbox.set_mailbox(Account::Google, Arc::new(Pretend(Ok("many"))));
        assert_eq!(service.find(None, &query(5)).await.unwrap().notes.len(), 2);

        toolbox.set_mailbox(Account::Google, Arc::new(Pretend(Err("signed out"))));
        let failed = service.find(None, &query(5)).await.unwrap_err().to_string();
        assert!(failed.contains("signed out"), "{failed}");

        toolbox.remove(&Account::Google.integration());
        assert!(service.find(None, &query(5)).await.is_err());
    }
}
