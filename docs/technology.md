# Technology

The languages, libraries and tools Friday uses, and why. Versions are those in
`Cargo.lock` at the time of writing; `Cargo.toml` (workspace dependencies) is the source
of truth.

## Language and toolchain

| Item | Choice | Why |
| --- | --- | --- |
| Language | **Rust**, edition 2024 | Native speed and a small footprint for an always-on daemon, memory safety without a garbage collector, one static binary per platform ([ADR 0001](decisions/0001-rust.md)). |
| Minimum Rust | 1.94.1 (`rust-version` in `Cargo.toml`) | Required by the official Anthropic SDK. |
| Toolchain | stable, via `rust-toolchain.toml` (rustfmt, clippy) | Everyone builds with the same channel and components. |
| Formatting | rustfmt, `max_width = 120` (`rustfmt.toml`) | |
| Linting | clippy with `-D warnings` | Warnings fail CI. |
| CI | GitHub Actions on `ubuntu-latest` and `macos-latest` (`.github/workflows/ci.yml`) | NFR-2, NFR-10. |
| Release profile | thin LTO, one codegen unit, stripped | Smaller, faster binaries. |

## Libraries (Rust crates)

| Crate | Version | Used for | Why this one |
| --- | --- | --- | --- |
| `tokio` | 1.55 | Async runtime: sockets, timers, signals, tasks | The standard async runtime; everything below integrates with it. |
| `anthropic` | 0.1 (beta) | Claude API adapter | Anthropic's official Rust SDK: typed requests, credentials from `ant auth login` or environment. Beta, so pinned to 0.1. |
| `reqwest` | 0.12 (rustls) | OpenAI-compatible adapter (Gemini, Ollama, vLLM) | Mature HTTP client; rustls avoids an OpenSSL dependency, which keeps Linux builds portable. |
| `serde`, `serde_json` | 1 | All JSON: messages, tools, IPC, stored content | The standard. |
| `toml`, `toml_edit` | 0.8, 0.22 | Reading and editing `friday.toml` | `toml_edit` keeps the user's comments and layout. |
| `tokio-util` | 0.7 | Stopping a turn (`CancellationToken`) | From the Tokio project. |
| `rusqlite` | 0.44 (`bundled`) | The database | Thin, synchronous SQLite bindings; `bundled` compiles SQLite into the binary, so there's no system dependency or version skew ([ADR 0008](decisions/0008-sqlite-local-storage.md)). |
| `keyring` | 3.6 | OS keychain (macOS Keychain, Linux Secret Service, Windows Credential Manager) | One API for all three platforms ([ADR 0005](decisions/0005-secrets-in-os-keychain.md)). On Linux it needs `libdbus-1-dev` to build. |
| `directories` | 5 | Per-OS config, data and runtime folders | Follows each platform's conventions (XDG on Linux). |
| `clap` | 4 (derive) | Command-line parsing for both binaries | |
| `chrono` | 0.4 | Dates, times and time zones | |
| `uuid` | 1 (v4) | Record ids | Random ids keep short prefixes unique ([data-model.md](data-model.md)). |
| `async-trait` | 0.1 | `async fn` in `dyn`-compatible traits (`Provider`, `Tool`, repositories) | Native async traits aren't object-safe yet. |
| `anyhow` | 1 | Error handling with context | An application, not a library: one error type with a readable chain is enough. |
| `tracing`, `tracing-subscriber` | 0.1, 0.3 | Logging (`RUST_LOG`) | Structured, levels per module. |
| `rpassword` | 7 | Hidden key entry in `friday auth set` | |
| `tempfile` (dev) | 3 | Temporary folders in tests | |
| `tauri`, `tauri-build` | 2.13, 2.8 | The desktop app's window and its bridge to the interface | [ADR 0011](decisions/0011-desktop-app-tauri-typescript.md). |
| `tauri-plugin-opener`, `-single-instance`, `-window-state` | 2 | Links in the browser; one window; its size and place remembered | From the Tauri project. |
| `ts-rs` (dev) | 12 | TypeScript types from the protocol's Rust types | Follows `serde`'s attributes, and only runs in tests. |

## The app's interface (npm packages)

In `apps/desktop/package.json`, exact versions in `package-lock.json`
([ADR 0019](decisions/0019-app-interface-react.md)). Building it needs Node.js 22 or later.

| Package | Used for | Why this one |
| --- | --- | --- |
| `react`, `react-dom` 19 | The interface | The most material to learn from; every library below supports it. |
| `typescript` 7, `vite` 8 | Types; building and the development server | |
| `react-aria-components` | Menus, lists, dialogs, fields | Keyboard and screen readers done right, without a look of its own. |
| `@tanstack/react-query` | What's been read from the daemon, and when to read it again | |
| `react-markdown`, `remark-gfm` | Friday's replies | Never runs HTML from a reply. |
| `@fontsource-variable/inter`, `-/jetbrains-mono` | Type | Built into the app; nothing is loaded from the network. |
| `@biomejs/biome` (dev) | Formatting and linting | One fast tool instead of two. |
| `vitest`, `jsdom`, `@testing-library/*` (dev) | Tests that use the interface by its visible names | |

## External services and programs

| Service | Role | Notes |
| --- | --- | --- |
| **Gemini API** (default) | Model provider | OpenAI-compatible endpoint `https://generativelanguage.googleapis.com/v1beta/openai`; default model `gemini-helium`; free tier ([ADR 0004](decisions/0004-gemini-free-tier-default.md)). |
| **Claude API** | Model provider | `claude-opus-5-5` at `medium` effort, with server-side refusal fallbacks. Billed to the Claude Console organization. |
| **Ollama** | Local model provider | Runs models such as `qwen3:8b` on the user's machine; free and private. |
| **vLLM** | Self-hosted model provider | For a GPU box on the network. |
| launchd / systemd | Runs `fridayd` at login | `packaging/`, installed by `scripts/install.sh`. |

## Planned

| Phase | Technology | Purpose |
| --- | --- | --- |
| 4 | **MCP** (Model Context Protocol), Rust SDK `rmcp` | Integrations as separate servers ([ADR 0009](decisions/0009-integrations-as-mcp-servers.md)). |
| 4 | A web search service with its own key (which one is chosen in Phase 4) | Web search with any model ([ADR 0020](decisions/0020-separate-search-service.md)). |
| 4 | Google APIs (Gmail, Calendar), Microsoft Graph, Moodle web services | Integrations. |
| 6 | **whisper.cpp** (via `whisper-rs`), **Piper**, a local wake-word model (openWakeWord or similar, via ONNX Runtime), `cpal` for audio | Local voice ([ADR 0012](decisions/0012-local-speech.md)). |
| 7 | **sqlite-vec** | Long-term memory (vector search inside SQLite). |
| 9 | QUIC or gRPC | Daemons on several machines. |
| 10 | **Tailscale** | Private network that publishes the daemon's localhost listener to the owner's devices over HTTPS ([ADR 0014](decisions/0014-remote-access-over-private-network.md)). |
| 11 | **Supabase** (hosted PostgreSQL) | Main store, so data survives losing a machine; Postgres client crate chosen in Phase 11 ([ADR 0015](decisions/0015-supabase-postgres-storage.md)). |
