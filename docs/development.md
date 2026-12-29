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

CI runs `cargo fmt --all --check`, clippy with `-D warnings` and the tests on macOS and
Linux; all three must pass. Run them before every commit.

Run without installing:

```sh
cargo run -p fridayd                 # the daemon, in one terminal
cargo run -p friday-cli              # the CLI, in another
cargo run -p friday-cli -- --help
```

To keep a development instance away from your real data, set `FRIDAY_DATA_DIR` and
`FRIDAY_CONFIG` ([operations.md](operations.md#a-test-instance)). To exercise the agent
end to end without a real model, point a provider at a small fake OpenAI-compatible
server that returns canned `chat/completions` responses.

## Repository layout

```text
crates/
  friday-core/            the brain (library)
    src/agent.rs          agent loop, Session, TurnIo, system prompt
    src/config.rs         friday.toml
    src/ipc.rs            daemon protocol types
    src/llm/              Provider trait, message types, adapters
    src/store/            SQLite store; migrations/ holds the schema
    src/tools/            Tool trait, registry, built-in and work tools
  fridayd/                the daemon (binary)
  friday-cli/             the `friday` command (binary)
docs/                     this documentation
packaging/                launchd and systemd service templates
scripts/install.sh        build, install, (re)start
friday.example.toml       annotated config template (embedded by `friday config init`)
```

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
- **Tests**: next to the code (`#[cfg(test)] mod tests`). Store tests use
  `Store::open_in_memory()`; agent tests use the `ScriptedProvider` in `agent.rs`. A bug
  fix comes with a test that fails without it.
- **Dependencies**: add them to `[workspace.dependencies]` in the root `Cargo.toml` and
  reference them with `.workspace = true`. Record new ones in
  [technology.md](technology.md).
- **Platform code**: guard with `#[cfg(unix)]` / `#[cfg(not(unix))]`, and keep the
  non-Unix side compiling.
- **Docs**: update them in the same change ([README.md](README.md#keeping-the-docs-true)).
  Significant design choices get a decision record ([decisions/](decisions/README.md)).

## How to...

### Add a tool

1. Implement `Tool` (`crates/friday-core/src/tools/mod.rs`): `spec()` with a clear
   description and a JSON Schema, and `call()`. Put it in `tools/builtin.rs`, or a new
   module for a new area.
2. If it acts outside Friday's own records (sends, deletes, books, pays, writes
   elsewhere), return `true` from `needs_confirmation()`
   ([ADR 0006](decisions/0006-confirm-external-side-effects.md)).
3. Keep the schema simple so every provider accepts it: `type`, `properties`,
   `required`, `description`, `enum`, `items`. Avoid union types (`["string", "null"]`)
   and `oneOf`.
4. Register it in `ToolRegistry` (`with_builtins` or `with_work_tools`).
5. Test `call()` directly, including bad input. Add it to [features.md](features.md).

The registry is sorted by name so the tool list is identical on every request, which
keeps prompt caching effective.

### Add a provider

Most servers speak the OpenAI chat-completions API: add a `[providers.NAME]` entry with
`kind = "openai_compatible"`; no code needed. For a different API:

1. Add a variant to `ProviderConfig` (`config.rs`) and an adapter module under
   `llm/` implementing `Provider`.
2. Convert the neutral `Message` and `ToolSpec` types to the wire format and back.
   Keep provider-specific blocks the API needs back as `ContentBlock::Opaque`, and drop
   other providers' opaque blocks ([ADR 0003](decisions/0003-provider-abstraction.md)).
3. Map stop reasons to `StopReason`, especially tool use, max tokens and refusals.
4. Wire it into `build_provider` (`llm/mod.rs`); test the conversions without network.
5. Document it in [configuration.md](configuration.md) and `friday.example.toml`.

### Change the database schema

1. Add `crates/friday-core/src/store/migrations/NNNN_description.sql` and append it to
   `MIGRATIONS` in `store/mod.rs`. Never edit a shipped migration.
2. Update the store code and its tests; `migrations_apply_once` covers the mechanics.
3. Update [data-model.md](data-model.md), including its version table.

### Change the daemon protocol

1. Edit `crates/friday-core/src/ipc.rs`, then the server (`crates/fridayd`) and the CLI.
2. Prefer compatible changes (new optional fields, new messages). For incompatible ones,
   bump `PROTOCOL_VERSION`.
3. Update [ipc-protocol.md](ipc-protocol.md) and add a round-trip test for new shapes.

## Commits and branches

- Work on a branch; `main` stays green.
- Commit messages: a short imperative summary line, then what and why if it isn't
  obvious.
- Never commit secrets. `api_token.txt`, `/friday.toml` and sockets are in `.gitignore`.
