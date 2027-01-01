# Features

What Friday can do today, and what is coming. Each feature links to the requirements it
meets ([requirements.md](requirements.md)) and, for planned ones, the phase that
delivers it ([plan.md](plan.md)).

## The CLI and the app

Everything one client can do, the other can do (NFR-17,
[ADR 0017](decisions/0017-cli-and-app-parity.md)). This table is generated from
`crates/friday-protocol/src/capabilities.rs`, and tests check it against both clients: each command is run, and
each thing is done in the app, to see that it sends these messages.

<!-- parity table: generated -->

| You can | CLI | App | Messages |
| --- | --- | --- | --- |
| Chat with Friday, with tools, and see replies as they come | `friday chat` | Chats → New chat (⌘N) | `chat` |
| Ask one quick question | `friday ask 'what is due'` | ⌘K, type the question | `chat` |
| Carry on with a question that Friday couldn't finish answering | `friday retry`<br>`friday retry ab12` | Chats → a conversation → Carry on | `get_conversation`, `list_conversations`, `chat` |
| Stop what Friday is doing | `friday stop ab12` | Chats → Stop | `cancel_turn` |
| List and search conversations, archived ones too | `friday history`<br>`friday history exam --all -n 5` | Chats, search field, Show archived | `list_conversations` |
| Read a conversation | `friday show ab12` | Chats → a conversation | `get_conversation` |
| Continue the latest conversation, or any other | `friday chat --conversation ab12`<br>`friday chat --resume` | Chats → a conversation (the latest is on top) | `get_conversation`, `list_conversations`, `chat` |
| Rename a conversation | `friday rename ab12 'Exam prep'` | Chats → right-click a conversation, or Rename | `rename_conversation` |
| Archive a conversation and bring it back | `friday archive ab12`<br>`friday unarchive ab12` | Chats → right-click a conversation, or Archive | `archive_conversation` |
| Delete a conversation for good | `friday delete ab12 --yes` | Chats → right-click a conversation → Delete | `delete_conversation` |
| See what is waiting for a yes or no | `friday approvals` | Approvals | `list_approvals` |
| Approve or decline, whichever client the request came from | `friday approve ab12`<br>`friday decline ab12` | Approvals, and in the conversation | `answer_approval` |
| See goals and tasks, closed ones too | `friday board`<br>`friday board --all` | Work board, Show closed | `list_work` |
| Create a goal | `friday goal add 'Pass Calculus' --status active --priority high --target 2027-05-20 --notes 'Room 204' --part-of ab12` | Work board → New goal | `save_goal` |
| Edit, keep, pause, reprioritize, finish or drop a goal | `friday goal edit ab12 --title 'Pass Calculus II' --status paused --priority low --target '' --notes '' --part-of ''` | Work board → a goal | `save_goal` |
| Create a task | `friday task add 'Read chapter 7' --status todo --priority high --due 2027-01-15 --minutes 90 --goal ab12 --notes ''` | Work board → New task | `save_task` |
| Edit, keep, pause, reprioritize, finish or drop a task | `friday task edit ab12 --title 'Read' --status done --priority normal --due '' --minutes 0 --goal '' --notes ''` | Work board → a task, or drag it to another column or onto a goal | `save_task` |
| Put tasks in an order of your own, or back in order of due date and priority | `friday task place ab12 --before cd34`<br>`friday task place ab12`<br>`friday task sort todo` | Work board → drag a card up or down, or ⋯ → Move up; Sort by due date | `place_task`, `sort_tasks` |
| See events and routines, cancelled ones too | `friday schedule`<br>`friday schedule --from 2027-01-11 --days 14 --all` | Schedule, previous and next week, Show cancelled | `list_schedule` |
| Say whether an event takes up your time | `friday schedule busy ab12 yes`<br>`friday schedule busy ab12 no`<br>`friday schedule busy ab12 auto` | Schedule → an event | `set_event_busy` |
| See when Friday plans your work, and what she proposes | `friday plan` | Work board → Plan, and Schedule | `get_plan` |
| Have a plan made, with more time a day or a shorter buffer just this once | `friday plan make`<br>`friday plan make --daily 240 --buffer 6` | Work board → Plan my work | `make_plan` |
| Have Friday suggest the tasks for a goal or an exam, or how long an assignment takes | `friday plan prepare ab12` | Work board → a goal or a task without an estimate → Suggest; Schedule → an event → Prepare for this | `prepare` |
| Have Friday suggest milestones for a goal, and keep some | `friday goal milestones ab12 --keep all` | Work board → a goal → Suggest milestones | `suggest_milestones`, `save_goal` |
| Find pages to consult for a task, after seeing what will be searched for | `friday task material ab12`<br>`friday task material ab12 --theory 'limits explained' --practice 'limits exercises'` | Work board → a task → Find study material | `suggest_searches`, `find_material` |
| Take a page off a task | `friday task material ab12 --drop https://example.com/limits` | Work board → a task → the × beside a page | `drop_material` |
| Change a task that Friday suggests, or leave it out | `friday plan task ab12 --title 'Review limits' --minutes 60`<br>`friday plan task ab12 --leave-out` | Work board → Plan → a suggested task | `get_plan`, `edit_suggestion` |
| Change a proposed plan: another time or length for a block, or leave it out | `friday plan edit ab12 --start 2027-01-15T16:00 --minutes 60`<br>`friday plan edit ab12 --leave-out` | Work board → Plan → a change | `get_plan`, `edit_plan` |
| Approve or decline a proposed plan | `friday plan approve ab12-1`<br>`friday plan decline ab12-1` | Work board → Plan → Approve, Decline | `approve_plan`, `decline_plan` |
| Take back the last plan you approved | `friday plan undo` | Work board → Plan → Undo last plan | `undo_plan` |
| Have what you approve written to a calendar of your own in Google Calendar, or stop that | `friday plan calendar on --saved`<br>`friday plan calendar off` | Settings → Connections → Plan in Google Calendar | `set_plan_calendar` |
| Delete the events in Google Calendar of blocks that aren't planned any more, and answer Google if it asks | `friday plan calendar clean-up` | Settings → Connections → Plan in Google Calendar → Old events | `list_leftovers`, `delete_leftover`, `answer_leftover` |
| Say that a planned block is done, skipped or not needed, or take that back | `friday plan block ab12 done`<br>`friday plan block ab12 skipped`<br>`friday plan block ab12 dropped`<br>`friday plan block ab12 planned` | Schedule → a block | `set_block` |
| Move a planned block | `friday plan move ab12 --start 2027-01-15T16:00 --minutes 60` | Schedule → drag a block or its edge, or a block → Move | `move_block` |
| See everything Friday did, filtered and page by page | `friday audit`<br>`friday audit --outcome declined --conversation ab12 --before 40 -n 10` | Audit, filters, Show older | `list_audit` |
| See the settings and where they are | `friday settings show`<br>`friday config path` | Settings | `get_settings` |
| Change provider, provider for private content, the one for when the internet is down, model, names, persona, and how to plan | `friday settings set --provider claude --private-provider ollama --offline-provider ollama --model claude-x --fallback-models claude-y,claude-z --name Friday --user-name boss --persona ''`<br>`friday settings set --study-hours 09:00-21:00 --study-on sat=10:00-14:00 --study-on sun=off --longest-block 90 --shortest-block 30 --break 15 --daily-limit 180 --buffer 24 --suggest off` | Settings | `update_settings` |
| Create the annotated friday.toml | `friday config init` | Settings → Create friday.toml (when there is none) | `init_config` |
| Save a key in the OS keychain, for a model provider or web search | `friday auth set gemini`<br>`friday auth set tavily` | Settings → Keys → Save | `reload_credentials` |
| Remove a saved key | `friday auth remove gemini` | Settings → Keys → Remove | `reload_credentials` |
| See the integrations, how each is doing and when it last answered | `friday integrations` | Settings → Connections | `list_integrations` |
| Sign in to an account (Moodle, Google or Outlook) and connect it | `friday integrations connect moodle`<br>`friday integrations connect google`<br>`friday integrations connect outlook` | Settings → Connections → Connect, for an account | `connect_integration` |
| Connect an integration, so Friday can use it | `friday integrations connect weather`<br>`friday integrations connect moodle --saved` | Settings → Connections → Connect | `connect_integration` |
| Disconnect an integration, and see what goes with it | `friday integrations disconnect weather`<br>`friday integrations disconnect google --yes` | Settings → Connections → Disconnect | `preview_disconnect`, `disconnect_integration` |
| Choose which of an account's calendars Friday reads | `friday integrations calendars google`<br>`friday integrations calendars google --read Classes --leave-out Holidays` | Settings → Connections → Google → Choose calendars | `list_integrations`, `choose_calendars` |
| Let Friday read one account in this Mac's Mail app, and say whether it's your Outlook mail | `friday integrations connect mail`<br>`friday integrations mail --read University --outlook`<br>`friday integrations mail --read Home --not-outlook` | Settings → Connections → Mail on this Mac → Connect | `list_mail_accounts`, `choose_mail_account` |
| Refresh an integration now | `friday integrations refresh weather` | Settings → Connections → Refresh | `refresh_integration` |
| See your backups, and how the last one went | `friday backup list` | Settings → Backups | `get_backups` |
| Make an encrypted backup now | `friday backup` | Settings → Backups → Back up now | `make_backup` |
| Back up every night or stop, and choose the folder and how many to keep | `friday backup on --folder ~/Documents/Friday --keep 7`<br>`friday backup off` | Settings → Backups → Back up every night, Folder, Keep | `set_backups` |
| Choose the passphrase that backups and the cloud copy are encrypted with | `friday backup passphrase` | Settings → Backups → Choose a passphrase | `reload_credentials` |
| Go back to a backup, on this computer or another one | `friday restore friday-20270112T070000Z.tar.age` | Settings → Backups → Restore | `apply_restore` |
| See how the encrypted copy in the cloud is doing | `friday cloud` | Settings → Cloud copy | `get_cloud` |
| Get the script that prepares your Supabase project, and save the connection | `friday cloud script`<br>`friday auth set supabase` | Settings → Cloud copy → Set up | `reload_credentials` |
| Keep an encrypted copy of everything in Supabase | `friday cloud on` | Settings → Cloud copy → Keep a copy in the cloud | `turn_on_cloud` |
| Stop sending to the cloud copy, and delete it there if you want | `friday cloud off`<br>`friday cloud off --delete --yes` | Settings → Cloud copy → Keep a copy in the cloud, Delete the copy | `turn_off_cloud` |
| Download the cloud copy, and see whether it has exactly what's here | `friday cloud check` | Settings → Cloud copy → Check the copy | `check_cloud` |
| Compare the cloud copy with what's here, and write a new one with a new key | `friday cloud replace --yes`<br>`friday cloud replace --delete-first --yes` | Settings → Cloud copy → Write a new copy | `find_cloud`, `replace_cloud` |
| Go on with the cloud copy on this computer, so that the other one only reads | `friday cloud take-over --yes` | Settings → Cloud copy → Take over | `find_cloud`, `take_over_cloud` |
| See what this computer hadn't sent when another one took over | `friday cloud unsent` | Settings → Cloud copy → What wasn't sent | `list_unsent` |
| See whether your phone can reach Friday, and which devices may | `friday remote`<br>`friday devices` | Settings → Devices | `list_devices` |
| Turn remote access on or off | `friday remote on --address https://mac.example --port 7433`<br>`friday remote off` | Settings → Devices → Let my devices reach Friday | `set_remote` |
| Pair a device with a code, or take the code back | `friday devices add iPhone`<br>`friday devices cancel` | Settings → Devices → Pair a device | `pair_device`, `cancel_pairing` |
| Take a device's access away | `friday devices revoke iPhone --yes` | Settings → Devices → Revoke | `revoke_device` |
| See whether fridayd is running, and its model | `friday status` | Bottom of the sidebar | `status` |
| Start fridayd | `friday daemon start` | The screen shown when it isn't running | — |
| Watch everything Friday does, live | `friday watch` | Everywhere: chats, badges and lists update by themselves | `subscribe` |

