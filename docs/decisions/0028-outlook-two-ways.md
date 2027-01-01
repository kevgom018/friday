# 0028. Outlook through a published link or Microsoft Graph

- **Status**: Accepted (Phase 4). The mail without Graph now comes through the Mac's Mail app ([ADR 0046](0046-mail-through-the-mac.md))
- **Date**: 2026-12-31
- **Requirements**: FR-23, FR-24, NFR-5, NFR-9

## Context

UPR's mail and calendar are in Microsoft 365. Microsoft Graph reads both, but the organization
decides who may use it. Under
[Microsoft's default policy](https://learn.microsoft.com/en-us/entra/identity/enterprise-apps/manage-app-consent-policies)
users can't approve reading mail or calendars themselves, not even their basic details. Registering
a client also takes an
[Azure account with a subscription](https://learn.microsoft.com/en-us/entra/identity-platform/quickstart-register-app).
We don't know yet what UPR allows.

Outlook on the web can also
[publish a calendar](https://support.microsoft.com/en-us/office/introduction-to-publishing-internet-calendars-a25e68d6-695a-41c6-a701-103d44ba151d)
as a link to a file (ICS) that anyone with the link can read.

## Decision

- **One account, `outlook`, with two ways to connect it**, in both clients. The link is offered
  first, since it needs nobody's approval if the university lets people publish.
- **The link is a secret.** It's kept in the keychain, sent to the server like any other sign-in, and
  never logged or repeated in a message. Only links to Outlook's own sites are accepted, and
  redirects have to stay in them.
- **Repeating events are worked out by us** when reading the file, with the `rrule` crate, since the
  file only has the rule. Time zones come from the file's own descriptions: Outlook uses the names
  Windows gives them. What isn't understood makes the import partial, so nothing is taken for removed.
- **Microsoft Graph** asks for `Calendars.Read` and `Mail.Read` only, with a client the user registers.
  It has no secret, as Microsoft asks of programs on a computer. The user's main calendar is read.
- **The mail, without Graph**: on a Mac, from Apple's Mail app, as an account of its own
  ([ADR 0046](0046-mail-through-the-mac.md)). Elsewhere, the user forwards it to Gmail, which Friday already reads, if
  the university allows that. UPR doesn't.

## Consequences

- Friday works with UPR's calendar even if its administrators never approve her.
- A published link has no list of who uses it. To take it back, unpublish the calendar.
- Someone who gets the link can read the calendar without Friday; that's how publishing works.
- The university can also turn off publishing and forwarding. Then nothing of Outlook is available.
- Changing from one way to the other gives the events other ids: the old copies, with their notes,
  are marked as removed.
- An event in both Google's and Outlook's calendars appears twice.

## Alternatives considered

- **Only Graph**: it would probably leave Friday without UPR's calendar.
- **Only the link**: no mail, if UPR does approve her.
- **Someone else's approved client**, such as a mail program's: it would be pretending to be that program.
- **The user's password, or reading Outlook's pages**: against ADR 0005, and it breaks with every change.
- **Two accounts**, one for each way: they'd be the same events twice.
