# 0014. Remote access: one always-on daemon, reached over a private network

- **Status**: Accepted (Phase 10). How devices are paired and what they may do is in [ADR 0042](0042-paired-devices.md)
- **Date**: 2026-12-29
- **Requirements**: FR-60, FR-61, NFR-6, NFR-14

## Context

The owner wants to use Friday from an iPhone, with the same chats, work board and
memory as on the computer. The daemon (`fridayd`) holds the agent, the tools, the keys
and the database, and today only accepts clients on the same machine through a Unix
socket ([ADR 0002](0002-daemon-and-thin-clients.md)).

iOS does not let an app run a background service like `fridayd`, so the iPhone can only
be a client. Something has to run the agent and stay reachable. For now that is the
owner's Mac; later it may be another machine ([ADR 0015](0015-supabase-postgres-storage.md)
makes the move painless).

## Decision

- **One brain.** `fridayd` stays the only process that runs the agent, calls the model
  and holds keys. Every device, the iPhone included, is a thin client of it.
- **A network listener, off by default.** When enabled in `friday.toml`, the daemon also
  accepts clients over WebSocket on `127.0.0.1`. Messages are the same JSON types as on
  the Unix socket ([ipc-protocol.md](../ipc-protocol.md)), so every client shares one
  protocol.
- **Private network only.** The listener is published to the owner's devices with
  **Tailscale** (`tailscale serve`), which gives an HTTPS address that only the
  owner's tailnet can reach, with encryption handled by Tailscale. Nothing is exposed
  to the public internet; no router port is opened.
- **Per-device credentials.** Each device is paired once (`friday devices add <name>`),
  receiving a random token that the daemon stores only as a hash. Tokens can be listed
  and revoked. Each turn records which device started it (`source`), so the audit log
  shows where a request came from.
- **Approvals work remotely.** Confirmation requests go to every subscribed client
  (Phase 3), so a side effect requested from the phone can be approved on the phone.

## Consequences

- One memory everywhere, with no sync logic: there is only one daemon and one database.
- The Mac must stay awake and online for the phone to reach Friday. A laptop sleeps
  with the lid closed unless it is on power with an external display; the Energy
  settings must keep it awake when on power.
- A new attack surface: anyone holding a device token, on the tailnet, can use Friday.
  Tokens are revocable and hashed, the listener binds to localhost only, and Tailscale
  limits who can reach it at all.
- Depends on Tailscale (free for personal use). It can be replaced by any private
  network or tunnel that forwards to the localhost listener, without code changes.
- The iPhone client choice is left to Phase 10: an installable web app served by the
  daemon (no App Store or Apple developer account; iOS supports web push for
  installed web apps) or a native Tauri 2 iOS app reusing the desktop UI (needs the
  paid Apple Developer Program, or the app expires every 7 days).

## Alternatives considered

- **Open a port on the router**: exposes the daemon to the whole internet; one bug in
  authentication becomes a breach.
- **A public tunnel (Cloudflare Tunnel, ngrok)**: reachable from anywhere without a VPN
  app, but the endpoint is public, so it needs a full login layer in front. A fallback
  if Tailscale doesn't work out.
- **The phone talks straight to a cloud database**: it would see data but could not
  think or use tools; the agent, keys and tools would have to be rebuilt in the cloud.
- **Run the agent in serverless functions (for example Supabase Edge Functions)**: a
  rewrite of the core in TypeScript, and long tool-using turns fit badly in short-lived
  functions.
- **Sync the SQLite file between devices (iCloud Drive, Dropbox)**: file sync and a
  live SQLite database in WAL mode corrupt each other, and two writers conflict.
