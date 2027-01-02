# Architecture

Friday is a long-running daemon that owns an AI agent and a database, plus thin clients
that talk to it over a local socket. This document describes the parts, how a request
flows through them, and the security model. For the reasons behind these choices, see
[decisions/](decisions/README.md).

## Overview

```mermaid
flowchart LR
    subgraph Clients
        CLI["friday (CLI)"]
        APP["Desktop app"]
        VOICE["Voice<br/>(Phase 6)"]
    end
    PHONE["Paired device"]
    subgraph fridayd
        SERVER["Socket server<br/>+ event broadcast"]
        REMOTE["Listener on 127.0.0.1<br/>(off by default)"]
        AGENT["Agent loop"]
        TOOLS["Tool registry"]
        STORE[("SQLite<br/>friday.db")]
    end
    PROVIDERS["Model providers<br/>Gemini · Claude · Ollama · vLLM"]
    KEYCHAIN["OS keychain"]
    INTEGRATIONS["Integrations<br/>(MCP servers)"]

    CLI -- "JSON lines over<br/>Unix socket (0600)" --> SERVER
    APP --> SERVER
    VOICE -.-> SERVER
    PHONE -- "HTTPS and WebSocket<br/>over Tailscale" --> REMOTE
    REMOTE --> SERVER
    SERVER --> AGENT
    AGENT --> TOOLS
    AGENT --> PROVIDERS
    AGENT --> STORE
    TOOLS --> STORE
    TOOLS -- "JSON lines over<br/>stdin and stdout" --> INTEGRATIONS
    PROVIDERS -. keys .-> KEYCHAIN
```

Dashed lines are planned. When the daemon isn't running, the CLI builds the same Friday
in its own process on the same database, so everything except the event stream works
without it.

## Crates and layers

The code is a Cargo workspace, layered by Domain-Driven Design
([ADR 0016](decisions/0016-domain-driven-design.md)). Arrows mean "depends on":

```mermaid
flowchart TD
    CLI["friday-cli"] --> CORE["friday-core"]
    DESKTOP["friday-desktop"] --> PROTOCOL
    DESKTOP -- "keychain, starting fridayd" --> INFRA
    DAEMON["fridayd"] --> CORE
    CORE --> INFRA["friday-infrastructure"]
    CORE --> PROTOCOL["friday-protocol"]
    CORE --> APP["friday-application"]
    INFRA --> APP
    APP --> DOMAIN["friday-domain"]
```

