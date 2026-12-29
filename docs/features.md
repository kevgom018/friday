# Features

What Friday can do today, and what is coming. Each feature links to the requirements it
meets ([requirements.md](requirements.md)) and, for planned ones, the phase that
delivers it ([plan.md](plan.md)).

## Implemented

### Chat with tools

*FR-1, FR-2, FR-40.* Talk to Friday from a terminal. She answers, and uses tools when
she needs to look something up or change her records.

```sh
friday                         # new conversation (REPL; /new starts another, /quit exits)
friday ask "what's due this week?"
```

Up to `max_steps` model calls per request (default 12). Tool activity shows as dim
`· tool_name…` lines. A failed request changes nothing (NFR-7).

### Saved conversations

*FR-3, FR-4, FR-5.* Every conversation is saved in the database and can be continued
later, from the CLI now and from the desktop app in Phase 3.

```sh
friday history                 # newest first: short id, last activity, size, title
friday history calculus        # search titles and messages
friday history --all           # include archived ones
friday show c69deec9           # print a conversation (any unique start of its id)
friday chat --resume           # continue the most recent one (shows its last lines first)
friday chat -c c69deec9        # continue a particular one
```

Titles come from the first thing you said (up to 60 characters); the daemon protocol
can rename and archive. When a conversation passes `history_messages` (default 200)
messages, Friday stops sending the older ones to the model but keeps them in the
transcript ([ADR 0007](decisions/0007-restart-context-instead-of-trimming.md)).

### Work board and schedule

*FR-20, FR-21 (chat), FR-22, FR-12.* Friday keeps your goals, tasks, events and weekly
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

These change only Friday's records, never your external calendars, so they don't ask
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

Declining tells the model "The user declined this action," and Friday offers an
alternative. The decline is recorded in the audit log.

### Audit log

*FR-11.* Every tool call is recorded in the `audit_log` table: time, conversation, tool,
input, outcome (`ok`, `error`, `declined`, `unknown_tool`) and the start of the output or
error. There's no viewer yet (Phase 3); query it with
`sqlite3 "$(dirname "$(friday config path)")/friday.db" "select * from audit_log order by id desc limit 20"`
on macOS, or see [operations.md](operations.md).

### Choice of model

*FR-50, FR-51, NFR-11.* Set `default_provider` in `friday.toml`
([configuration.md](configuration.md)):

| Provider | How | Default model |
| --- | --- | --- |
| Gemini API (default) | OpenAI-compatible endpoint; key via `friday auth set gemini` | `gemini-helium` |
| Claude API | Official Anthropic Rust SDK; `ant auth login` or a key | `claude-opus-5-5` |
| Ollama | Local, free, private | `qwen3:8b` in the example |
| vLLM, OpenAI, LM Studio... | Any OpenAI-compatible server | as configured |

Provider-specific details are handled for you: Gemini's thought signatures are sent
back, Claude's thinking blocks are preserved, and a conversation can switch providers.

### Background daemon and event stream

*NFR-3, NFR-6.* `fridayd` runs at login (launchd on macOS, systemd on Linux) and serves
clients over a private Unix socket. Without it, `friday` runs the agent in-process on
the same database. Any client can `subscribe` to a live stream of what's happening
(turns, tool calls, conversation updates); the desktop app will use it.
Protocol: [ipc-protocol.md](ipc-protocol.md).

### Install and update in one command

*NFR-12.* `scripts/install.sh` builds Friday, installs `friday` and `fridayd`, and
(re)starts the service. See [operations.md](operations.md).

### Secrets in the keychain

*NFR-5.* `friday auth set <name>` stores a key in the macOS Keychain or Linux Secret
Service; `friday auth remove <name>` deletes it.

## Planned

| Feature | Phase | Requirements |
| --- | --- | --- |
| **Desktop app**: chat history with live turns, work board (keep / pause / reprioritize / drop), approvals from any client, settings | 3 | FR-4, FR-13, FR-21, FR-41 |
| Rename and archive conversations from the CLI | 3 | FR-4 |
| Audit log viewer | 3 | FR-11 |
| **Google**: Gmail and Google Calendar (read) | 4 | FR-23, FR-24 |
| **UPR Outlook**: mail and calendar via Microsoft Graph (read) | 4 | FR-23, FR-24 |
| **Moodle** (`online.upr.edu`): courses, assignments, due dates, grades | 4 | FR-25 |
| Integrations as MCP servers | 4 | FR-26, NFR-9 |
| **Planner**: study plans with an adaptive 1–3+ week horizon, proposed for approval, written to a calendar | 5 | FR-14, FR-30–FR-33 |
| **iPhone access**: chats, work board and approvals from anywhere, through the daemon on the Mac over a private network (Tailscale); device pairing and revocation | 10 | FR-60, FR-61, NFR-14 |
| **Automatic backups**: nightly copies to a folder you choose; `friday backup` and `friday restore` | 10 | FR-62, NFR-15 |
| **Cloud storage** on Supabase Postgres, with a one-command migration; move the daemon to another machine without losing anything | 11 | FR-63, FR-64, NFR-15 |
| **Voice**: wake word, local speech-to-text and text-to-speech, female voice | 6 | FR-42, NFR-4 |
| Morning briefing, reminders, menu-bar icon, Today view | 7 | FR-34, FR-43 |
| Long-term memory across conversations | 7 | FR-52 |
| Coding sessions with Claude Code | 8 | FR-44 |
| Several machines; Windows | 9 | NFR-2, NFR-12 |
