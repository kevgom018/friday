# 0017. The CLI and the app can always do the same things

- **Status**: Accepted (implemented in Phase 3)
- **Date**: 2026-12-29
- **Requirements**: FR-40, FR-41, NFR-17

## Context

Friday gets a second full client, the desktop app. Two clients drift apart: a feature is
added to one, "for now", and the other never catches up. The owner wants to be able to use
either one for everything.

## Decision

**Everything one client can do, the other can do**, permanently. A capability ships in
both in the same change.

- The daemon's protocol is the common ground: both clients are thin and neither has
  features of its own.
- **The list of capabilities is code**: `crates/friday-protocol/src/capabilities.rs` says
  what each one is, which messages carry it, the CLI command and the place in the app.
- **Checked automatically** (from slices c and e of Phase 3): a protocol message without a
  capability doesn't compile, a CLI command without one fails a test, and so does an app
  screen that doesn't offer one. The table in [../features.md](../features.md) is
  generated from the list, and a stale table fails CI.
- **Exemptions are listed there too, with a reason.** They are for things that only make
  sense in one kind of client, such as `--socket` or window shortcuts, never for work not
  done yet.

## Consequences

- Each feature costs two user interfaces.
- Friday stays fully usable over SSH, in scripts and in the app.
- A later client (iPhone, Phase 10; voice, Phase 6) isn't bound by this rule, but starts
  from a protocol that already covers everything.

## Alternatives considered

- **A review checklist**: relies on people remembering. The owner asked for a check that
  can't be forgotten.
- **Generating both interfaces from one description**: neither would be good at what it's
  for.
