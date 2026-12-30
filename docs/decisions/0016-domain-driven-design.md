# 0016. Domain-Driven Design, in layers

- **Status**: Accepted (implemented in Phase 3)
- **Date**: 2026-12-29
- **Requirements**: NFR-9, NFR-10, NFR-16

## Context

Through Phase 2 one crate, `friday-core`, held everything: rules, SQL, HTTP, tools and the
socket's message types. The work-board rules lived partly in SQL and partly in the tools
the model calls. Phase 3 adds a second way to change the same records (the app's forms),
and later phases add more (Moodle imports, the planner). Each would have to repeat the
rules or reach into code meant for the model.

## Decision

Friday's code follows Domain-Driven Design, everywhere, permanently.

**Bounded contexts**, each with its own words (glossary in [../README.md](../README.md#glossary)):
conversations, work board, schedule, approvals, audit, settings, and the assistant (a turn).

**Layers**, each a crate, each depending only on those above it:

| Layer | Crate | Holds |
| --- | --- | --- |
| Domain | `friday-domain` | Aggregates (`Task`, `Conversation`), value objects (`DueDate`, `Priority`), domain events, repository traits. No SQL, HTTP, JSON messages or async runtime. |
| Application | `friday-application` | Use cases (`WorkService`, `TurnService`) and *ports*: traits for what they need (`Provider`, `Tool`, `EventPublisher`). |
| Infrastructure | `friday-infrastructure` | Adapters that implement the ports: SQLite, model APIs, keychain, `friday.toml`. |
| Presentation | `friday-protocol`, `friday-core`, `fridayd`, `friday-cli`, the app | The wire format, putting the parts together, and the user interfaces. |

Rules that follow:

- **A rule lives in the domain**, once. SQL constraints are a second line of defense.
- **Value objects are valid by construction**: `Priority::new(4)` fails, so no other code
  checks.
- **Aggregates change through their own methods.** Their state is readable, not writable.
- **Edits are transactions**: a repository's `update` loads, applies a change and saves in
  one, so two clients editing different fields can't undo each other.
- **Every client uses the same use cases**, and so does the model through its tools.
- **The wire format is separate from the model** and converted at the edge
  (`friday-core/src/convert.rs`), so either can change alone.

## Consequences

- Rules are tested without a database or a network, in milliseconds.
- [Phase 11](0015-supabase-postgres-storage.md) becomes a second set of repositories.
- The compiler enforces the direction: `friday-domain` can't import SQL, because its
  `Cargo.toml` doesn't have it.
- More crates, and types that look alike on both sides of a boundary. `convert.rs` is the
  price; its `match`es fail to compile when one side gains a variant the other lacks.

## Alternatives considered

- **Modules inside one crate**: less ceremony, but nothing stops an `use` in the wrong
  direction. Crate boundaries do.
- **Serializing domain types straight to the wire and the database**: less code, but a
  rename in the model would break clients or stored data.
- **Event sourcing**: the audit log and transcripts already give the history that matters.
