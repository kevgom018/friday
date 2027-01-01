# 0043. The iPhone gets a web app, made from the desktop app's screens

- **Status**: Accepted (Phase 10). Tried in WebKit, the iPhone's browser engine. Pairing and chatting also work on a real iPhone
- **Date**: 2026-12-31
- **Requirements**: FR-60, NFR-14, NFR-17

## Context

[ADR 0014](0014-remote-access-over-private-network.md) left open whether the iPhone gets a web app or a native one. A native
one needs a paid developer account, or it stops working every seven days. The desktop app's screens only know
two interfaces, `Transport` and `Host` ([ADR 0019](0019-app-interface-react.md)), so they can run elsewhere.

## Decision

**A web app that the user puts on the Home Screen.** It's the same screens with another way to reach Friday: `phone/` in
`apps/desktop` has a `Transport` over the WebSocket of [ADR 0042](0042-paired-devices.md), a small `Phone` interface for what
only a paired device does for itself, and no `Host`. What needs a `Host` isn't shown.

**`fridayd` has the page inside itself.** `npm run build:phone` writes the files and `build.rs` includes them, so there's nothing
more to install and the page always belongs to that `fridayd`. Without Node.js, `fridayd` still builds and says what's
missing. The build stops if anything of Tauri gets into the page.

**Pairing happens in the app on the Home Screen**, by typing the code. On iOS that app and Safari don't share cookies, so
in Safari the page first explains how to put it on the Home Screen.

**The page may do very little.** Its content policy lets only this `fridayd`'s own files run and lets it talk only to this address. So
text from a model that got into the page couldn't run or send anything away.

**Nothing of the user's is kept on the phone**, apart from the cookie, which scripts can't read, and how the page looks.
Chats, mail and drafts are in memory, and gone when iOS closes the app.

**A lost connection is normal.** iOS stops the page whenever the phone is locked. The page checks that the connection is alive when
it comes back, connects again at once, and keeps the screen and what was being typed. If that doesn't work, it says that
the Mac can't be reached, and what to check.

**The page never sends anything again by itself.** A question that Friday had begun to answer isn't given back. One that may have
arrived or not goes back to the text box, and sending it again can't make two of it, because it has the same key.

**It opens without the Mac.** A small service worker (a script that the browser runs beside the page) keeps the page itself, which is
empty until it's connected. Otherwise iOS would show its own error page, which can't say what to check. It asks the Mac for the
page first, and uses the kept one only if there's no answer.

**A page from before an update says so.** Coming back from the background doesn't load the page again, so after each connection it
compares itself with the one that `fridayd` has now, and offers to reload. It doesn't do it by itself, because something may be
half typed. If the two can't talk at all, there's nothing but the button.

**One thing at a time on a narrow screen**, with five screens in a bar at the bottom. The audit log is reached from Settings. The
schedule has three days instead of seven, forms come up from the bottom edge, and what a header has no room for is in a menu.

**A solid strip is pinned to the top** (added 2027-01-01). Since iOS 26, an app on the Home Screen has its top blurred wherever its page
goes under the clock, and opening the keyboard was enough to push Friday's there. iOS leaves the blur out if something solid is pinned
at the top, so `phone/index.html` has an empty strip there, and the app is pinned below it so that it can't be pushed. This is only
styles: iOS reads its own tags for the status bar when the icon is added, so changing those would mean pairing again.

## Consequences

- Dragging on the schedule and the board may not work on an iPhone. The menus and the forms do the same.
- Every change to a screen has to work at both sizes. `phone.test.tsx` covers what's different on the phone.
- Entering the pairing code exists only on the phone. It's not a capability of Friday's but part of getting to her, so
  it's listed as an exemption ([ADR 0017](0017-cli-and-app-parity.md)).
- An iPad or another computer in the same private network can use the same page.
- Some changes that aren't chat messages, such as a new task, have no key. If the connection is lost while one is sent, the page
  says that it may have been done, and to look first.

- The strip takes 12 points from the top of every screen. The rules for the blur aren't documented: they were measured on iOS 27.3 in
  Apple's simulator, where 4 points or half the width aren't enough, and another iOS may change them.

## Alternatives considered

- **A native app with Tauri**: the same screens, but it needs the developer account, Xcode, and a way to install updates.
- **Serving the page from a website**: another place to trust with every tap, and it could change without the user knowing.
- **Files next to `fridayd`**: they could be from another version, or missing.
- **Keeping chats on the phone to read offline**: private things on a device that's easily lost.
