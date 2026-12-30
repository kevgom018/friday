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
    subgraph fridayd
        SERVER["Socket server<br/>+ event broadcast"]
        AGENT["Agent loop"]
        TOOLS["Tool registry"]
        STORE[("SQLite<br/>friday.db")]
    end
    PROVIDERS["Model providers<br/>Gemini · Claude · Ollama · vLLM"]
    KEYCHAIN["OS keychain"]
    INTEGRATIONS["MCP servers (Phase 4)<br/>Google · Outlook · Moodle"]

    CLI -- "JSON lines over<br/>Unix socket (0600)" --> SERVER
    APP --> SERVER
    VOICE -.-> SERVER
    SERVER --> AGENT
    AGENT --> TOOLS
    AGENT --> PROVIDERS
    AGENT --> STORE
    TOOLS --> STORE
    TOOLS -.-> INTEGRATIONS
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
| `friday-domain` | The model and its rules, one module per bounded context: `conversations`, `work`, `schedule`, `approvals`, `audit`, `settings`, `assistant` (a turn). Repository traits. |
| `friday-application` | Use cases, one service per context, plus the agent loop (`agent.rs`), turns (`turns.rs`) and naming conversations (`titles.rs`). Ports (`ports.rs`): `Provider`, `Tool`, `EventPublisher`, `Clock`. |
| `friday-infrastructure` | Adapters: `sqlite/`, `llm/`, `tools/`, `secrets.rs` (keychain), `settings.rs` (`friday.toml`), `paths.rs`. |
| `friday-protocol` | The messages between `fridayd` and clients, their framing, and a socket client. Depends on none of the others. |
| `friday-core` | Puts it together: `Friday` (services wired to adapters), `Connection` (answers one client's messages), `convert.rs` (wire format to domain and back), `tools.rs` (the work board and schedule as tools). |
| `fridayd` | The daemon binary: the socket, and a `Connection` per client. |
| `friday-cli` | The `friday` binary. |
| `friday-desktop` | The desktop app, in `apps/desktop/src-tauri`; its interface is TypeScript. |
| `friday-testkit` | Tests only: scratch daemons and a fake model server. |

`Connection` knows nothing about sockets. The CLI uses one directly when the daemon isn't
running, so both modes run the same code.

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
- **All or nothing.** A turn's messages are saved only when it finishes. If the model
  call fails, the reply is cut off at `max_tokens`, or the model refuses, the session and
  the database are left exactly as before. Refusals and cut-off replies never enter the
  history.
- **Confirmation.** A tool whose `needs_confirmation()` is true asks the client before
  running, through the approvals service. Declining returns an error result to the model.
- **Stable prompt.** The current time goes in a `<context>` block at the start of each
  user message, not in the system prompt, so the system prompt is identical on every
  request and providers can cache it.
- **Context limit.** Past `history_messages`, the model context restarts instead of being
  trimmed ([ADR 0007](decisions/0007-restart-context-instead-of-trimming.md)).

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
and a busy timeout let the daemon and an in-process CLI share the file. Phase 11 moves
the main store to Supabase Postgres behind the same repositories
([ADR 0015](decisions/0015-supabase-postgres-storage.md)).

## Security model

| Concern | Measure |
| --- | --- |
| Who can talk to Friday | Only the user's OS account: the socket and the database are mode `0600`. There is no network listener yet; Phase 10 adds one for paired devices over a private network ([ADR 0014](decisions/0014-remote-access-over-private-network.md)). |
| API keys and tokens | OS keychain only (macOS Keychain, Linux Secret Service), service `friday`, one entry per provider or integration. Never in `friday.toml`, the repository or logs ([ADR 0005](decisions/0005-secrets-in-os-keychain.md)). Environment variables are an opt-in alternative for keys. |
| Unwanted actions | Tools with external effects require confirmation; internal changes are reversible and audited ([ADR 0006](decisions/0006-confirm-external-side-effects.md)). |
| Prompt injection (Phase 4+) | Email, calendar and Moodle content is untrusted. Confirmation on external effects is the main defense; read-only integrations come first. |
| The app's webview | It may call only Friday's own commands and move its window (`capabilities/main.json`), and its content policy allows no network. Replies can't run HTML or load images; only web links open, when clicked. |
| Data leaving the machine | Only to the model provider the user configured. The default (Gemini free tier) lets Google use content to improve its products; see [ADR 0004](decisions/0004-gemini-free-tier-default.md). |

## Platform support

macOS and Linux are supported; the CI runs on both. On Windows the CLI builds and runs
in-process, but the daemon exits with a "not yet supported" message (Unix sockets);
Windows support is Phase 9.

## Planned changes to this architecture

- **Phase 4**: an MCP client in `friday-infrastructure`; integrations run as MCP servers. Web
  search goes through a separate search service
  ([ADR 0020](decisions/0020-separate-search-service.md)).
- **Phase 5**: a scheduler task in the daemon for nightly re-planning.
- **Phase 10**: an optional WebSocket listener on localhost, published to the owner's
  devices over Tailscale, with per-device tokens; an iPhone client
  ([ADR 0014](decisions/0014-remote-access-over-private-network.md)). Nightly backups.
- **Phase 11**: PostgreSQL implementations of the repositories beside the SQLite ones;
  Supabase Postgres becomes the main store
  ([ADR 0015](decisions/0015-supabase-postgres-storage.md)).
- **Phase 6**: a voice front end process (wake word, speech-to-text, text-to-speech).
- **Phase 9**: daemons on several machines with one "brain" node.