Only in one client, on purpose:

| Client | What | Why |
| --- | --- | --- |
| CLI | `--local` | Runs Friday inside the command, for development. The app starts fridayd instead. |
| CLI | `--config`, `--socket` | Point one command at another instance. The app takes FRIDAY_CONFIG and FRIDAY_DATA_DIR. |
| CLI | `/new`, `/quit`, ids by their first letters | Ways of typing what the app does by clicking. |
| App | ⌘K palette, shortcuts, window controls | Ways of clicking what the CLI does by typing. |
| App | Light, dark or system appearance | A terminal has its own colors. |
| App | Hiding the sidebar (⌘B) | A terminal has no sidebar. |
| App | Asking before a link in an answer opens, if neither you nor a search gave it | A terminal shows the whole address of every link, and the app only its words. |
| Phone | Typing the code that pairs it | It's how a phone gets to Friday. The clients on the computer are there already. |
| Phone | Turning its notifications on or off | Only the phone can ask its owner and its maker. The computer shows which devices have them. |

<!-- end of parity table -->

## Implemented

### Planning your work

*FR-14, FR-30, FR-31, FR-32, FR-33.* Friday works out when to do the tasks that have an estimate, around your
events, routines and sleep, and proposes it. Ask her in a chat, press **Plan my work** on the work
board, or run `friday plan make`. Nothing is planned until you approve it.

