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
| 4 | Web access and read-only integrations: calendars, email, Moodle | Planned |
| 5 | Planner and calendar writes | Planned |
| 10 | Remote access and iPhone, with the Mac as the server; automatic backups | Planned |
| 11 | Cloud storage on Supabase Postgres | Planned |
| 6 | Voice | Planned |
| 7 | Proactive briefings, menu bar, Today view | Planned |
| 8 | Coding sessions | Planned |
| 9 | Several machines; Windows | Planned |

The table is in build order. Phase numbers are names, not positions: decision records
refer to them, so phases added later get new numbers (10 and 11) instead of renumbering.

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
  [ADR 0013](decisions/0013-moodle-via-mobile-web-service-token.md)). Courses,
  assignments, due dates, grades. Imported as tasks (`source = moodle`).
- Calendar events are imported into `events` with their `source` and `external_id`.
- Decide before this phase: whether to keep the Gemini free tier once email and Moodle
  data flow through it (Google may use free-tier content to improve its products;
  [ADR 0004](decisions/0004-gemini-free-tier-default.md)).
- **Done when** Friday can answer "what's due this week?" from Moodle and both calendars,
  and a question about today's news with links to where it read the answer.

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
- **iPhone client**: chats (list, search, continue, live turns), work board and
  approvals. Either an installable web app served by the daemon or a Tauri 2 iOS app
  sharing the desktop UI; decided at the start of the phase (see open questions).
- **Mac as a server**: the daemon already starts at login and restarts if it stops;
  document the Energy settings that keep the Mac awake on power, and show in
  `friday status` when remote access is on and which devices are paired.
- **Automatic backups** (the safety net until Phase 11, and kept after): the daemon
  writes a nightly copy of the database with SQLite's online backup to a folder the
  owner picks (for example iCloud Drive), keeps the last N, and `friday backup` /
  `friday restore` do it by hand.
- **Done when** from the iPhone on cellular data (off home Wi-Fi) you can open your
  chats, continue one, and approve a confirmation; a revoked device is refused; and a
  nightly backup restores into a working Friday on a scratch data folder.

### 11. Cloud storage on Supabase

Move Friday's data to a hosted PostgreSQL database on Supabase, so chats and records
survive losing the Mac and follow the daemon to any machine
([ADR 0015](decisions/0015-supabase-postgres-storage.md), which supersedes
[ADR 0008](decisions/0008-sqlite-local-storage.md) from this phase).

- **PostgreSQL implementations of the repositories** beside the SQLite ones (the traits are
  already async, since each call becomes a network round trip). Postgres client crate chosen in this
  phase and recorded in [technology.md](technology.md).
- **Postgres migrations** beside the SQLite ones, same numbers; store tests run against
  both, with Postgres as a CI service.
- **Configuration**: a `[storage]` section in `friday.toml` picks the backend; the
  connection string is a keychain secret (`friday auth set supabase`).
- **Locked down**: daemon-only access over TLS with a dedicated role; row-level security
  on every table with no policies, so Supabase's public API keys can read nothing.
- **Migration command**: `friday storage migrate --to postgres` (and `--to sqlite`)
  copies everything, compares row counts, then switches the config.
- **Backups stay on**: Friday's own nightly backups continue (the Supabase Free plan
  has none), now as an export from Postgres.
- If Phase 7 hasn't landed yet, long-term memory is built on pgvector instead of
  sqlite-vec.
- **Done when** the daemon runs on Supabase with all existing data migrated (counts
  match); stopping the Mac's daemon and starting one on another machine against the same
  database shows the same chats on the iPhone; and a restore from Friday's own backup
  works.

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
- Shared storage across machines comes from Phase 11.
- Windows support (named pipes instead of Unix sockets; Credential Manager).

## Open questions

- Phase 4: keep the Gemini free tier for personal data, pay for the paid tier, or
  route private requests to a local model?
- Phase 4: which search service (such as Brave Search or Tavily)? Compare current prices,
  free allowances, terms and privacy. That it's a separate service is settled
  ([ADR 0020](decisions/0020-separate-search-service.md)).
- Phase 4: will UPR's Microsoft 365 allow a personal app to read mail and calendar?
- Phase 5: which calendar do plans get written to (Google, Outlook, or Friday's own)?
- Phase 10: iPhone client as an installable web app (no Apple developer account; web
  push for approvals) or a native Tauri iOS app (shares the desktop UI; the $99/year
  Apple Developer Program, or reinstalling every 7 days)?
- Phase 10: which Mac is the server, and can it stay awake (on power, lid open or an
  external display)?
- Phase 11: Supabase Free (500 MB, no automatic backups, pauses after a week idle) or
  Pro ($25/month, daily backups)?
- Phase 11: encrypt message content before it leaves the daemon (more private, but no
  server-side search)? And what should Friday do when the internet is down?

## Settled

Answers given so far, recorded in [decisions/](decisions/README.md): Rust; daemon plus
thin clients; Gemini free tier as the default model; keys in the keychain; Tauri with
TypeScript for the app; local speech; Google and UPR Outlook both; Moodle at
`online.upr.edu` via its mobile web-service token; keep this repository; use Friday from
the iPhone through one always-on daemon (the Mac for now) over a private network; move
storage to Supabase Postgres eventually so data survives losing a machine; web search
through a separate search service, not the model provider's.