| Crate | Role |
| --- | --- |
| `friday-domain` | The model and its rules, one module per bounded context: `conversations`, `work`, `schedule`, `approvals`, `audit`, `settings`, `backups`, `cloud`, `devices`, `notifications`, `integrations`, `web`, `planning`, `assistant` (a turn). Repository traits. |
| `friday-application` | Use cases, one service per context, plus the agent loop (`agent.rs`), turns (`turns.rs`), naming conversations (`titles.rs`) and web access (`web.rs`). Ports (`ports.rs`): `Provider`, `Tool`, `IntegrationHost`, `WebSearch`, `PageReader`, `SecretStore`, `EventPublisher`, `Clock`. |
| `friday-infrastructure` | Adapters: `sqlite/`, `llm/`, `mcp/` (integrations), `web/` (search and reading pages), `tools/`, `backups/`, `cloud/` (the cloud copy), `secrets.rs` (keychain), `settings.rs` (`friday.toml`), `paths.rs`. |
| `friday-protocol` | The messages between `fridayd` and clients, their framing, and a socket client. Depends on none of the others. |
| `friday-core` | Puts it together: `Friday` (services wired to adapters), `Connection` (answers one client's messages), `permissions.rs` (what a paired device may do), `convert.rs` (wire format to domain and back), `tools.rs` (the work board and schedule as tools). |
| `fridayd` | The daemon binary: the socket, the listener for devices (`remote.rs`), and a `Connection` per client. |
| `friday-cli` | The `friday` binary. |
| `friday-desktop` | The desktop app, in `apps/desktop/src-tauri`; its interface is TypeScript, in `src`. The app for a phone uses the same screens; what's its own is in `phone`, and `fridayd` has it inside. |
| `friday-testkit` | Tests only: scratch daemons, a fake model server and a fake MCP server. |

`Connection` knows nothing about sockets. The CLI uses one directly when the daemon isn't
running, so both modes run the same code. A paired device's WebSocket has one for each of its lanes, opened with a
`Caller` that says which device it is ([ADR 0042](decisions/0042-paired-devices.md)).

## A request, end to end

```mermaid
sequenceDiagram
    participant U as User
    participant C as friday (CLI)
    participant D as fridayd
    participant A as Agent
    participant M as Model provider
    participant T as Tool
    participant S as Store

    U->>C: "Add a task to review chapter 7"
    C->>D: chat {conversation?, text}
    D->>S: create conversation (if new)
    D-->>C: turn_started {conversation}
    D->>S: load model context
    D->>A: run_turn
    A->>M: system prompt + messages + tool specs
    M-->>A: tool call save_task {...}
    A-->>C: tool_started (also broadcast)
    A->>T: call
    T->>S: insert task
    A->>S: audit: save_task ok
    A->>M: messages + tool result
    M-->>A: "Added it."
    A-->>C: text (also broadcast)
    A->>S: append the turn's messages
    D-->>C: done
```

Key properties of the loop (`crates/friday-application/src/agent.rs`):

- **One turn, many steps.** The model may call tools several times; each round trip is a
  step, capped at `max_steps`.
- **A busy model is asked again** by its adapter, for a few seconds and only before a reply has
  begun. For Claude, the SDK does this. When a Gemini model's requests for the day are used up, the
  adapter sends the same request to the next model in the provider's list; which one that is, is the
  domain's `Lineup` ([ADR 0036](decisions/0036-the-next-model-at-the-daily-limit.md)).
- **Without a connection, a model on this computer can answer.** `WithStandIn` in `friday-application` is a provider
  around two others, so the loop doesn't know. An adapter reports a failed connection as `NotReached`; the
  domain's `Reach` says when to try the usual model again ([ADR 0049](decisions/0049-a-local-model-without-internet.md)).
- **A failure keeps the progress.** A turn's messages are saved when it ends. If the model call
  fails, the reply is cut off at `max_tokens` or the steps run out, the messages up to the last tool
  results are saved, and the same question carries on from there. Stopped turns save nothing, and
  neither do requests that were turned down. Refusals and cut-off replies never enter the history
  ([ADR 0030](decisions/0030-failed-turns-keep-their-progress.md)).
- **Confirmation.** Before each call, the tool's `permission()` sees the input and the
  conversation: its private sources and what the user wrote. It allows the call, asks with a
  reason, or refuses. Asking goes through the approvals service; declining or refusing returns
  an error result to the model ([ADR 0021](decisions/0021-permission-per-call.md)).
- **Private content.** A tool says whose private content its answer holds. The conversation
  remembers that, and the model is chosen again at each step, so a private answer goes only to
  the provider meant for it ([ADR 0023](decisions/0023-private-conversations.md)).
- **Stable prompt.** The current time goes in a `<context>` block at the start of each
  user message, not in the system prompt, so the system prompt is identical on every
  request and providers can cache it.
- **Context limit.** Past `history_messages`, the model context restarts instead of being
  trimmed ([ADR 0007](decisions/0007-restart-context-instead-of-trimming.md)).

## Integrations

An integration is an MCP server: a separate program that offers tools
([ADR 0009](decisions/0009-integrations-as-mcp-servers.md)). `IntegrationService` decides when
to start, refresh and stop them, and keeps their tools in a `Toolbox`. Each turn begins with
Friday's own tools plus what's in it. `mcp/` runs the programs.

- **Failure stays small.** Starting may take 30 seconds and a call 60; then the process is
  stopped and the call fails. A crash fails the call it was answering, which isn't repeated,
  because it may have done its work. The next call starts a new process.
- **Starting Friday never waits for them.** The first turn gives them 3 seconds, then goes on
  with those that are ready.
- **Idle ones stop** after five minutes, and start when they're needed (NFR-1).
- **Little is taken on faith.** Tool names, descriptions, schemas and answers have size limits,
  and a server's tool is always called `<integration>__<tool>`, so it can't pose as one of
  Friday's. Servers can't use Friday's model or ask the user anything.
- **Little gets out.** A server sees a few ordinary environment variables and no keys. What it
  prints, and what it answers, isn't logged.

### Accounts

Moodle, Google and Outlook are read by servers of our own: `fridayd serve-account moodle`, in
`accounts/` ([ADR 0025](decisions/0025-moodle-sign-in.md), [ADR 0026](decisions/0026-google-sign-in.md),
[ADR 0028](decisions/0028-outlook-two-ways.md)). They
differ from the others in a few ways:

```mermaid
sequenceDiagram
    participant C as Client
    participant K as Keychain
    participant D as fridayd
    participant S as serve-account
    participant M as Moodle
    C->>M: opens the sign-in page in the browser
    C->>K: saves the token from the link
    C->>D: connect_integration
    D->>K: reads the token
    D->>S: starts it; the token is its first line of input
    D->>S: import
    S->>M: reads courses and what's due
    S-->>D: items
    D->>D: reconcile, save, announce once
```

- **Their sign-in** comes over standard input, never as an argument, a file or an environment
  variable. Google's and Microsoft's only get an access token, and are started again before it ends.
- **Their tools need no confirmation**: they only make requests that read. What writes the plan to
  Google Calendar is apart from them, with a sign-in of its own ([below](#planning)).
- **Google's calendar comes through Google's MCP server** (`accounts/google/events.rs`), which can leave events
  out without saying so. So `ImportService` asks about what's missing (`AccountItems::look_for`) before it counts as
  gone, and the user chooses the calendars. Disconnecting Google deletes what was copied from it
  ([ADR 0039](decisions/0039-reading-google-calendar-over-mcp.md)).
- **Gmail comes through Google's MCP server too** (`accounts/google/mail.rs`). It finds conversations, so Friday looks
  again at each email's time, sender and whether it's unread, and passes on how many Google left out
  ([ADR 0040](decisions/0040-reading-gmail-over-mcp.md)).
- **Mail goes through a use case**, `MailService`, and Friday's own tools `search_mail` and
  `read_mail`. An `Email` hides sign-in codes when it's created, so nothing beyond the adapter ever
  has one ([ADR 0027](decisions/0027-mail-hides-sign-ins.md)).
- **The Mail app is asked too** (`accounts/mac_mail/`, only on a Mac). The server runs `osascript` with a script that only reads,
  for the one account that the user chose. Nothing is copied from it, and nothing asks it at startup or on a timer. If the user
  says it's their Outlook mail, `MailService` looks there when Outlook itself has no mailbox
  ([ADR 0046](decisions/0046-mail-through-the-mac.md)).
- **Their items are copied** by `ImportService`, now and every 30 minutes; after a failure it tries
  again after 2 minutes, then more slowly. That goes by the clock, so time that the computer slept counts
  (`wait_by_the_clock`). What an import may change is a rule in the domain
  ([ADR 0024](decisions/0024-who-owns-imported-items.md)).

## Planning

`PlanService` (`friday-application/src/planning.rs`) collects what a plan depends on, and `planning/`
in the domain works it out: `free_time.rs` finds the free time in each day, `scheduler.rs` puts work
into it, `draft.rs` compares that with the blocks that are there, and `plan.rs` holds the blocks, the
open proposal and the rules about answering it ([ADR 0031](decisions/0031-plans-are-proposals.md)).

```mermaid
flowchart LR
    TASKS["Tasks with estimates"] --> DRAFT
    BUSY["Events, routines,<br/>study hours"] --> FREE["Free time"] --> DRAFT["Draft"]
    BLOCKS["Blocks"] --> DRAFT
    DRAFT --> PROPOSAL["Proposal"]
    PROPOSAL -- "the user approves<br/>the version they saw" --> CHECK{"Still free?"}
    CHECK -- yes --> BLOCKS
    CHECK -- no --> DRAFT
```

All of that is arithmetic on values: no model, no clock, no database, and the time zone is a
parameter. So it's tested with other zones, days when the clocks change, and random schedules
(`proptest`). The model only has `view_plan` and `make_plan`.

**Suggested tasks.** For a goal, an exam or an assignment, `planning/suggest.rs` asks the model once, without
tools, for steps with a title and minutes. The domain checks the answer (`Suggestion`): it drops what's empty
or there already, limits each step and the total, and sets the date itself. Suggestions are part of the
proposal, so they become tasks when the user approves it, and not before.

**The copy in Google Calendar** is the only thing Friday writes to an account, and it's off until the user
turns it on. `CopyService` runs in the daemon, when the plan changes, every 30 minutes, and when a client asks
for the plan or the schedule (`look_soon`, at most once a minute, because Google counts the calls). Refreshing
Google does it too, beside the import (`refresh.rs`), and each says how it went. It looks at what's in
the "Friday" calendar, takes over what the user moved or deleted there, and writes one change at a time, saving
each before and after. The rules are in `planning/copy.rs` (`Plan::observe`, `Plan::writes`); the port is
`PlanCalendar`, and `accounts/google/plan.rs` calls Google's MCP server
([ADR 0033](decisions/0033-the-plan-in-google-calendar.md)). No tool of the model's leads there.

The event of a block that went out of the plan is marked, and then deleted (`Plan::leftovers`, `CopyService::clear`).
Google may answer with a question instead. It waits until a client asks for it, and `CopyService::answer`, which
only the clients' messages reach, passes on what the user picked
([ADR 0038](decisions/0038-friday-deletes-her-own-events.md)). `accounts/google/tools.rs` speaks Google's protocol, for
reading too.

**Planning again.** `PlanService::keep_reviewing` runs in the daemon and wakes every night, when something arrives
or the plan changes (`Broadcast` tells it), and when a block turns out to be missed. Timers stand still while a
computer sleeps, so it compares the clock at least every ten minutes. `review` needs no model: it marks missed
blocks and renews the proposal. `look_at_news` then asks the model about new exams and assignments. The rules are in
`planning/review.rs` (`Plan::miss`, `to_prepare`, `may_ask`) and `Situation::is_current`
([ADR 0034](decisions/0034-planning-again.md)).

## Milestones and study material

`AdviceService` (`friday-application/src/advice.rs`) asks the model for milestones, for words to search with, and to
pick pages from what a search found, each time without tools. The rules are in the domain: `work/milestones.rs`
works out the dates, and `work/material.rs` only accepts the numbers of pages that were found. The client shows the
words, and sends back those the user agreed to ([ADR 0035](decisions/0035-milestones-and-material.md)).

## Providers

All providers implement one trait (`crates/friday-application/src/ports.rs`):

```rust
#[async_trait]
pub trait Provider: Send + Sync {
    fn name(&self) -> &str;
    fn model(&self) -> &str;
    async fn chat(&self, request: ChatRequest<'_>) -> Result<ChatResponse>;

    // Hands over text as the model writes it. This default suits providers that can't.
    async fn chat_streaming(&self, request: ChatRequest<'_>, _on_text: OnText<'_>) -> Result<ChatResponse> {
        self.chat(request).await
    }
}
```

**Streaming.** Clients show words as they arrive (`text_delta`), then the whole block
(`text`). When a provider can't stream, there are simply no deltas and the full reply
arrives at once. The OpenAI-compatible adapter always asks for a stream and takes what it
gets: server-sent events, a whole JSON reply from a server that ignores the request, or a
refusal, after which it asks again without streaming and remembers. A stream that breaks off
is an error, so half an answer is never saved.

Messages use one provider-neutral shape, serialized like the Claude Messages API.
Blocks a provider needs but Friday doesn't understand (Claude's thinking blocks,
Gemini's thought signatures) are kept verbatim as `ContentBlock::Opaque` and sent back
unchanged; an adapter drops other providers' opaque blocks, so a saved conversation can
switch providers ([ADR 0003](decisions/0003-provider-abstraction.md)).

| Adapter | Covers | Notes |
| --- | --- | --- |
| `claude.rs` | Claude API | Official `anthropic` SDK, beta Messages endpoint with server-side refusal fallbacks; `effort` setting. |
| `openai_compat.rs` | Gemini, Ollama, vLLM, OpenAI, LM Studio | `/chat/completions`; `reasoning_effort`; tool-call `extra_content` round-trips. |
| `local.rs` | The one that stands in without internet | Around `openai_compat.rs`. Asks Ollama before each request whether the model runs here and can use tools. |

## The daemon

`crates/fridayd/src/main.rs` (the socket) and `crates/friday-core/src/connection.rs` (the
messages):

- Listens on a Unix socket (`paths::socket_path()`), permissions `0600`. Refuses to
  start if another daemon answers on it; removes a stale socket left by a crash.
- Opens the socket first, then loads the provider in the background, so clients can connect
  (and show "loading" or "needs a key") while macOS asks about the keychain.
- One task per client connection. Requests are answered in order on each connection.
- **Turns outlive clients** ([ADR 0018](decisions/0018-turns-outlive-clients.md)): a turn
  finishes and is saved even if its client leaves, and any client can stop it or answer its
  approvals.
- **Settings apply at once**: after a change the assistant is rebuilt; running turns keep
  the one they started with.
- **One turn at a time per conversation** (`TurnService`): two clients can't run turns in the same conversation at
  once; different conversations run in parallel.
- **Reload each turn**: the session is loaded from the database at the start of every
  turn, so changes made by an in-process `friday` are never overwritten.
- **Event broadcast**: a `tokio::sync::broadcast` channel (1024 events). Turn activity
  goes both to the client that started the turn and to every subscriber; a subscriber
  that falls behind gets a `lagged` event and should refetch.
- Shuts down cleanly on Ctrl-C or SIGTERM and removes its socket.

## The desktop app

`apps/desktop` ([ADR 0011](decisions/0011-desktop-app-tauri-typescript.md),
[ADR 0019](decisions/0019-app-interface-react.md)):

```mermaid
flowchart LR
    SCREENS["Screens<br/>src/screens"] --> STATE["State<br/>src/state"]
    STATE --> TRANSPORT["Transport, Host<br/>src/transport.ts"]
    TRANSPORT -- "Tauri commands" --> RUST["src-tauri"]
    RUST -- socket --> DAEMON["fridayd"]
    RUST -- keys --> KEYCHAIN["OS keychain"]
```

- **The Rust side is a bridge** with no features of its own: `daemon.rs` talks to `fridayd`,
  `commands.rs` is what the interface may call.
- **One subscription** stays open and drives everything on screen. Its events say what to
  load again (`refresh` in `src/state/friday.tsx`), and build the turns that are running
  (`src/state/live.ts`). When a turn ends, the transcript takes its place.
- **Each request has its own connection**, so a slow one never blocks another.
- **When the subscription breaks**, the app shows that `fridayd` isn't running, keeps trying,
  and loads everything again once it's back.
- **The types come from Rust**: `src/protocol.ts` is generated from `friday-protocol`.

## Storage

One SQLite file, `friday.db`, in the data folder; schema and conventions in
[data-model.md](data-model.md) ([ADR 0008](decisions/0008-sqlite-local-storage.md)).
`Database` implements the domain's repositories. It holds one connection behind a mutex;
calls are short. WAL mode
and a busy timeout let the daemon and an in-process CLI share the file. It's the only place
that Friday reads from and writes to.

### The cloud copy

An encrypted copy of it in Supabase, if the user turns it on ([ADR 0047](decisions/0047-an-encrypted-copy-in-supabase.md)):

```mermaid
flowchart LR
    DB[("friday.db")] -- "triggers, in the same<br/>transaction" --> OUTBOX["cloud_outbox"]
    OUTBOX --> SEAL["encrypt a batch"] --> BATCH["cloud_batch"]
    BATCH -- "TLS, one transaction" --> PG[("Supabase:<br/>encrypted records")]
    PG -- "arrived" --> SENT["cloud_sent"]
```

- `CloudService` decides what happens next, and never makes anyone wait: it runs in `fridayd` only, and sends about three seconds after a
  change. When it can't, it tries again after a minute, and then less often, up to every half hour. Without changes, it looks at the
  copy every four hours and otherwise sleeps.
- Its ports are `CloudLog` (`sqlite/cloud.rs`: what has to be sent), `CloudVault` (`cloud/vault.rs`: keys and encryption),
  `CloudServer` (`cloud/server.rs`: Postgres) and `CloudLanding` (`sqlite/arrival.rs`: a new database from what's there). What goes into the encryption is in `cloud/seal.rs`, and what runs in Postgres in
  `cloud/setup.sql`.

**Taking over** ([ADR 0048](decisions/0048-taking-over-on-another-computer.md)): the new computer downloads and checks the copy, and only then claims it. Postgres gives
it the next epoch, and refuses whoever names an older one.

```mermaid
sequenceDiagram
    participant New as New computer
    participant PG as Supabase
    participant Old as Old computer
    New->>PG: download everything, as it is at one moment
    New->>New: check it, in a database beside its own
    New->>PG: claim: the next epoch is mine
    New->>PG: has anything arrived meanwhile? (then download again)
    New->>New: start again, and move the new database in
    Old->>PG: a batch, with the epoch it knows
    PG-->>Old: refused: another computer has taken over
    Old->>Old: start again, and only read
```

A computer that was taken over from only reads: a trigger protects the records, `permissions.rs` refuses the messages, and what runs by itself isn't started
(`start_what_runs_by_itself` in `friday-core`).

### Backups and restoring

`BackupService` decides when, and `FolderVault` (`backups/` in `friday-infrastructure`) makes the files: a snapshot in
memory, `tar`, `age`, and one rename at the end ([ADR 0041](decisions/0041-encrypted-backups.md)). Restoring replaces the
file that everything else has open, so it isn't a use case of a running Friday. A client puts the files ready
(`backups/restore.rs`) and sends `apply_restore`; `fridayd` ends its runtime, becomes a new process with `exec`, and
moves them in before it opens the database. Taking over from the cloud copy ends the same way.

## Security model

| Concern | Measure |
| --- | --- |
| Who can talk to Friday | Only the user's OS account: the socket and the database are mode `0600`. The listener for devices is off by default, on `127.0.0.1`, and wants a device's token from everyone ([ADR 0042](decisions/0042-paired-devices.md)). |
| A lost or stolen phone | It can't change settings, keys, accounts, backups or devices: `permissions.rs` decides for every message, with no default. Taking away its access closes its connections. Friday signs what it does, so the audit log can be trusted. |
| Pages and programs that try the listener | Exact `Host` and `Origin`; a cookie that scripts can't read and other sites can't send; pairing codes with five tries; limits on connections, sizes and silence. Tokens are stored as hashes and never logged. |
| Another program on Friday's port | While `fridayd` is off, any program on the computer can listen there, and the private network would hand it what the phone sends, its cookie included. Nothing in Friday can prevent it. She says that the port is taken when she starts; [what to do](operations.md#troubleshooting). |
| API keys and tokens | OS keychain only (macOS Keychain, Linux Secret Service), service `friday`, one entry per provider or integration. An instance with `FRIDAY_DATA_DIR` has entries of its own. Never in `friday.toml`, the repository or logs ([ADR 0005](decisions/0005-secrets-in-os-keychain.md)). Environment variables are an opt-in alternative for keys. |
| Unwanted actions | Tools with external effects require confirmation; internal changes are reversible and audited ([ADR 0006](decisions/0006-confirm-external-side-effects.md)). |
| Prompt injection | What integrations return, and how they describe their tools, is untrusted. It's marked as information for the model, but the guarantee is in code: a tool that may change something asks, whatever the model was told ([ADR 0021](decisions/0021-permission-per-call.md)). The same goes for web pages and search results. |
| Leaks through searches and addresses | A page opens without asking only if the user wrote its address or a search found it. Once private content is in a conversation, searches and other integrations' tools ask first ([ADR 0022](decisions/0022-web-access-built-in.md), [ADR 0023](decisions/0023-private-conversations.md)). |
| Reaching inside the home network | `read_page` connects only to public addresses that were checked first, on every redirect (`web/guard.rs`). |
| Accounts | Read-only by construction. The sign-in goes from the keychain to one process, over its input. Redirects aren't followed (a published calendar's only within Outlook), so it can't be sent elsewhere, and error messages never quote what a service answered. |
| Mail | Read when asked, and kept only in the conversation that asked. Sign-in codes, resets and sign-in links are hidden in the domain, before any model or log. |
| The Mail app | macOS asks the user once whether `fridayd` may control Mail, and that permission isn't limited to reading. Friday's script is: it has no command that changes anything, and a test checks it. What's looked for is never part of the script. |
| Integrations | They run as the user, so only `friday.toml` can add one, never a client. None starts until the user connects it. |
| The app's webview | It may call only Friday's own commands and move its window (`capabilities/main.json`), and its content policy allows no network. Replies can't run HTML or load images. Only web links open, when clicked, and one that neither the user nor a search gave shows its whole address first ([ADR 0029](decisions/0029-links-show-where-they-go.md)). |
| The page on the phone | Only `fridayd`'s own files run in it, and it can talk only to its own address. It keeps nothing of the user's ([ADR 0043](decisions/0043-web-app-for-the-iphone.md)). |
| Notifications | They say only that Friday needs the user, and are encrypted for the phone. The phone gives the address, so only Apple's push service counts, and redirects aren't followed ([ADR 0044](decisions/0044-notifications.md)). |
| Backups | Encrypted with a passphrase before anything is written. Keys and sign-ins aren't in them. |
| The cloud copy | Encrypted on this computer with a key that Supabase never gets; only sizes, counts and times can be seen there. The server's certificate has to come from Supabase's own authority. Friday signs in with a role that can only run her functions, and Supabase's public roles can't. Changed, swapped or missing records are noticed ([what others could still do](decisions/0047-an-encrypted-copy-in-supabase.md#what-others-could-see-and-do)). |
| Two computers that both write | Only one holds the newest epoch, and Postgres compares it in every write. The other one's own database refuses changes too ([ADR 0048](decisions/0048-taking-over-on-another-computer.md)). |
| Data leaving the machine | To Supabase, encrypted, if the user turned on the cloud copy. To Apple, that a phone gets a notification, if the user turned them on. To the model provider the user configured, and what is searched for to Tavily. The default (Gemini free tier) lets Google use content to improve its products; see [ADR 0004](decisions/0004-gemini-free-tier-default.md). |

## Platform support

macOS and Linux are supported; the CI runs on both. On Windows the CLI builds and runs
in-process, but the daemon exits with a "not yet supported" message (Unix sockets);
Windows support is Phase 9.

## Planned changes to this architecture

- **Phase 6**: a voice front end process (wake word, speech-to-text, text-to-speech).
- **Phase 9**: daemons on several machines with one "brain" node.
