# Development

How to build, test and change Friday. Read [architecture.md](architecture.md) first for
the big picture.

## Build, test, lint

```sh
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

And for the app's interface, in `apps/desktop` (Node.js 22 or later):

```sh
npm install        # once, and after package.json changes; stays inside this folder
npm run check      # lint, typecheck and tests
npm run format     # fix formatting
```

The tests of the cloud copy start a Postgres in Docker, with the official `postgres:17` image, on a port of `127.0.0.1`. The container
is called `friday-test-postgres` and removes itself ten minutes after its last use. Without Docker these tests end at once and pass. To be
sure that they ran, set `FRIDAY_NEEDS_DOCKER=1`, as CI does on Linux.

CI runs all of these on macOS and Linux, and they must pass. Run them before every commit.
On Linux, building the workspace needs the packages listed in
[operations.md](operations.md#install).

Run without installing:

```sh
cargo run -p fridayd                 # the daemon, in one terminal
cargo run -p friday-cli              # the CLI, in another
cargo run -p friday-cli -- --help
cd apps/desktop && npm run app       # the app; the interface reloads as you edit it
```

To keep a development instance away from your real data, set `FRIDAY_DATA_DIR` and
`FRIDAY_CONFIG` ([operations.md](operations.md#a-test-instance)). To exercise the agent
end to end without a real model, use `friday-testkit`: it starts a scratch `fridayd` with a
fake OpenAI-compatible server that returns scripted replies.

## Repository layout

```text
crates/
  friday-domain/          the model and its rules
  friday-application/     use cases, the agent loop, ports
  friday-infrastructure/  SQLite (with migrations/), model APIs, keychain, friday.toml
  friday-protocol/        messages between fridayd and its clients
  friday-core/            puts Friday together, answers messages
  fridayd/                the daemon (binary)
  friday-cli/             the `friday` command (binary)
  friday-testkit/         scratch daemons and a fake model, for tests
apps/desktop/
  src/                    the app's interface: screens/, state/, ui/, styles.css
  src/protocol.ts         generated from friday-protocol; don't edit
  phone/                  the same interface for a paired phone
  src-tauri/              its Rust side
docs/                     this documentation
packaging/                launchd and systemd service templates
scripts/install.sh        build, install, (re)start; signing.sh signs on macOS
friday.example.toml       annotated config template (embedded by `friday config init`)
```

What goes where: [architecture.md](architecture.md#crates-and-layers).

## Conventions

- **Errors**: `anyhow::Result` everywhere, with `.context("what we were doing")` on
  fallible calls. Messages are lowercase, say what went wrong and, where possible, what
  to do ("no key is saved for `gemini`: run `friday auth set gemini`").
- **Errors for the model**: a tool returns `Err` for bad input; the agent turns it into
  an error result the model can read and fix. Make those messages instructive ("`soon`
  is not a due date; use YYYY-MM-DD").
- **Logging**: `tracing` macros. `info` for lifecycle events, `debug` for detail, `warn`
  for problems that don't stop the work. Never log keys or message content at `info`.
- **Comments**: explain *why*, not what. Each module starts with a `//!` summary.
- **Layers**: rules in `friday-domain`, use cases in `friday-application`, the outside
  world in `friday-infrastructure` ([ADR 0016](decisions/0016-domain-driven-design.md)).
- **Tests**: next to the code (`#[cfg(test)] mod tests`). Use cases are tested in memory
  (`friday-application/src/testing.rs`), SQL against `Database::open_in_memory()`, and the
  real programs in `fridayd/tests` and `friday-cli/tests`. A bug fix comes with a test
  that fails without it.
- **TypeScript**: names say what things are and comments say why, as in Rust. Screens use
  `useRead` and `useChange`, never Tauri directly, and show the daemon's error messages
  instead of checking rules themselves. Colors come from the variables in `styles.css`, and a
  color never carries meaning alone. Tests find things by the names a person would see or hear.
- **Dependencies**: add them to `[workspace.dependencies]` in the root `Cargo.toml` and
  reference them with `.workspace = true`. Record new ones in
  [technology.md](technology.md).
- **Platform code**: guard with `#[cfg(unix)]` / `#[cfg(not(unix))]`, and keep the
  non-Unix side compiling.
