# 0042. A paired device signs in with a cookie, and the daemon decides what it may do

- **Status**: Accepted (Phase 10)
- **Date**: 2026-12-31
- **Requirements**: FR-61, NFR-6, NFR-14, NFR-17

## Context

[ADR 0014](0014-remote-access-over-private-network.md) decided on a listener on this computer that Tailscale publishes to
the user's own devices. Every program on the computer can reach that listener too, and so can any page open in its
browser. So being able to connect must prove nothing. A phone can also be lost, and the person who finds it can send
any message, not only those that its screens offer.

## Decision

**The listener is on `127.0.0.1`, and off until the user turns it on.** It needs the address that the phone uses, and answers
only requests for exactly that address (`Host`), from pages of that address (`Origin`). It refuses what comes through
Tailscale Funnel, which is the open internet.

**A device is paired with a code that the user types on it.** The computer shows eight letters, once, for 10 minutes. The code
works for one device, and the fifth wrong one ends it. The device gets 32 random bytes in return, and Friday keeps
only their SHA-256: they're random, so nothing slower is needed. Only one code waits at a time.

**The token is a cookie**: `__Host-friday`, `Secure`, `HttpOnly`, `SameSite=Strict`. The browser sends it by itself when the
WebSocket opens, no script can read it, and it's never in an address or a log. A browser keeps it for 400 days at most, so
it's sent again each time that the app opens.

**What a device may do is one list in `friday-core/src/permissions.rs`** that names every message and every event, with no "all
the others". A new one doesn't compile until someone decides. Refused: keys and settings, connecting and disconnecting
accounts, choosing calendars, the plan's copy in Google, backups and restoring, and everything about devices. It may read
settings, the state of its accounts and the audit log, refresh an account, and delete a conversation.

**Friday signs what a device does with the name that the user gave it.** Whatever the device says about its `source` is ignored.
The audit log keeps who asked and who approved. A device can't be called `cli`, `app`, `voice` or `friday`.

**Taking away access is immediate.** The token is deleted and the device's connections close. What it had already asked for
goes on, as with any client that leaves, and can be stopped on the computer. A device that isn't used for 90 days
in a row has to be paired again.

**One WebSocket carries everything**, in numbered lanes. Each lane is what a connection to the Unix socket is, so `Connection`
answers both and there's one protocol.

**A message has a key of its own**, so that one that's sent again after a lost connection isn't answered twice.

**Restoring a backup turns remote access off**, and a backup has no devices in it: a phone that was taken off the list must
not come back with an old copy.

## Consequences

- Whoever has the unlocked phone can read chats and approve actions until its access is taken away.
- A program that runs as the user can read the database, and the keychain if macOS lets it. The listener doesn't protect from
  that, and it doesn't make it worse.
- Another name for the computer in Tailscale means another address, so devices have to be paired again.
- Restarting the daemon forgets a pairing code that nobody used, and the keys of messages.
- While `fridayd` is off, another program on the computer can take its port and be given the cookie. Tailscale doesn't check who
  answers there. The way out is to revoke the device.
- The last use is written at most once an hour, to spare the disk.

## Alternatives considered

- **The token in the address** (`wss://…?token=`): ends up in histories and logs.
- **The token in the first message, or as a WebSocket subprotocol**: works, but a script has to keep it, so a bug in the page
  could leak it.
- **Tailscale's identity headers**: Tailscale adds them, but any program on this computer can too, because it
  reaches the port directly.
- **Trusting everything on the tailnet**: a tailnet can have more in it than the phone.
- **Pairing by opening a link**: on an iPhone the installed app and Safari don't share cookies, so the link would pair the
  wrong one, and it would have a secret in an address.
- **Hiding on the phone what it may not do**: the daemon still has to refuse it.
