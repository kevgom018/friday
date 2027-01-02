# Plan: building Friday

> **Temporary document.** This is the working roadmap while Friday is being built. As
> each phase lands, its results are described in the standalone docs
> ([features.md](features.md), [architecture.md](architecture.md) and the rest). When
> every phase is done, this file is deleted. See [README.md](README.md#about-planmd).

Friday carries on the goals of Blue Drop, the Python organizer for students it began as, and
expands them into a personal assistant ([README](../README.md#where-it-comes-from)). The code
is a fresh start in Rust; the Python code is archived at the git tag `blue-drop-archive`.
Requirements are in [requirements.md](requirements.md);
the reasons behind major choices are in [decisions/](decisions/README.md).

## Where we are

| Phase | Delivers | Status |
| --- | --- | --- |
| 0 | Workspace, CI, archive of the old code | Done |
| 1 | Daemon, CLI, providers, agent loop | Done |
| 2 | Database: saved conversations, work board, schedule, audit log, event stream | Done |
| 3 | Desktop app v1 | Done |
| 4 | Web access and read-only integrations: calendars, email, Moodle | Done |
| 5 | Planner and calendar writes; then, before 10, dragging and Google through its MCP servers | Done |
| 10 | Remote access and iPhone, with the Mac as the server; automatic backups | Done |
| 11 | An encrypted copy in Supabase, and a local model without internet | Done; not tried with Supabase or a real Ollama yet |
| 6 | Voice | Planned |
| 7 | Proactive briefings, menu bar, Today view | Planned |
| 8 | Coding sessions | Planned |
| 9 | Several machines; Windows | Planned |

The table is in build order, so 10 and 11 come before 6 on purpose. They were added after the others
had numbers, and decision records and requirements refer to phases by number, so a number is a name
and not a position. They come where they do because:

- The planner (5) comes first, so there's something worth opening on the phone.
- Remote access (10) brings automatic backups, and the cloud copy (11) keeps the last day too if the Mac
  is lost. The sooner, the less there is to lose.
- Several machines (9) need the remote clients, and a way for another computer to take over.
- Voice (6) and coding sessions (8) don't hold anything else up.

## Phases

Each phase lists what it delivers and how we know it's done, in build order.

### 0. Foundation (done)

- Old code archived at tag `blue-drop-archive`; Cargo workspace with three crates.
- CI on macOS and Linux: `cargo fmt --check`, `clippy -D warnings`, `cargo test`.
- **Done when** CI is green on both OSes. ✅

### 1. Daemon and agent loop (done)

- `fridayd` (Unix socket, `0600`), `friday` CLI (REPL, `ask`, `status`, `auth`, `config`).
- `Provider` trait with two adapters: Anthropic SDK and OpenAI-compatible (Gemini,
  Ollama, vLLM, OpenAI). Gemini's thought signatures round-trip.
- Agent loop with tool calls, confirmation for side effects, rollback of failed turns.
- Keys in the OS keychain; `scripts/install.sh` installs and runs the daemon at login.
- **Done when** you can chat with tools on Gemini and on qwen3:8b via Ollama. ✅

### 2. State (done)

- SQLite database (`friday.db`) with versioned migrations.
- Conversations saved across restarts; any client can list, search, reopen, rename and
  archive them. Long conversations restart the model's context but keep the transcript.
- Work board and schedule: goals, tasks, events, routines, with chat tools
  (`list_work`, `save_task`, `save_goal`, `list_schedule`, `save_event`, `save_routine`).
- Audit log of every tool call.
- Daemon event stream (`subscribe`) so the desktop app can show turns live.
- CLI: `friday history`, `friday show`, `friday chat --resume / -c <id>`.
- **Done when** a conversation survives a daemon restart, tasks added by chat show up in
  the database, and a subscriber sees a turn's events as it happens. ✅

### 3. Desktop app v1 (done)

A Tauri app (Rust backend, TypeScript UI) that connects to `fridayd`
([ADR 0011](decisions/0011-desktop-app-tauri-typescript.md)), on top of a refactor to
Domain-Driven Design and a permanent rule that the CLI and the app can do the same things.

- **Chats**: every conversation from every client, searchable; reopen and continue any;
  rename and archive. Turns stream live (event stream).
- **Work board**: goals and tasks; keep, pause, reprioritize or drop each one; create and
  edit them.
- **Schedule**: events and routines, read-only.
- **Approvals**: confirmation requests answered from any client, even for turns started
  elsewhere.
- **Audit**: a viewer for the audit log.
- **Settings**: provider and model, read from and written to `friday.toml`; keys go
  straight to the OS keychain.
- **Done when** you can do everything the CLI does from the app, plus manage the work
  board, and a confirmation raised by a CLI turn can be approved in the app. ✅

Agreed on 2026-12-29:

- Replies stream word by word. **A provider or server that can't stream sends the full
  reply instead**, and nothing else changes for the client.
- A turn keeps running when the client that started it goes away; it can be stopped.
- The audit log stays a record of what *Friday* did; the user's own edits aren't in it.
- Creating events and routines by form is out of scope; chat does it in both clients.

Progress, by slice:

| Slice | Delivers | Status |
| --- | --- | --- |
| a | DDD refactor, behavior unchanged | Done |
| b | Protocol v3 and the capability registry | Done |
| b2 | Word-by-word streaming, with the full-reply fallback | Done |
| c | CLI additions and the CLI half of the parity check | Done |
| d | The app ([ADR 0019](decisions/0019-app-interface-react.md)) | Done |
| e | Parity check in CI, installer, docs, end-to-end run | Done |

### 4. Read-only integrations

Each integration is an MCP server Friday connects to
([ADR 0009](decisions/0009-integrations-as-mcp-servers.md)).

- **Web access**, first because it needs no account of yours: `web_search` finds pages and
  `read_page` reads one as text, in both clients, with links to the sources (FR-27).
  - Search goes through a separate search service with its own key, so it works with every
    model ([ADR 0020](decisions/0020-separate-search-service.md)).
  - A page can contain text written to trick the model, and the address of a page can carry
    data out. So `read_page` opens addresses from search results or from you, asks before
    any other, and never opens ones on this computer or the home network.
  - Reading only: filling in forms, signing in and buying are not part of this.
- **Google**: Gmail and Google Calendar (OAuth, your own Google Cloud client).
- **UPR Outlook**: mail and calendar through Microsoft Graph. Risk: UPR's Microsoft 365
  may require IT approval for a third-party app. Fallback: a published calendar link
  (ICS) and forwarding UPR mail to Gmail.
- **Moodle** (`https://online.upr.edu`): the mobile web-service token (UPR signs in
  through Microsoft 365, so no password login;
  [ADR 0013](decisions/0013-moodle-via-mobile-web-service-token.md),
  [ADR 0025](decisions/0025-moodle-sign-in.md)). Courses,
  assignments, due dates, grades. Imported as tasks (`source = moodle`).
- Calendar events are imported into `events` with their `source` and `external_id`.
- **Done when** Friday can answer "what's due this week?" from Moodle and both calendars,
  and a question about today's news with links to where it read the answer.

Agreed on 2026-12-30:

- **Gemini's free tier stays, for personal data too** (Google may use it to improve its
  products; [ADR 0004](decisions/0004-gemini-free-tier-default.md)). Emails that look like
  sign-in codes, password resets or sign-in links are hidden before anything reaches a model,
  and mail is read only when a request calls for it.
- **Tavily** is the search service: free without a card.
- Calendars and Moodle refresh on demand and every 30 minutes, from 30 days back to 180 ahead.
  Mail and grades are read when needed and not stored.
- The source owns an imported item's title, dates, place, description and link. You own its
  status, priority, notes, estimate and goal.
- **Later, Friday will read mail on a schedule.** Not in this phase, but reading mail is a use
  case that doesn't depend on a chat, so a timer can call it without a redesign.

Progress, by slice:

| Slice | Delivers | Status |
| --- | --- | --- |
| a | MCP client; connect, refresh and disconnect integrations in both clients | Done |
| b | Web access ([ADR 0022](decisions/0022-web-access-built-in.md)); private conversations ([ADR 0023](decisions/0023-private-conversations.md)) | Done |
| c | Moodle, imported as tasks ([ADR 0024](decisions/0024-who-owns-imported-items.md), [ADR 0025](decisions/0025-moodle-sign-in.md)) | Done |
| d | Google Calendar, imported as events, and Gmail ([ADR 0026](decisions/0026-google-sign-in.md), [ADR 0027](decisions/0027-mail-hides-sign-ins.md)) | Done |
| e | UPR Outlook, through a published calendar link or Microsoft Graph ([ADR 0028](decisions/0028-outlook-two-ways.md)) | Done |
| f | Links in answers show where they go ([ADR 0029](decisions/0029-links-show-where-they-go.md)); a failed turn keeps its progress ([ADR 0030](decisions/0030-failed-turns-keep-their-progress.md)); installer, docs, end-to-end run | Done |
| g | UPR's mail through the Mac's Mail app ([ADR 0046](decisions/0046-mail-through-the-mac.md)), added after Phase 10 | Done; works on the real account, from the Mac and the phone |

Left for the owner, since tests only use pretend services: connect Moodle, Google and Outlook, and
ask "what's due this week?" and something about today's news.

### 5. Planner

The core feature ([ADR 0010](decisions/0010-planner-llm-estimates-code-schedules.md)).

- The model breaks goals into tasks and estimates effort; deterministic code finds free
  time (calendar busy time, routines, sleep) and places study blocks.
- Adaptive horizon: a nightly re-plan and one when something new arrives; works out
  how much lead time each exam needs (1, 2 or 3+ weeks) from how full those weeks are.
- Plans are proposed on the work board for approval, then written to a calendar
  behind confirmation. Conflicts are never overwritten: Friday asks, with options.
- Re-plans when a block is missed.
- For a quiz or test, suggests what to consult for theory and for practice, with links
  found through web access (FR-35).
- For a yearly or abstract goal ("be healthy"), suggests milestones and concrete steps; you
  choose which go on the work board (FR-36).
- **Done when** Friday proposes a sensible two-week study plan for a real exam around a
  real calendar, and writes it after approval.

Agreed on 2026-12-31:

- Plans always live in Friday's own schedule. Copying them to a calendar is optional, and goes to a
  separate "Friday" Google calendar that the user creates. The published Outlook link can't be written to.
- Google's [terms for AI tools](https://workspace.google.com/terms/ai-tools) (from February 1, 2027)
  say that a program driven by an AI agent must use Google's own MCP servers. So writing goes through
  those, and is built switched off. The reading built in phase 4 used the direct API; it moved to those
  servers too, [before Phase 10](#between-5-and-10-google-and-the-schedule).
- Preferences are in `[planner]` in `friday.toml`. The user approves a whole plan, after moving or
  dropping single blocks.
- An event marked free, or all day, doesn't take up time unless the user says so.
- The nightly run is the first moment the Mac is awake after 03:00, and only makes proposals.
- The scheduler, not the model, decides how early to start (a change to ADR 0010).

Progress, by slice:

| Slice | Delivers | Status |
| --- | --- | --- |
| a | Preferences; whether an event takes up time; free time | Done |
| b | The scheduler; proposals to approve, edit, decline and undo, in Friday's own schedule ([ADR 0031](decisions/0031-plans-are-proposals.md)) | Done |
| c | Goals and exams into tasks with estimates; records remember private content ([ADR 0032](decisions/0032-records-stay-private.md)) | Done |
| d | Copying an approved plan to Google Calendar, switched off ([ADR 0033](decisions/0033-the-plan-in-google-calendar.md)) | Done; the owner has used the copy. Deleting is [new](#between-5-and-10-google-and-the-schedule) |
| e | Re-planning: missed blocks, what's new, the nightly run ([ADR 0034](decisions/0034-planning-again.md)) | Done |
| f | Study material and milestones ([ADR 0035](decisions/0035-milestones-and-material.md)) | Done |
| g | Docs and an end-to-end run, on a test instance with a pretend model | Done; not run with a real model or real accounts |

### Between 5 and 10: Google and the schedule

What the owner found when they tried the planner, and Google's new rule. Built on 2026-12-31, on the branch of Phase 5.

| Slice | Delivers | Status |
| --- | --- | --- |
| A | Refreshing Google also brings what was moved in the plan's calendar; opening the schedule looks there too | Done |
| B | Dragging blocks and tasks, and an order of one's own on the work board ([ADR 0037](decisions/0037-dragging-and-an-order-of-ones-own.md)) | Done |
| C | Friday deletes her own events, and Google's questions reach the user ([ADR 0038](decisions/0038-friday-deletes-her-own-events.md)) | Done |
| D | Google Calendar through Google's MCP server; choosing calendars; disconnecting deletes what was copied ([ADR 0039](decisions/0039-reading-google-calendar-over-mcp.md)) | Done |
| E | Gmail through Google's MCP server ([ADR 0040](decisions/0040-reading-gmail-over-mcp.md)) | Done |

`crates/friday-cli/tests/google.rs` goes through a week with all of it, with the real `friday` and `fridayd`.
Tests only use pretend services, so the owner still has to try C, D and E on a real account, and B in the app's own
window. What this left for Phase 10, which decided that the phone may answer Google's questions:

- Choosing calendars and disconnecting are for accounts, so they stay on the Mac.
- Dragging in the schedule works by pressing for a moment, and on the board it's the browser's own. Neither has been
  tried on an iPhone; the menus and forms do the same.

### 10. Remote access and iPhone

Use Friday from the iPhone, anywhere, with the same memory, while the Mac acts as the
server ([ADR 0014](decisions/0014-remote-access-over-private-network.md)). Builds on the
Phase 3 app and its approvals routing.

- **Network listener in `fridayd`**, off by default: WebSocket on `127.0.0.1`, same JSON
  messages as the Unix socket. Enabled and configured in `friday.toml`.
- **Private network**: published to the owner's devices only, through Tailscale
  (`tailscale serve`, HTTPS on a `*.ts.net` address). No open router ports.
- **Device pairing**: `friday devices add <name>` issues a token (shown once, for example
  as a QR code), stored hashed; `friday devices list` and `friday devices revoke`. Each
  turn records the device as its `source`. Schema: a `devices` table (new migration).
- **iPhone client**: a web app that the daemon serves and the user adds to the Home Screen,
  made from the desktop app's screens. It has everyday use: chats (list, search, continue,
  live turns), the work board, the schedule, plans and approvals, those for outside actions
  included.
- **What a paired device can't do**, refused by the daemon and not just left out of the
  screens: keys, accounts and integrations, settings, pairing or revoking devices, and
  restoring a backup.
- **Notifications** when an approval is waiting, through web push, without saying what it's
  about. Reminders and briefings stay in Phase 7.
- **Mac as a server**: the owner's MacBook, plugged in with the lid open. The daemon already
  starts at login and restarts if it stops; document the Energy settings that keep the Mac
  awake on power, show in `friday status` when remote access is on and which devices are
  paired, and have the phone say plainly when the Mac can't be reached.
- **Automatic backups** (kept after Phase 11 too): the daemon
  writes a nightly copy of the database with SQLite's online backup, encrypted with the
  owner's passphrase, to iCloud Drive or another folder they pick, keeps the last N, and
  `friday backup` / `friday restore` do it by hand.

What the owner decided on 2026-12-31: the phone may also delete chats, see the audit log and the settings, and refresh an
account; it may answer Google's questions about old events, which don't send a notification; a device that isn't used for
90 days has to pair again; a notification waits 20 seconds, in case the answer comes from somewhere else.

| Slice | Delivers | Status |
| --- | --- | --- |
| A | Encrypted nightly backups, restoring, and a copy before each upgrade of the database ([ADR 0041](decisions/0041-encrypted-backups.md)) | Done; iCloud Drive from the service not tried yet |
| B | Paired devices, the listener, and what a device may do ([ADR 0042](decisions/0042-paired-devices.md)) | Done; not tried over Tailscale yet |
| C1 | The web app: connecting, pairing, chats and approvals ([ADR 0043](decisions/0043-web-app-for-the-iphone.md)) | Done; pairing and chats work on a real iPhone, approvals were only tried in WebKit |
| C2 | The rest of the screens on a phone, opening without the Mac, and updates | Done; tried in WebKit, not on an iPhone |
| D | Notifications ([ADR 0044](decisions/0044-notifications.md)) | Done; tried with a pretend push service, not with Apple's |
| E | The Mac as a server, the end-to-end check, the security review, and a warning that disconnecting Google stops the plan's copy | Done, with pretend services |

- **Still to find out on the owner's Mac**: whether a program started by launchd may write to iCloud Drive (macOS
  protects it, and may refuse without asking), and what `tailscale serve` publishes (the names of the
  Mac and the tailnet end up in a public list of certificates, so they shouldn't be personal).
- **Done when** from the iPhone on cellular data (off home Wi-Fi) you can open your
  chats, continue one, and approve a confirmation; a revoked device is refused; and a
  nightly backup restores into a working Friday on a scratch data folder.

### 11. The cloud copy

Keep a continuous, encrypted copy of Friday's data in Supabase, without making her depend on the internet
([ADR 0047](decisions/0047-an-encrypted-copy-in-supabase.md), which replaces the design in ADR 0015). What the owner decided on
2027-01-01:

1. SQLite on the computer that runs Friday stays the main copy. She reads and writes only there.
2. Every change goes to Supabase in the background. Offline, changes wait and are sent later.
3. Everything is encrypted before it leaves the computer, with the passphrase of the backups.
4. One computer writes at a time. Another one can take over: it downloads everything and continues.
5. Supabase's Free plan. The nightly backups stay as they are.
6. When the internet is down, Friday can switch to a local model by herself, if that's turned on.

| Slice | Delivers | Status |
| --- | --- | --- |
| A | The decision, and noting every change that would have to be sent | Done |
| B | Encryption, the script for Postgres, and sending; on, off and status in both clients | Done; not tried with Supabase itself |
| C | Comparing both sides, warnings about space, restored backups, another passphrase or key | Done |
| D | Taking over on another computer, and the old one only reading ([ADR 0048](decisions/0048-taking-over-on-another-computer.md)) | Done; not tried with Supabase itself |
| E | A local model when the internet is down ([ADR 0049](decisions/0049-a-local-model-without-internet.md)) | Done; not tried with a real Ollama |
| F | Everything together offline and with two computers, a security review, and measuring | Done, with a Postgres on this computer and a pretend Ollama |

- **Still to find out with a real project**: whether the pooler lets a role in whose password the script only gave as a verifier; whether its certificate fits the authority
  that Friday has inside; and what Supabase says when a project is paused or full, so that Friday names the right reason.
- **Done when** a Friday without network still chats with a local model, searches and changes tasks, and everything arrives
  once when it's back; stopping her at any moment while she sends loses and duplicates nothing; a second computer takes over, and the first
  can't write to the copy any more; nobody finds a readable word in Postgres.
- **Not in this phase**: merging. After a takeover the old computer keeps what it hadn't sent, and shows it, but it can't add it to
  the copy. A possible later step: look at those changes one by one, and choose which to add.

### 6. Voice

Everything local ([ADR 0012](decisions/0012-local-speech.md)).

- "Friday" wake word, voice activity detection, whisper.cpp speech-to-text, Piper
  text-to-speech with a female voice. Barge-in to interrupt.
- **Done when** you can ask what's due today by voice, hands-free, on the M4.

### 7. Proactive Friday

- Morning briefing, deadline reminders, a nudge when a planned block starts.
- Menu-bar / tray icon (the desktop app) and a Today view.
- Long-term memory across conversations (sqlite-vec) for preferences and facts.

### 8. Coding sessions

- Friday starts a headless Claude Code session in a repo you name and reports
  progress on the work board; you can check in or stop it.

### 9. Several machines; Windows

- Nodes over QUIC or gRPC with one "brain" node (remote clients arrive in Phase 10).
- From Phase 11, another machine can take over, but only one works at a time. Several at once need more
  than that.
- Windows support (named pipes instead of Unix sockets; Credential Manager).

## Open questions

- Will UPR's mail go on working in Apple's Mail app after April 1, 2027? UPR allows neither a personal app nor
  forwarding, so Friday reads it there ([ADR 0046](decisions/0046-mail-through-the-mac.md)). Microsoft turns off what Mail uses then, and
  Apple has promised an update without a date. Publishing the calendar works.

## Settled

Answers given so far, recorded in [decisions/](decisions/README.md): Rust; daemon plus
thin clients; Gemini free tier as the default model; keys in the keychain; Tauri with
TypeScript for the app; local speech; Google and UPR Outlook both; Moodle at
`online.upr.edu` via its mobile web-service token; keep this repository; use Friday from
the iPhone through one always-on daemon (the Mac for now) over a private network; web search
through a separate search service (Tavily), not the model provider's; Gemini's free tier for
personal data too; Google is read through its MCP servers, which Google asks for from February 1, 2027
([ADR 0039](decisions/0039-reading-google-calendar-over-mcp.md), [ADR 0040](decisions/0040-reading-gmail-over-mcp.md)).

For Phase 10 (2026-12-31, now in decision records 0041 to 0044): a web app on the
iPhone, not a native one; the owner's MacBook as the server; everyday use from the phone, with keys,
accounts, settings, devices and restoring left to the Mac; a notification when an approval waits; and
nightly backups to iCloud Drive, encrypted with a passphrase.