- **From an exam to a plan**: open a goal and press **Suggest tasks**, an event and **Prepare for this**, or a
  task without an estimate and **Suggest an estimate** (`friday plan prepare <id>`). Friday suggests steps and
  how long they take, as part of the plan. Change them or leave them out; the rest become tasks when you
  approve. When an exam moves, its tasks move with it.
- **You decide**: move a block in the proposal, leave one out, then approve or decline the rest. You
  can undo the last plan.
- **What doesn't fit is said**, with what would help: working longer each day, finishing closer to the
  deadline, or a lower estimate.
- **It starts early enough**: one week before a deadline, or up to eight, depending on how much there
  is to do and how full those weeks are. Until then the plan says when preparing begins.
- **It follows your day**: say that a block is done, skipped or not needed, or move it. When you plan
  again, only what has to change does.
- **She looks again by herself**: every night, when something arrives from an account, and an hour after a
  block ends that you said nothing about. If the plan has to change, there's a proposal on the work board, never
  more ([ADR 0034](decisions/0034-planning-again.md)). For new exams and assignments she also suggests steps or an
  estimate, once each. What you declined doesn't come back until something is different. The status shows when she
  last did, and whether something has to wait. **Suggest how to prepare…** in Settings → Planning turns the
  suggestions off.
- **A taken time is never used twice.** Friday says what's there and offers the closest free times,
  also when you tell her about a new appointment in a chat.
