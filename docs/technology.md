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
| `url` | 2 | Web addresses | The standard parser, so what is checked is what is opened. |
| `ipnet` | 2 | Ranges of IP addresses | Says which addresses are inside a network ([ADR 0022](decisions/0022-web-access-built-in.md)). |
| `dom_smoothie` | 0.20 | Finding the text of a web page | Mozilla's Readability in Rust: leaves out menus and ads, and gives Markdown. |
| `rmcp` | 3.17 (`client`, `server`, `transport-child-process`) | Talking to integrations (MCP servers), and being one for the user's accounts | The official Rust SDK of the Model Context Protocol ([ADR 0009](decisions/0009-integrations-as-mcp-servers.md)). Speaks the current version and the one before. |
| `rusqlite` | 0.44 (`bundled`, `backup`, `serialize`) | The database | Thin, synchronous SQLite bindings; `bundled` compiles SQLite into the binary, so there's no system dependency or version skew ([ADR 0008](decisions/0008-sqlite-local-storage.md)). |
| `age` | 0.13 | Encrypting backups with a passphrase | A small, reviewed format with its own command-line tool, so a backup opens without Friday ([ADR 0041](decisions/0041-encrypted-backups.md)). |
| `axum` | 0.8 (`http1`, `json`, `tokio`, `ws`) | The listener for paired devices | From the Tokio project; does HTTP and WebSocket on what's already here. |
| `getrandom` | 0.4 | Tokens and pairing codes | Random bytes from the operating system. |
| `sha2`, `subtle` | 0.11, 2 | Keeping tokens as hashes; comparing without telling how much was right | The usual crates for it ([ADR 0042](decisions/0042-paired-devices.md)). |
| `web-push-native`, `p256`, `base64` | 0.6 (without defaults), 0.14, 0.23 | Encrypting notifications for a phone, and signing them | The standard's encryption in little code, with the RustCrypto crates already used; its own signing would bring a second JSON web token library ([ADR 0044](decisions/0044-notifications.md)). |
| `qrcode` | 0.15 | The address as something a phone's camera reads | Small, and draws nothing by itself. |
| `tokio-tungstenite` (tests) | 0.29 | Being a device in tests | What `axum` uses. |
| `tar` | 0.4 | Putting a backup's files in one | The format everybody can open. |
| `tokio-postgres`, `tokio-postgres-rustls`, `postgres-protocol` | 0.7, 0.14, 0.6 | Sending the cloud copy; the role's password as a SCRAM verifier | The usual Postgres client for Tokio, without an ORM: Friday only calls a few functions ([ADR 0047](decisions/0047-an-encrypted-copy-in-supabase.md)). |
| `rustls` | 0.23 (`aws_lc_rs`) | Checking Supabase's certificate against its own authority | What `reqwest` uses already. |
| `chacha20poly1305`, `hkdf`, `hmac` | 0.11, 0.13, 0.13 | Encrypting the records of the cloud copy, and naming them | XChaCha20-Poly1305 from RustCrypto, reviewed and widely used. Its nonce is long enough to be random. |
| `rcgen`, `tokio-rustls` (tests) | 0.14, 0.26 | A certificate for the Postgres of the tests | |
| `keyring` | 3.6 | OS keychain (macOS Keychain, Linux Secret Service, Windows Credential Manager) | One API for all three platforms ([ADR 0005](decisions/0005-secrets-in-os-keychain.md)). On Linux it needs `libdbus-1-dev` to build. |
| `security-framework` (macOS) | 3 | Telling "the user said no" from other keychain errors | `keyring` uses it already, and hands on its errors. |
| `directories` | 5 | Per-OS config, data and runtime folders | Follows each platform's conventions (XDG on Linux). |
| `clap` | 4 (derive) | Command-line parsing for both binaries | |
| `chrono` | 0.4 | Dates, times and time zones | |
| `md-5` | 0.11 | Checking that Moodle's sign-in link belongs to this sign-in | It's how Moodle signs it; used for nothing else. |
| `rrule` | 0.14 | The dates of repeating events in a published calendar | Knows all of the standard's rules, and stops at those that never end ([ADR 0028](decisions/0028-outlook-two-ways.md)). |
| `chrono-tz` (tests) | 0.10 | Planning in other time zones, on days when the clocks change | Friday herself uses the computer's zone. |
| `proptest` (tests) | 1 | Random schedules for the scheduler | Checks what must hold for every plan (nothing overlaps, no minute goes missing), and shrinks a failure to a small example. |
| `oauth2` | 5.1 | Signing in to Google and Microsoft | The usual crate for it: PKCE, `state` and token requests done right. Uses the `reqwest` we have. |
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
| **Tavily** | Web search | `https://api.tavily.com`; 1,000 basic searches a month free, without a card. It sees what is searched for ([ADR 0020](decisions/0020-separate-search-service.md)). |
| **Moodle web services** | Courses, assignments, grades | The mobile app's service on `https://online.upr.edu`; read-only functions ([ADR 0025](decisions/0025-moodle-sign-in.md)). |
| **Google's MCP servers** for Calendar and Gmail | Events and mail | Read-only permissions to read, through the user's own client; free up to 5,000 requests a day ([ADR 0026](decisions/0026-google-sign-in.md), [0039](decisions/0039-reading-google-calendar-over-mcp.md), [0040](decisions/0040-reading-gmail-over-mcp.md)). Don't enroll the project in Google's Scaled Tier: it's billed. |
| **Microsoft Graph**, or a calendar published by Outlook | Events and mail, or only events | Read-only permissions, through the user's own client; the link needs none ([ADR 0028](decisions/0028-outlook-two-ways.md)). |
| **Apple's Mail app** (macOS) | Mail that Friday can't reach herself | Asked with `osascript`, which is part of macOS, and only to read ([ADR 0046](decisions/0046-mail-through-the-mac.md)). Exchange accounts depend on Apple moving Mail to Microsoft Graph before April 1, 2027. |
| **Supabase** | Hosted PostgreSQL for the cloud copy | The Free plan, through the session pooler. It has only encrypted records ([ADR 0047](decisions/0047-an-encrypted-copy-in-supabase.md)). |
| **Docker** with the official `postgres:17` image | The tests of the cloud copy | Only for developing. Without it those tests end at once, except in CI on Linux. |
| launchd / systemd | Runs `fridayd` at login | `packaging/`, installed by `scripts/install.sh`. |
| `codesign` (macOS) | Signs the installed programs | Part of macOS. Approvals in the keychain then outlive an update ([ADR 0045](decisions/0045-signed-programs-on-macos.md)). |

## Planned

| Phase | Technology | Purpose |
| --- | --- | --- |
| 6 | **whisper.cpp** (via `whisper-rs`), **Piper**, a local wake-word model (openWakeWord or similar, via ONNX Runtime), `cpal` for audio | Local voice ([ADR 0012](decisions/0012-local-speech.md)). |
| 7 | **sqlite-vec** | Long-term memory (vector search inside SQLite). |
| 9 | QUIC or gRPC | Daemons on several machines. |
| 10 | **Tailscale** | Private network that publishes the daemon's localhost listener to the owner's devices over HTTPS ([ADR 0014](decisions/0014-remote-access-over-private-network.md)). |
