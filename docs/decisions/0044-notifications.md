# 0044. A notification says only that Friday needs the user

- **Status**: Accepted (Phase 10). Tried with a pretend push service, not yet with Apple's on an iPhone
- **Date**: 2026-12-31
- **Requirements**: FR-65, NFR-5, NFR-14, NFR-17

## Context

When Friday wants to do something outside her own records, the turn waits for a yes ([ADR 0006](0006-confirm-external-side-effects.md)).
If the user is out, nobody answers. A web app on the iPhone's Home Screen can get notifications through Apple's push service,
which carries them for every website. They appear on a locked screen, where others can read them.

## Decision

**It says "Friday needs you" and nothing else**: no title of a chat, no tool, no number. The function that writes it doesn't get
the approval, so it can't. Tapping it opens the approvals.

**It comes after 20 seconds**, because the user is often at the computer and answers there. Whether they saw it there can't be told
reliably, so Friday doesn't guess. `notify_after_seconds` changes it. Each approval is told once, and several that wait at the
same time are one notification. If all were answered or the turn stopped, there's none. What waits is only in memory, so after a
restart nothing waits and nothing is sent. Google's questions about old events ([ADR 0038](0038-friday-deletes-her-own-events.md))
never send one.

**WebKit's declarative form** ("Declarative Web Push", iOS 18.4 or later). iOS shows the notification and opens the address in it by itself. No
code of ours runs on the phone for it, and a service worker that fails can't lose one.

**Encrypted for the phone and signed by Friday**, as the standards say (RFC 8291 and 8292). Apple sees when one is sent, how long it
is and to which phone, but not the text or the address of this computer. The signing key is in the keychain and never changes: phones take
notifications from that key only. As a way to reach the sender, which the standard wants, Friday gives a made-up address
that says nothing about the user.

**Friday sends only to Apple's push service** (`*.push.apple.com`, HTTPS). The phone says where its notifications go, and without this
rule a stolen one could make Friday send requests to anything that this computer can reach.

**The first notification comes as soon as the user turns them on.** The address is saved only if the service took it. So a mistake shows
at once, and not the first time that it matters.

**A subscription belongs to its device.** Taking away the device's access deletes it, and so does the push service saying that
the phone doesn't take them any more. Backups don't have them. Nothing is sent while remote access is off.

**Turning them on and off isn't among the protocol's messages.** It's `/push`, next to `/pair`: it's about the phone that asks, and
only iOS can ask its owner. It's listed as an exemption for the phone ([ADR 0017](0017-cli-and-app-parity.md)). The CLI and the app
show which devices get notifications.

## Consequences

- An approval that was answered later stays on the lock screen until it's tapped or dismissed. The next one takes its place.
- If the computer has no network, Friday tries three times within a minute, while the approval still waits.
- If the key is lost from the keychain, notifications have to be turned on again on each phone. The phone's settings show
  them as off.
- After an update, macOS may ask again whether Friday may read the key, if she isn't signed
  ([ADR 0045](0045-signed-programs-on-macos.md)). She reads it when she starts, so that it asks
  while the user is there.
- An Android phone, or another browser, needs its push service added to the list, and a service worker that shows the
  notification.

## Alternatives considered

- **Saying what waits**: more useful, but it's on a locked screen, and may be about mail.
- **Not sending one while the app on the Mac is open**: it's nearly always open, also when nobody is there.
- **A push service of someone else's, or a chat bot**: another company that knows when Friday asks.
- **Sending from a service worker's own code**: needed before iOS 18.4, and iOS takes the permission away if it ever fails to
  show one.
