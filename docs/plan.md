# Plan: building Friday

> **Temporary document.** This is the working roadmap while Friday is being built. As
> each phase lands, its results are described in the standalone docs
> ([features.md](features.md), [architecture.md](architecture.md) and the rest). When
> every phase is done, this file is deleted. See [README.md](README.md#about-planmd).

Friday is a fresh start in Rust. The earlier Python "Blue Drop" organizer is archived at
the git tag `blue-drop-archive`. Requirements are in [requirements.md](requirements.md);
the reasons behind major choices are in [decisions/](decisions/README.md).

## Where we are

| Phase | Delivers | Status |
| --- | --- | --- |
| 0 | Workspace, CI, archive of the old code | Done |
| 1 | Daemon, CLI, providers, agent loop | Done |
| 2 | Database: saved conversations, work board, schedule, audit log, event stream | Done |
| 3 | Desktop app v1 | **Next** |
| 4 | Read-only integrations: calendars, email, Moodle | Planned |
| 5 | Planner and calendar writes | Planned |
| 6 | Voice | Planned |
| 7 | Proactive briefings, menu bar, Today view | Planned |
| 8 | Coding sessions | Planned |
| 9 | Several machines; Windows | Planned |

## Phases

Each phase lists what it delivers and how we know it's done.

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

### 3. Desktop app v1 (next)

A Tauri app (Rust backend, TypeScript UI) that connects to `fridayd`
([ADR 0011](decisions/0011-desktop-app-tauri-typescript.md)).

- **Chats**: every conversation from every client, searchable; reopen and continue any;
  rename and archive. Turns stream live (event stream).
- **Work board**: goals and tasks; keep, pause, reprioritize or drop each one.
- **Approvals**: confirmation requests answered from the app, even for turns started
  elsewhere (needs daemon support: route `confirm_request` to any subscribed client).
- **Settings**: provider and model, read from and written to `friday.toml`.
- Daemon additions this needs: work-board requests in the protocol (list and save goals
  and tasks, emit `work_updated` events); approvals routing; protocol version 3.
- **Done when** you can do everything the CLI does from the app, plus manage the work
  board, and a confirmation raised by a CLI turn can be approved in the app.

### 4. Read-only integrations

Each integration is an MCP server Friday connects to
([ADR 0009](decisions/0009-integrations-as-mcp-servers.md)).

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
- **Done when** Friday can answer "what's due this week?" from Moodle and both calendars.

### 5. Planner

The core feature ([ADR 0010](decisions/0010-planner-llm-estimates-code-schedules.md)).

- The model breaks goals into tasks and estimates effort; deterministic code finds free
  time (calendar busy time, routines, sleep) and places study blocks.
- Adaptive horizon: a nightly re-plan and one when something new arrives; works out
  how much lead time each exam needs (1, 2 or 3+ weeks) from how full those weeks are.
- Plans are proposed on the work board for approval, then written to a calendar
  behind confirmation. Conflicts are never overwritten: Friday asks, with options.
- Re-plans when a block is missed.
- **Done when** Friday proposes a sensible two-week study plan for a real exam around a
  real calendar, and writes it after approval.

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

- Nodes over QUIC or gRPC with one "brain" node; the app connects to a remote daemon.
- Windows support (named pipes instead of Unix sockets; Credential Manager).
- Revisit storage: sync or a shared database across machines.

## Open questions

- Phase 4: keep the Gemini free tier for personal data, pay for the paid tier, or
  route private requests to a local model?
- Phase 4: will UPR's Microsoft 365 allow a personal app to read mail and calendar?
- Phase 5: which calendar do plans get written to (Google, Outlook, or Friday's own)?

## Settled

Answers given so far, recorded in [decisions/](decisions/README.md): Rust; daemon plus
thin clients; Gemini free tier as the default model; keys in the keychain; Tauri with
TypeScript for the app; local speech; Google and UPR Outlook both; Moodle at
`online.upr.edu` via its mobile web-service token; keep this repository.