- **Docs**: update them in the same change ([README.md](README.md#keeping-the-docs-true)).
  Significant design choices get a decision record ([decisions/](decisions/README.md)).

## The app for phones

`apps/desktop/phone` has what's different from the desktop app: how it reaches Friday, pairing, and the page itself. The screens
are the ones in `src`. Build it before `fridayd`, which has it inside:

```sh
(cd apps/desktop && npm run build:phone) && cargo build -p fridayd
```

To see it on this computer, start [a test instance](operations.md#a-test-instance), then
`friday remote on --address http://localhost:7433` and `friday devices add test`, and open that address in a browser with a
narrow window. (Chrome and Firefox take its cookie without HTTPS on `localhost`; Safari doesn't.) `useIsNarrow` and
`useIsTouch` say which kind of screen it is. `public/sw.js` keeps the empty page for when the computer is off; to see a change,
the page always asks the computer first. The icons are pictures of `phone/icon.svg`.

Some things only happen in the installed app on iOS, such as the blur under the clock (`.top-edge` in `styles.css`). Apple's simulator
shows them if the page is added to the Home Screen there. Safari's tab, and a page that hasn't moved, look right either way.

## How to...

### Add a tool

1. Implement `Tool` (`friday-application/src/ports.rs`): `spec()` with a clear
   description and a JSON Schema, and `call()`. A tool over Friday's records goes in
   `friday-core/src/tools.rs` and calls a use case; one that reaches outside goes in
   `friday-infrastructure/src/tools/`.
2. If it acts outside Friday's own records (sends, deletes, books, pays, writes
   elsewhere), return `Permission::Ask` from `permission()`, with a reason the user will read
   ([ADR 0006](decisions/0006-confirm-external-side-effects.md),
   [ADR 0021](decisions/0021-permission-per-call.md)). If its answer can hold personal data,
   give `ToolOutput` a `summary`: the audit log keeps that instead of the answer.
3. Keep the schema simple so every provider accepts it: `type`, `properties`,
   `required`, `description`, `enum`, `items`. Avoid union types (`["string", "null"]`)
   and `oneOf`.
4. Register it (`register_record_tools` or `register_builtins`).
5. Test `call()` directly, including bad input. Add it to [features.md](features.md).

The registry is sorted by name so the tool list is identical on every request, which
keeps prompt caching effective.

### Add an integration

An MCP server needs no code: list it in `friday.toml`
([configuration.md](configuration.md#integrationsname)) and connect it. The client is
`friday-infrastructure/src/mcp/`; when they connect, refresh and fail is
`friday-application/src/integrations.rs`.

To test against one, `Scratch::integrate` lists `fake-mcp`
(`friday-testkit/src/bin/fake-mcp.rs`), a server that can crash, hang, talk nonsense or
answer too much.

### Read another account

`Account` in the domain lists them. A new one needs a `Reader` in
`friday-infrastructure/src/accounts/` (its tools and its `import`), a sign-in, and an arm in
`serve.rs`; the compiler points at the rest. Pass on no error text from the service, and allow
only functions that read.

One that signs in in the browser uses `accounts/oauth.rs`; one with mail, `Account::has_mail`, and
returns a `FoundMailItem` for `FIND_MAIL` and a `MailItem` for `READ_MAIL`.

`friday-testkit` has a fake Google at `/google` (`Script::google(path, answer)`,
`google_requests()`), used when `test_server` under `[google]` names it. That setting only accepts an
address on this computer. `Script::agenda()` is Google's calendar server, for reading and for the plan's copy. It
keeps the events (`meet` adds one to the user's own calendar), takes only the arguments that Google's public tool list
has, and can lose answers, refuse, ask, break, or hold events back. `Script::letters()` is Gmail's, as strict: it finds
conversations, two on a page and five emails of each, and counts what it holds back. `friday-cli/tests/google.rs` uses
all of it in one go; `FRIDAY_SHOW=1 cargo test -p friday-cli --test google -- --nocapture` shows what the CLI prints. The fake Microsoft at `/outlook` works the same way (`Script::outlook`,
`outlook_requests()`), and `Scratch::with_calendar_link` connects Outlook with a published calendar
instead. It also has a fake Moodle at `/moodle`: `Script::moodle(function, answer)` says what a
function answers, and `moodle_requests()` what was asked.

**The Mail app** has a stand-in too, `fake-mail`, which is run in the place of `osascript`. Every `Scratch` names it under `[mail]`, so that no
test can reach your own Mail, and `Scratch::with_mail_app(&json!({"open": true, "accounts": [...]}))` says what's in it. Change that file
during a test to have it closed, refusing or hanging; what it was asked is in the `.log` beside it. It doesn't run
`mail.applescript`: tests only compile that one, on a Mac, and check that it changes nothing. After you change the script, run
`fridayd check-mail` ([how](operations.md#connect-mail-on-this-mac)) on your own account, with its owner's permission.

### Test without internet

`Scratch::with_local_model` puts the usual model and the private one at the other end of a `Line` that a test can `cut`, and adds a third
on this computer that stands in. `Script::show` makes the pretend server Ollama, and says what it tells about its models.
`Supabase::cut` does the same to the line of the cloud copy. `fridayd/tests/offline.rs` cuts both.

### Test something that uses the web

`friday-testkit` answers searches at `POST /search` with what the `Script` was given, and never
goes to the internet. A page on this computer can't be opened, by design, so the page reader's
own tests replace the address check; see `friday-infrastructure/src/web/reader.rs`.

### Add a provider

Most servers speak the OpenAI chat-completions API: add a `[providers.NAME]` entry with
`kind = "openai_compatible"`; no code needed. For a different API:

1. Add a variant to `ProviderSettings` (`friday-domain/src/settings.rs`) and an adapter
   under `friday-infrastructure/src/llm/` implementing `Provider`.
2. Convert the neutral `Message` and `ToolSpec` types to the wire format and back.
   Keep provider-specific blocks the API needs back as `ContentBlock::Opaque`, and drop
   other providers' opaque blocks ([ADR 0003](decisions/0003-provider-abstraction.md)).
3. If the API can stream, implement `chat_streaming` too; if not, leave the default, which
   sends the whole reply.
4. Map stop reasons to `StopReason`, especially tool use, max tokens and refusals.
5. Wire it into `build_provider` (`llm/mod.rs`); test the conversions without network.
6. Document it in [configuration.md](configuration.md) and `friday.example.toml`.

### Change the database schema

1. Add `NNNN_description.sql` to `crates/friday-infrastructure/src/sqlite/migrations/` and
   append it to `MIGRATIONS` in `sqlite/mod.rs`. Never edit a shipped migration.
2. A new table goes in `COPIED` or `KEPT` in `sqlite/cloud.rs`: does the encrypted copy have it? A copied
   one needs three triggers, which a test spells out. Never `INSERT OR REPLACE` into one.
3. Update the repositories and their tests; `migrations_apply_once` covers the mechanics.
4. Update [data-model.md](data-model.md), including its version table.

### Change the daemon protocol

1. Edit `crates/friday-protocol`, then `crates/friday-core` (`requests.rs`, `convert.rs`)
   and the clients.
2. Prefer compatible changes (new optional fields, new messages). For incompatible ones,
   bump `PROTOCOL_VERSION`.
3. Update [ipc-protocol.md](ipc-protocol.md) and add a round-trip test for new shapes.
4. Write the generated files again: `FRIDAY_GENERATE=1 cargo test -p friday-protocol generated`.

### Add something the user can do

Every capability ships in both clients at once
([ADR 0017](decisions/0017-cli-and-app-parity.md)). The compiler and the tests lead the way:

1. Add it to `crates/friday-protocol/src/capabilities.rs`, with its messages, an example
   command and its place in the app. A new message doesn't compile without this.
2. Write the generated files again (above). That updates the table in
   [features.md](features.md), and the app stops passing its typecheck.
3. Add the command to `friday-cli` until `cargo test -p friday-cli --test parity` passes.
4. Add it to a screen, and to `WAYS` in `apps/desktop/src/parity.test.tsx`, which does it the
   way a user would. `npm run check` passes when it sends its messages.
5. Only if the screen needs something of this computer, such as the keychain, it needs a command of its own in
   `apps/desktop/src-tauri/src/commands.rs`. List it in `main.rs`, `build.rs` and `capabilities/main.json` there, or
   the window may not call it. `cargo test -p friday-desktop` says which one is missing.

## Commits and branches

- Work on a branch; `main` stays green.
- Commit messages: a short imperative summary line, then what and why if it isn't
  obvious.
- Never commit secrets. `api_token.txt`, `/friday.toml` and sockets are in `.gitignore`.
