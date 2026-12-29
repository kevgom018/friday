# 0011. Desktop app in Tauri with TypeScript

- **Status**: Accepted (implemented in Phase 3)
- **Date**: 2026-12-22
- **Requirements**: FR-4, FR-13, FR-21, FR-41, FR-43

## Context

The owner wants a GUI to see chats with Friday and decide what she keeps working on:
chat history, a work board, approvals, settings, and later a menu-bar presence. It must
run on macOS and Linux (Windows later) and stay light.

## Decision

Build it with **Tauri 2**: a Rust backend that speaks the daemon protocol, and a web UI
written in **TypeScript**, rendered by the system webview. The same app provides the
menu-bar / tray icon (Phase 7). The UI framework is chosen at the start of Phase 3.

## Consequences

- A small native binary (no bundled browser), sharing Rust types with the daemon.
- Rich UI components for chat transcripts and boards are readily available on the web.
- The owner learns TypeScript alongside Rust.
- Webview differences between macOS (WebKit) and Linux (WebKitGTK) need testing.

## Alternatives considered

- **All-Rust UI (egui, Slint)**: one language, but plainer and slower to build rich
  chat and board views.
- **Electron**: familiar, but ships a browser, which is heavy for an always-running app.
- **Native per platform (SwiftUI, GTK)**: two or three codebases.
