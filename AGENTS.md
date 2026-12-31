# Working on Friday (for AI agents and people)

Friday is a personal AI assistant in Rust: a daemon (`fridayd`) and clients that talk to
it (the `friday` CLI, and a desktop app in Tauri and TypeScript), on top of a layered core. Start with [docs/README.md](docs/README.md); the
architecture is in [docs/architecture.md](docs/architecture.md).

## Before you change anything

1. Read [docs/plan.md](docs/plan.md) to see which phase is current and what's in scope.
2. Check [docs/decisions/](docs/decisions/README.md) before changing a design choice.
   To change one, write a new decision record; don't quietly work around it.
3. Find the requirement IDs your change touches in
   [docs/requirements.md](docs/requirements.md).

## Commands

```sh
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings   # must be clean
cargo fmt --all                                         # CI checks formatting
cd apps/desktop && npm run check                        # the app: lint, types, tests
```

All of these must pass before a commit. Test a running instance without touching
the owner's data by setting `FRIDAY_DATA_DIR` and `FRIDAY_CONFIG` to a scratch folder
([docs/operations.md](docs/operations.md#a-test-instance)).

## Rules

- **Domain-Driven Design, everywhere** (NFR-16,
  [ADR 0016](docs/decisions/0016-domain-driven-design.md)). Rules live in
  `friday-domain`, use cases in `friday-application`, SQL and HTTP in
  `friday-infrastructure`. Clients and tools call use cases; they never repeat a rule.
  Use the words in the [glossary](docs/README.md#glossary).
- **The CLI and the app can always do the same things** (NFR-17,
  [ADR 0017](docs/decisions/0017-cli-and-app-parity.md)). A capability ships in both in
  the same change, or it's a listed exemption with a reason. Tests enforce it; follow
  [docs/development.md](docs/development.md#add-something-the-user-can-do).
- **Docs are part of the change.** Update the matching doc in the same commit; the table
  in [docs/README.md](docs/README.md#keeping-the-docs-true) says which. Keep
  [docs/features.md](docs/features.md) and the statuses in
  [docs/requirements.md](docs/requirements.md) true.
- **Never handle secrets in plain text.** Keys live in the OS keychain (`friday auth
  set`). Don't read, print or commit `api_token.txt` or any key; don't put keys in
  `friday.toml`, code, tests or logs.
- **Don't touch the owner's real data** (`~/Library/Application Support/friday/` on
  macOS) when testing; use `FRIDAY_DATA_DIR`.
- **Side effects need confirmation.** A tool that acts outside Friday's own records
  must return `Permission::Ask` from `permission()`
  ([ADR 0006](docs/decisions/0006-confirm-external-side-effects.md),
  [ADR 0021](docs/decisions/0021-permission-per-call.md)).
- **Schema changes are new migrations**, never edits to shipped ones
  ([docs/data-model.md](docs/data-model.md#migrations)).
- **Protocol changes** update [docs/ipc-protocol.md](docs/ipc-protocol.md); incompatible
  ones bump `PROTOCOL_VERSION`.
- **Commit only when asked**, on a branch, never with secrets.

## Code conventions

See [docs/development.md](docs/development.md#conventions): `anyhow` errors with context
and actionable messages, `tracing` for logs, tests beside the code, `//!` summaries on
modules, comments that explain why. The owner is learning Rust: explain Rust concepts
when they come up in explanations and reviews.
