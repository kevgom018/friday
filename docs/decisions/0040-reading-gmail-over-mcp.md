# 0040. Gmail is read through Google's MCP server, and Friday says what's missing

- **Status**: Accepted (between Phases 5 and 10). Not tried on a real account yet
- **Date**: 2026-12-31
- **Requirements**: FR-24, NFR-4, NFR-5, NFR-9
- **Changes**: [ADR 0026](0026-google-sign-in.md), which read mail through Google's direct API.
  [ADR 0027](0027-mail-hides-sign-ins.md) stays as it is

## Context

The reason is the one in [ADR 0039](0039-reading-google-calendar-over-mcp.md): Google's terms want programs driven by an
AI agent to use its MCP servers. Gmail's differs from the direct API in three ways:

- **It finds conversations, not emails.** `search_threads` gives those where at least one email matches, with up to
  five emails of each. It doesn't say which five, or which of them match.
- **Dates are whole days**, in a time zone that Google doesn't name. The direct API took exact times.
- **It leaves emails out**: spam, confidential, encrypted or suspicious ones, and what a school's or company's rules
  hold back. `omittedContent` counts some of them. Google calls that a lower bound, and most aren't counted at all.

## Decision

**Reading goes to `gmailmcp.googleapis.com/mcp/v1self`**, with the same permission (`gmail.readonly`), client and
process as before. Friday's code calls `search_threads`, `get_thread` and `get_message`; no model sees them or Google's
other tools, some of which send and delete. The direct API's code is gone.

**Friday checks again what can be checked**: when each email was received, by the user's own days, whether it's unread,
and who sent it. She asks Google for a day more on each side. Words can't be checked, because a search only brings an
email's first ones, so a search for words can also bring other emails of the same conversation. The tool's description
tells the model.

**Long conversations are read whole** (`get_thread`) when Google showed only a part, so the newest email isn't missed.
Not for a search with words, unless nothing that was shown fits: there, the rest would only hide other answers.

**What's missing is said.** A search's answer has notes: how many emails Google says it held back and why, and whether
there was too much to look through. The model is told to pass them on, and that an email can be missing without a note.

## Consequences

- An email that Google leaves out without counting it can't be found or noticed. "I didn't find it" is never proof.
- A search takes one request for every 25 conversations, and one for each long one, out of 5,000 a day.
- Friday trusts that the conversation with the newest email comes first, which Google does and doesn't promise.
- Google turns emails that only have HTML into text, not Friday.

## Alternatives considered

- **Showing conversations instead of emails**: a new shape for every account, for something the user didn't ask for.
- **Dropping the emails whose first words don't have the words looked for**: it would lose real answers.
- **The address with questions (`/mcp/v1`)**: Google could ask in the middle of a chat, and the user can open that
  email in Gmail just as well.
- **Keeping the direct API for mail**: against Google's terms.
