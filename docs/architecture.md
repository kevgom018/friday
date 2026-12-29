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
        APP["Desktop app<br/>(Phase 3)"]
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
    APP -.-> SERVER
    VOICE -.-> SERVER
    SERVER --> AGENT
    AGENT --> TOOLS
    AGENT --> PROVIDERS
    AGENT --> STORE
    TOOLS --> STORE
    TOOLS -.-> INTEGRATIONS
    PROVIDERS -. keys .-> KEYCHAIN
```

Dashed lines are planned. When the daemon isn't running, the CLI builds the same agent
in its own process on the same database, so everything except the event stream works
without it.

## Crates

The code is a Cargo workspace (`Cargo.toml`) with three crates:

| Crate | Path | Role |
| --- | --- | --- |
| `friday-core` | `crates/friday-core` | The brain: config, providers, agent loop, tools, store, IPC types. Everything that isn't a user interface. |
| `fridayd` | `crates/fridayd` | The daemon binary: socket server, per-conversation locking, event broadcast. |
| `friday-cli` | `crates/friday-cli` | The `friday` binary: REPL, one-shot questions, history, admin commands. |

Modules of `friday-core`:

| Module | Responsibility |
| --- | --- |
| `config` | Loads and validates `friday.toml` ([configuration.md](configuration.md)). |
| `paths` | Where files live on each OS; `FRIDAY_DATA_DIR` override. |
| `secrets` | Get, set and delete keys in the OS keychain (service `friday`). |
| `llm` | Provider-neutral message types and the `Provider` trait; adapters in `llm/claude.rs` and `llm/openai_compat.rs`. |
| `agent` | The agent loop, `Session`, `TurnIo` (how a turn talks to its client) and the system prompt. |
| `tools` | The `Tool` trait and registry; built-in tools (`tools/builtin.rs`) and work-board tools (`tools/work.rs`). |
| `store` | The SQLite database: conversations, work board, schedule, audit log ([data-model.md](data-model.md)). |
| `ipc` | Socket message types and framing ([ipc-protocol.md](ipc-protocol.md)). |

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

Key properties of the loop (`crates/friday-core/src/agent.rs`):

- **One turn, many steps.** The model may call tools several times; each round trip is a
  step, capped at `max_steps`.
- **All or nothing.** A turn's messages are saved only when it finishes. If the model
  call fails, the reply is cut off at `max_tokens`, or the model refuses, the session and
  the database are left exactly as before. Refusals and cut-off replies never enter the
  history.
- **Confirmation.** A tool whose `needs_confirmation()` is true asks the client before
  running (`TurnIo::confirm`). Declining returns an error result to the model.
- **Stable prompt.** The current time goes in a `<context>` block at the start of each
  user message, not in the system prompt, so the system prompt is identical on every
  request and providers can cache it.
- **Context limit.** Past `history_messages`, the model context restarts instead of being
  trimmed ([ADR 0007](decisions/0007-restart-context-instead-of-trimming.md)).

## Providers

All providers implement one trait (`crates/friday-core/src/llm/mod.rs`):

```rust
#[async_trait]
pub trait Provider: Send + Sync {
    fn name(&self) -> &str;
    fn model(&self) -> &str;
    async fn chat(&self, request: ChatRequest<'_>) -> Result<ChatResponse>;
}
```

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

`crates/fridayd/src/main.rs`:

- Listens on a Unix socket (`paths::socket_path()`), permissions `0600`. Refuses to
  start if another daemon answers on it; removes a stale socket left by a crash.
- One task per client connection. Requests are answered in order on each connection.
- **Per-conversation lock**: two clients can't run turns in the same conversation at
  once; different conversations run in parallel.
- **Reload each turn**: the session is loaded from the database at the start of every
  turn, so changes made by an in-process `friday` are never overwritten.
- **Event broadcast**: a `tokio::sync::broadcast` channel (256 events). Turn activity
  goes both to the client that started the turn and to every subscriber; a subscriber
  that falls behind gets a `lagged` event and should refetch.
- Shuts down cleanly on Ctrl-C or SIGTERM and removes its socket.

## Storage

One SQLite file, `friday.db`, in the data folder; schema and conventions in
[data-model.md](data-model.md) ([ADR 0008](decisions/0008-sqlite-local-storage.md)).
`Store` holds one connection behind a mutex; calls are short and synchronous. WAL mode
and a busy timeout let the daemon and an in-process CLI share the file. Phase 11 moves
the main store to Supabase Postgres behind the same interface
([ADR 0015](decisions/0015-supabase-postgres-storage.md)).

## Security model

| Concern | Measure |
| --- | --- |
| Who can talk to Friday | Only the user's OS account: the socket and the database are mode `0600`. There is no network listener yet; Phase 10 adds one for paired devices over a private network ([ADR 0014](decisions/0014-remote-access-over-private-network.md)). |
| API keys and tokens | OS keychain only (macOS Keychain, Linux Secret Service), service `friday`, one entry per provider or integration. Never in `friday.toml`, the repository or logs ([ADR 0005](decisions/0005-secrets-in-os-keychain.md)). Environment variables are an opt-in alternative for keys. |
| Unwanted actions | Tools with external effects require confirmation; internal changes are reversible and audited ([ADR 0006](decisions/0006-confirm-external-side-effects.md)). |
| Prompt injection (Phase 4+) | Email, calendar and Moodle content is untrusted. Confirmation on external effects is the main defense; read-only integrations come first. |
| Data leaving the machine | Only to the model provider the user configured. The default (Gemini free tier) lets Google use content to improve its products; see [ADR 0004](decisions/0004-gemini-free-tier-default.md). |

## Platform support

macOS and Linux are supported; the CI runs on both. On Windows the CLI builds and runs
in-process, but the daemon exits with a "not yet supported" message (Unix sockets);
Windows support is Phase 9.

## Planned changes to this architecture

- **Phase 3**: the desktop app as a second client; approvals routed to any subscribed
  client; work-board requests in the protocol.
- **Phase 4**: an MCP client in `friday-core`; integrations run as MCP servers.
- **Phase 5**: a scheduler task in the daemon for nightly re-planning.
- **Phase 10**: an optional WebSocket listener on localhost, published to the owner's
  devices over Tailscale, with per-device tokens; an iPhone client
  ([ADR 0014](decisions/0014-remote-access-over-private-network.md)). Nightly backups.
- **Phase 11**: `Store` becomes an async interface with SQLite and PostgreSQL backends;
  Supabase Postgres becomes the main store
  ([ADR 0015](decisions/0015-supabase-postgres-storage.md)).
- **Phase 6**: a voice front end process (wake word, speech-to-text, text-to-speech).
- **Phase 9**: daemons on several machines with one "brain" node.
