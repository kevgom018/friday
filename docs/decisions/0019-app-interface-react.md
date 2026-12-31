# 0019. The app's interface: React behind a transport

- **Status**: Accepted (Phase 3). The phone's app is in [ADR 0043](0043-web-app-for-the-iphone.md)
- **Date**: 2026-12-29
- **Requirements**: FR-4, FR-13, FR-21, FR-41, FR-61, NFR-17

## Context

[ADR 0011](0011-desktop-app-tauri-typescript.md) chose Tauri with TypeScript and left the
UI framework open. The app shows streaming chats, a board and a calendar, must work fully
by keyboard and with a screen reader, and should be easy for the owner, who is new to
TypeScript, to read and find help for. In Phase 10 an iPhone client should reuse it over a
WebSocket instead of a local socket.

## Decision

**React 19 with TypeScript**, built by Vite, with few libraries:

- **React Aria Components** for behavior (focus, keyboard, screen readers) without a look of
  its own. The look is plain CSS with variables, in one file.
- **TanStack Query** for what's read from the daemon. Nothing polls: the daemon's events say
  what to load again.
- **The screens only know two interfaces** (`src/transport.ts`): `Transport` (request, chat,
  subscribe) and `Host` (the keychain, starting `fridayd`, opening links). Tauri implements
  both. Another client writes its own `Transport` and may have no `Host`; the screens then
  hide what needs one.
- **Types are generated from Rust** with `ts-rs` into `src/protocol.ts`, together with the
  list of capabilities. A test fails when the file is stale, and a capability the app
  doesn't offer fails its typecheck.
- **Live turns come from events only**, whichever client started them, so a turn from the
  CLI and one from the app take the same path.
- **The webview is trusted with little**: its permissions list only Friday's own commands and
  moving the window, its content policy allows no network, and text from a model can't load
  images or run HTML.

Packages are installed inside `apps/desktop`, never globally.

## Consequences

- A second toolchain (Node.js) to build the app. The daemon and the CLI don't need it, and
  `scripts/install.sh` leaves the app out when it's missing.
- `cargo build --workspace` on Linux now needs WebKitGTK's development files.
- A new message or capability is a compile error in the app until it's handled.

## Alternatives considered

- **Svelte or Solid**: less code and smaller, but fewer accessible components ready to use
  and less material for someone learning.
- **A styled component kit (MUI, shadcn/ui)**: faster to start, harder to give Friday a look
  of its own.
- **WebSocket from the start**: it would open a network listener before Phase 10 designs its
  authentication ([ADR 0014](0014-remote-access-over-private-network.md)).