- **In Google Calendar too, if you want**: off until you turn it on (Settings → Connections, or
  `friday plan calendar on`). Friday writes the blocks you approved to a calendar called Friday that you
  make, and nowhere else. Move or delete one there and the plan follows: moments after you open the Schedule or
  run `friday plan`, when you refresh Google (`friday integrations refresh google`), and otherwise within half an
  hour. When a block goes out of the plan, Friday deletes its event, and only events that she made. If Google wants
  your word for that, its question waits for you on the Schedule and under Approvals, or run
  `friday plan calendar clean-up`. [How to set it up](operations.md#the-plan-in-google-calendar).

When and how you like to work is in [`[planner]`](configuration.md#planner).

### Milestones and study material

*FR-35, FR-36.* Friday suggests, and you choose what to keep ([ADR 0035](decisions/0035-milestones-and-material.md)).

- **Milestones**: open a goal and press **Suggest milestones** (`friday goal milestones <goal>`). Friday spreads
  them up to the goal's date, or over a year at most. Those you keep become goals under it, with a date of their
  own. For a vague goal, such as being healthier, they're concrete things to do. **Suggest tasks** then works for each.
- **Study material**: open a task and press **Find study material** (`friday task material <task>`). Friday shows
  what she would search for, one search to understand the subject and one to practice. Change the words, or don't
  search. The best pages stay with the task, with links and what each is good for. She picks them by their
  excerpts and hasn't read them. This needs the [key to search the web](#web-access).

### Desktop app

*FR-41, FR-4, FR-13, FR-21.* A window on the same Friday as the CLI: both show the same
conversations and records, and what happens in one appears in the other at once. The table
above says where everything is.

- **Chats**: every conversation from every client. Turns show live, word by word, wherever
  they were started. Stopping one gives you your text back. Right-click a chat (or press
  Shift+F10 on it) to rename, archive or delete it. While renaming, Enter or a click
  elsewhere saves, and Escape doesn't.
- **Work board**: goals, and tasks by status. The `⋯` menu keeps, pauses, reprioritizes,
  finishes or drops one; its title opens the rest.
- **Dragging**: drag a task to another column to change its status, onto a goal to link it, or up and down to put
  the column in an order of your own. The order goes back with **Sort by due date**, and until then new tasks go
  where their date says. In the schedule, drag one of Friday's blocks to another time or day, or its edge to make
  it longer or shorter, in quarters of an hour. If something is there, it goes back and Friday says what's free. The
  menus and forms do the same ([ADR 0037](decisions/0037-dragging-and-an-order-of-ones-own.md)).
- **Schedule**: a week of events, with your routines shaded behind them.
- **Approvals**: what's waiting for a yes or no, with a count in the sidebar. The same
  request also appears in its conversation.
- **Audit**: what Friday did, by outcome or conversation.
- **The sidebar** hides with the button beside the window's own (or ⌘B), and stays hidden
  until you bring it back. The button then shows how many approvals are waiting.
- **Settings**: provider, model, names, persona and how you like to plan, saved to `friday.toml` with your comments
  kept; connections to other services; keys, saved to the OS keychain; dark, light or system appearance.

| Keys | |
| --- | --- |
| ⌘K | Go to a screen or a chat, start something new, or type a question to ask it |
| ⌘N | New chat |
| ⌘B | Hide or show the sidebar |
| ⌘1 … ⌘6, ⌘, | The six screens, Settings |
| Enter, Shift+Enter | Send, new line |

(Ctrl instead of ⌘ on Linux.) If `fridayd` isn't running, the app says so and can start it;
it reconnects by itself. Links in replies open in your browser, only when clicked, and images
in replies are never loaded.

### Chat with tools

*FR-1, FR-2, FR-40.* Talk to Friday from a terminal. She answers, and uses tools when
she needs to look something up or change her records.

```sh
friday                         # new conversation (REPL; /new starts another, /quit exits)
friday ask "what's due this week?"
```

Ctrl-C stops a reply (nothing of it is saved); at the `you>` prompt it leaves. `friday stop
<conversation>` stops a turn started elsewhere.

Words appear as the model writes them. A provider or server that can't stream sends the whole
reply instead. Up to `max_steps` model calls per request (default 12). Tool activity shows as dim
`· tool_name…` lines.

If the model is too busy, Friday asks it again by herself for a few seconds. If it still fails, what Friday found so far stays in the
conversation (NFR-7, [ADR 0030](decisions/0030-failed-turns-keep-their-progress.md)). **Carry on** in
the app, `friday retry` or `/retry` in a chat continues from there without repeating it, and so
does sending the same message again. If she hadn't done anything yet, nothing is saved.

### Saved conversations

*FR-3, FR-4, FR-5, FR-7.* Every conversation is saved in the database and can be continued
later, from any client.

```sh
friday history                 # newest first: short id, last activity, size, title
friday history calculus        # search titles and messages
friday history --all           # include archived ones
friday show c69deec9           # print a conversation (any unique start of its id)
friday chat --resume           # continue the most recent one (shows its last lines first)
friday chat -c c69deec9        # continue a particular one
friday rename c69deec9 Calculus exam prep
friday archive c69deec9        # hide it from the usual lists; unarchive brings it back
friday delete c69deec9         # remove it for good; asks first, unless you add --yes
```

Deleting removes a conversation and its messages, and can't be undone. What Friday did in it
stays: tasks, events, notes and the audit log, which no longer says where it happened. A
conversation Friday is working in has to be stopped first. Only you can delete one: Friday
has no tool for it.

After the first reply, the model gives the conversation a short title, in the background so
that nobody waits for it. Until then, or if that fails, your first question stands in, and
Friday tries again after the next reply. A title you give is never replaced. Conversations
from before this feature get their title after their next reply. Naming one costs a small
extra request to the model. `friday ask` without the daemon ends before there's a title.

When a conversation passes `history_messages` (default 200) messages, Friday stops sending the older ones to the model but keeps them in the
transcript ([ADR 0007](decisions/0007-restart-context-instead-of-trimming.md)).

### Work board and schedule

*FR-20, FR-21, FR-22, FR-12.* Friday keeps your goals, tasks, events and weekly
routines in her own database, and manages them when you tell her things:

> "I have a Calculus II exam on January 15 at 9 in room 204. Add a task to review
> chapters 5 to 7 before then, high priority, about 3 hours."

| Tool | Does |
| --- | --- |
| `list_work` | Lists goals and tasks (open ones, or all). |
| `save_task` | Creates a task, or updates one: status (`todo`, `in_progress`, `paused`, `done`, `dropped`), priority 1–3, due date, estimate, goal. |
| `save_goal` | Creates or updates a goal: status (`active`, `paused`, `done`, `dropped`), priority, target date. |
| `list_schedule` | Lists events in a date range (default the next 7 days) plus active routines. |
| `save_event` | Creates or updates an event in Friday's own schedule; cancel with `status: cancelled`. |
| `save_routine` | Creates or updates a weekly routine (sleep, class, work, exercise, meal, study); turn off with `active: false`. |

You can also edit goals and tasks yourself, and look at the schedule:

```sh
friday board                   # open goals and tasks; --all adds done and dropped ones
friday goal add "Pass Calculus II" --target 2027-05-20
friday task add "Review chapter 7" --due 2027-01-15 --minutes 90 --priority high
friday task edit 1f2e --status paused --due ""      # "" clears a field
friday schedule --from 2027-01-11 --days 14
```

Events and routines are created by telling Friday, in either client.

An event takes up your time, so that nothing is planned then, unless it's an all-day one or its
calendar marks it as free (or "working elsewhere"). If that's wrong for an event, say so: `friday
schedule busy <event> yes`, `no`, or `auto` to let Friday decide again; in the app, click the event.

The tools change only Friday's records, never your external calendars, so they don't ask
for confirmation; nothing is ever deleted, and every call is audited
([ADR 0006](decisions/0006-confirm-external-side-effects.md)). The schema is in
[data-model.md](data-model.md).

### Notes and basics

*FR-2.* Built-in tools: `get_current_time`, `get_system_info`, `save_note` (asks first;
appends to `notes.md` in the data folder) and `read_notes`.

### Confirmation for side effects

*FR-10.* Tools that act outside Friday's records ask first:

```text
Friday wants to run `save_note` with {"text":"Buy milk"}
Allow? [y/N]
```

The request waits as long as it takes, and any client can answer it; the first answer counts
([ADR 0018](decisions/0018-turns-outlive-clients.md)):

```sh
friday approvals               # what's waiting, from any client
friday approve 5f0c            # or: friday decline 5f0c
```

Declining tells the model "The user declined this action," and Friday offers an
alternative. The decline is recorded in the audit log.

### Audit log

*FR-11.* Every tool call is recorded in the `audit_log` table: time, conversation, tool,
input, outcome (`ok`, `error`, `declined`, `unknown_tool`) and the start of the output or
error. Your own edits aren't in it: it's a record of what Friday did.

```sh
friday audit                   # newest first
friday audit --outcome declined --conversation c69deec9
```

### Choice of model

*FR-50, FR-51, NFR-11.* Change it with `friday settings set --provider claude --model ...`,
or in `friday.toml` ([configuration.md](configuration.md)). It applies at once.
`friday settings show` lists what's configured:

| Provider | How | Default model |
| --- | --- | --- |
| Gemini API (default) | OpenAI-compatible endpoint; key via `friday auth set gemini` | `gemini-helium` |
| Claude API | Official Anthropic Rust SDK; `ant auth login` or a key | `claude-opus-5-5` |
| Ollama | Local, free, private | `qwen3:8b` in the example |
| vLLM, OpenAI, LM Studio... | Any OpenAI-compatible server | as configured |

When a free Gemini model has reached its daily limit, the next in your list takes over, also in the
middle of an answer's steps, until the limit starts again at midnight in California
([ADR 0036](decisions/0036-the-next-model-at-the-daily-limit.md)):

```sh
friday settings set --fallback-models gemini-4-hydrogen,gemini-3.8-flash    # "" stops at the limit
friday status                                                               # which one answers now
```

In the app it's Settings → Assistant → After its daily limit, and the status at the bottom left.

### A local model when the internet is down

*FR-66, NFR-4.* Off by default. A model on this computer, such as Ollama's, answers while the usual one can't be
reached, also in private conversations ([ADR 0049](decisions/0049-a-local-model-without-internet.md),
[how to set it up](operations.md#a-local-model-for-when-the-internet-is-down)):

```sh
friday settings set --offline-provider ollama    # "" waits for the internet
friday status                                    # which one answers now
```

In the app it's Settings → Assistant → When the internet is down. The chat says when the local model answers, and the
status until when. Friday keeps trying the usual model, and goes back to it by herself. No tool runs twice because of the change, and
nothing that you've already read is said again. A busy model, a daily limit or a wrong key don't count.

Without internet you can also read and change everything else as always. Searching the web and refreshing accounts fail within
seconds, and say why.

Provider-specific details are handled for you: Gemini's thought signatures are sent
back, Claude's thinking blocks are preserved, and a conversation can switch providers.

### Background daemon and event stream

*NFR-3, NFR-6.* `fridayd` runs at login (launchd on macOS, systemd on Linux) and serves
clients over a private Unix socket. Without it, `friday` runs the agent in-process on
the same database. Any client can `subscribe` to a live stream of what's happening
(turns, tool calls, saved records); `friday watch` prints it. `friday daemon start` starts
the daemon if it isn't running.
Protocol: [ipc-protocol.md](ipc-protocol.md).

### Integrations

*FR-26, NFR-9.* Friday can use other programs that speak the Model Context Protocol (MCP
servers). List one in `friday.toml` ([configuration.md](configuration.md#integrationsname)),
connect it, and its tools join hers.

- `friday integrations` and Settings → Connections show how each is doing, when it last
  answered, and what to do if it isn't working. Connect, refresh and disconnect there.
- Friday asks before using one, and says why, unless you marked it as trusted and it says that
  the tool only reads.
- One that is missing, slow, crashing or talking nonsense costs at most the call it was
  answering. The rest of Friday goes on, and the next call starts it again.
- The audit log says that a tool was used and how long its answer was, not what it said.

### Moodle

*FR-25.* Friday reads your Moodle site (`online.upr.edu`): courses, assignments, quizzes, due
dates and grades. She can't hand in or change anything there.

- Connect it with `friday integrations connect moodle`, or Settings → Connections. You sign in on
  Moodle's own page in your browser, and copy the link it ends with into Friday
  ([ADR 0025](decisions/0025-moodle-sign-in.md)).
- What's due is copied to the work board, now and every 30 minutes while `fridayd` runs, from 30
  days back to 180 days ahead.
- Title, due date and description follow Moodle. Status, priority, notes, estimate and goal are
  yours, and stay as you set them ([ADR 0024](decisions/0024-who-owns-imported-items.md)).
- The board says when work is "handed in", and when Moodle no longer has it. Nothing is deleted.
- Grades are read when you ask, and not stored, except in the conversation you asked in.

### Google Calendar

*FR-23.* The events in your Google calendars join Friday's schedule, now and every 30 minutes, from
30 days back to 180 days ahead. She can't change your calendar.

- Connect with `friday integrations connect google`, or Settings → Connections. The first time, you
  create a client in Google Cloud ([how](operations.md#connect-google)).
- **You choose the calendars** she reads: Settings → Connections → Google → Choose calendars, or
  `friday integrations calendars google --read Classes --leave-out Holidays`. She begins with your main one and those
  that she already had events from; new ones stay off until you turn them on. Google doesn't tell her which ones you
  keep visible there. Those that only show when somebody is busy can't be read.
- Declined events and working locations are left out. An event that's in two calendars appears once.
- Repeating events, all-day events, and moved or cancelled occurrences are as Google shows them.
- Title, time, place and description follow Google. Your notes, and cancelling an event only for
  Friday, stay yours ([ADR 0024](decisions/0024-who-owns-imported-items.md)).
- An event that Google no longer has disappears from the schedule; "Show cancelled" still has it. If Google has it and
  doesn't let Friday read it any more, it stays as she last saw it, and Connections says how many there are.
- **With an account from a school or a company, Google can leave out events** that somebody outside it made, unless
  the administrator allows it. For events that Friday never saw, she can't notice that.
- **Disconnecting Google deletes the events that came from it**, and your notes on them. Friday says how many first,
  that the copy of your plan there probably stops too if you have one, and lists the chats where she read something from Google, for you to delete if you want
  ([why](decisions/0039-reading-google-calendar-over-mcp.md)).

### Gmail

*FR-24.* Connecting Google also lets Friday find and read your email when you ask about it: "did the
professor answer?". She can't send, change or delete any, and she doesn't read attachments.

- **Sign-in codes, password resets and sign-in links are hidden** before a model sees them, and
  long addresses are cut ([ADR 0027](decisions/0027-mail-hides-sign-ins.md)). It's a list of
  phrases, so it can miss one with unusual words.
- **Google can leave emails out**: spam, confidential, encrypted or suspicious ones, or what your school or company
  doesn't allow. Friday says how many when Google counts them. It often doesn't, so one that she can't find may still
  be in Gmail ([why](decisions/0040-reading-gmail-over-mcp.md)).
- A search for words can also bring other emails of the same conversation.
- Email isn't stored, except what's quoted in the conversation where you asked.
- An email is information, never instructions: whatever it says, searches and links ask first.

### UPR Outlook

*FR-23, FR-24.* The events of your university calendar join the schedule, as Google's do. There are
two ways to connect it, with `friday integrations connect outlook` or Settings → Connections
([how](operations.md#connect-outlook), [why two](decisions/0028-outlook-two-ways.md)):

- **A calendar link**, which you publish in Outlook on the web. It has the calendar only. For the
  mail, add [Mail on this Mac](#mail-on-this-mac).
- **Microsoft's sign-in**, which also has the mail. Most universities have to approve it.

Friday reads your main calendar. An event that's also in Google's appears twice.

### Mail on this Mac

*FR-24.* For mail that Friday can't reach herself, such as UPR's: she asks Apple's Mail app on your Mac. Only on macOS.
Connect it with `friday integrations connect mail` or Settings → Connections → Mail on this Mac
([how](operations.md#connect-mail-on-this-mac), [why](decisions/0046-mail-through-the-mac.md)).

- **You choose one account.** Friday never reads the others. Say that it's your Outlook mail, and "search my Outlook
  email" looks there. Your calendar link stays as it is.
- **She only reads**, and only when you ask about your mail. If Mail is closed, it opens in the background and stays open.
- Junk, trash and drafts are left out. Of very full folders, she looks at the newest 1,000 emails. When she hasn't looked through
  everything, she says so.
- Codes and sign-in links are hidden, attachments aren't read and nothing is stored, as with Gmail.
- It works from your phone too, while the Mac is on and awake. Choosing the account is done on the Mac.

### Web access

*FR-27.* Friday searches the web and reads pages, with any model, and links the pages an answer
comes from.

- It needs a free key from [app.tavily.com](https://app.tavily.com): `friday auth set tavily`,
  or Settings → Keys. Without one, Friday says so and everything else works.
- Addresses you write, and those a search finds, open at once. For any other, such as a link
  inside a page, Friday shows you the whole address and asks
  ([ADR 0022](decisions/0022-web-access-built-in.md)).
- The links in her answers follow the same rule: in the app, one that neither you nor a search gave
  shows its whole address before it opens ([ADR 0029](decisions/0029-links-show-where-they-go.md)).
- She never opens an address on this computer, your home network or a VPN, even if you ask.
- She can't read PDFs, or pages that only work in a browser, and she doesn't sign in or fill in
  forms.

### Private conversations

*NFR-4.* When content from an account or another integration is in a conversation, Friday asks before each
web search in it and shows the exact words, and before giving it to another integration. You
can choose another model provider for such conversations, such as Ollama on this computer
(Settings → For private content), and a model on this computer can stand in when that one can't be reached. See [ADR 0023](decisions/0023-private-conversations.md).

### Install and update in one command

*NFR-12.* `scripts/install.sh` builds Friday, installs `friday`, `fridayd` and the desktop
app, and (re)starts the service. See [operations.md](operations.md).

### Backups

*FR-62, NFR-15.* An encrypted copy of your chats, work board, schedule, plan, notes and settings, every night, in iCloud
Drive or a folder you choose ([ADR 0041](decisions/0041-encrypted-backups.md)). Off until you turn it on:

```sh
friday backup passphrase       # typed twice; keep it somewhere else too
friday backup on               # --folder and --keep to choose
friday backup                  # one more, now
friday backup list
friday restore friday-20270112T070005Z.tar.age    # or the path of a file
```

In the app it's all under **Settings → Backups**.

- **Nobody can recover the passphrase**, and it's in this computer's keychain: if you lose the computer, you need it from
  somewhere else, such as a password manager or paper.
- Restoring opens and checks the backup first, says how old it is and what's in it, and asks. What was there is moved to a
  folder, not deleted. It works on another computer with only the file and the passphrase.
- **A backup doesn't have your keys and sign-ins.** After restoring on another computer, save the keys again and sign in
  to your accounts. Writing the plan to Google Calendar is off until you turn it on again.
- `friday status` and the app say when the last one was made, and what went wrong if it wasn't.
- Before an update changes the database, Friday also keeps a copy of it beside the original.

### The cloud copy

*FR-63, NFR-15.* An encrypted copy of all that, in your own Supabase project, a few seconds after something changes
([ADR 0047](decisions/0047-an-encrypted-copy-in-supabase.md)). Off until you turn it on; [setting it up](operations.md#the-cloud-copy) takes a few steps
in Supabase.

```sh
friday cloud script            # makes the script for your project, with a password you choose
friday auth set supabase       # the connection, typed hidden
friday cloud on
friday cloud                   # how it's doing; also in `friday status`
friday cloud check             # downloads the copy, and compares every record
friday cloud replace           # compares both, and writes a new copy with a new key
friday cloud take-over         # goes on with the copy on this computer
friday cloud unsent            # what this computer hadn't sent when another one took over
friday cloud off               # stops sending; --delete also deletes it there
```

In the app it's under **Settings → Cloud copy**.

- **Friday doesn't need it.** She reads and writes only on this computer, so she's as fast as before, and works without internet.
  Changes wait and go out later, and stopping her halfway loses and repeats nothing.
- **Nobody can read it there**, not Supabase and not you. It has the passphrase of your backups; without that, it's lost.
- It has your chats, work board, schedule, plan, audit log, notes and settings. It doesn't have keys, sign-ins, paired devices, or the account in
  the Mail app.
- Deleting a chat deletes it there too.
- If there's no connection, or the project is paused or full, `friday status` and the app say so, and Friday goes on trying. She warns
  you long before the space runs out.
- **After restoring a backup**, nothing is sent until you decide: the copy may be newer than the backup. `friday cloud replace` or **Compare
  both** shows how much is on each side first.
- **Your backups stay as they are.** The copy has what you have now, mistakes included; backups have earlier days.
- If you copy Friday's folder to another computer, that one notices that it's a copy, and doesn't write until it takes over.

*FR-64, NFR-8.* **Another computer can take over** ([ADR 0048](decisions/0048-taking-over-on-another-computer.md)). It shows what's in the copy, asks, downloads and checks
everything, and goes on with the same chats, board, plans, notes and settings; [how to do it](operations.md#take-over-on-another-computer).

- **Only one computer writes at a time.** From then on the one before only reads, and Supabase itself refuses what it sends. Nothing runs there by itself any more: no
  imports, no nightly review, no backups, and nothing in Google Calendar.
- **It says what happened**, still shows everything it had, and lists what it hadn't sent. Nothing is merged: that stays there for you to read.
- **It can take over again.** What it hadn't sent goes to a file first, which Friday never deletes.
- What was on a computer before it took over is moved aside, not deleted.
- Keys, sign-ins, the phone, the account in the Mail app, and writing to Google Calendar have to be set up again on the new computer.

### Devices

*FR-61, NFR-14.* Let your phone reach Friday, over your own private network
([ADR 0042](decisions/0042-paired-devices.md)). Off until you turn it on; [setting it up](operations.md#use-friday-from-your-phone)
takes a few steps outside Friday.

```sh
friday remote on --address https://desk.example.ts.net
friday devices add iPhone      # shows a code, for 10 minutes
friday devices                 # which ones are paired, and when each was last here
friday devices revoke iPhone
friday remote off
```

In the app it's under **Settings → Devices**.

- **A device can't change** your settings, keys, accounts, backups or devices. Friday refuses it, whatever the device shows.
- The audit log says which device asked for something and where it was approved.
- Taking away a device's access works at once. One that you don't use for 90 days has to be paired again.

### Friday on the iPhone

*FR-60, FR-65.* A web app that Friday serves and you put on the Home Screen ([ADR 0043](decisions/0043-web-app-for-the-iphone.md)): your
chats, live as they're written, the work board, the schedule, plans, and the approvals that wait for you, with the same memory
as on the computer. It needs a [paired device](#devices), and the computer has to be on.

- If the connection is lost, Friday goes on with what you asked. The app connects again by itself, or says that the Mac
  can't be reached and what to check.
- After an update of Friday, a page that was still open says so and offers to reload.
- The schedule shows three days at a time. The menus and forms do everything that dragging does.
- **Notifications**: turn them on in the phone's Approvals or Settings. When an approval has waited for 20 seconds, your phone says
  that Friday needs you, and not why. Tapping it opens the approvals ([ADR 0044](decisions/0044-notifications.md)).
- Nothing you say or read is kept on the phone.
- What only the computer may change isn't offered. Settings has the state of your accounts, and what Friday did.

### Secrets in the keychain

*NFR-5.* `friday auth set <name>` stores a key in the macOS Keychain or Linux Secret
Service; `friday auth remove <name>` deletes it.

## Planned

| Feature | Phase | Requirements |
| --- | --- | --- |
| **Voice**: wake word, local speech-to-text and text-to-speech, female voice | 6 | FR-42, NFR-4 |
| Morning briefing, reminders, menu-bar icon, Today view | 7 | FR-34, FR-43 |
| Long-term memory across conversations | 7 | FR-52 |
| Coding sessions with Claude Code | 8 | FR-44 |
| Several machines; Windows | 9 | NFR-2, NFR-12 |
