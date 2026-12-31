# 0038. Friday deletes the events she made, and Google's questions go to the user

- **Status**: Accepted (between Phases 5 and 10). Not tried on a real account yet
- **Date**: 2026-12-31
- **Requirements**: FR-10, FR-14, FR-32, NFR-4, NFR-17
- **Changes**: [ADR 0033](0033-the-plan-in-google-calendar.md), which said that Friday never deletes events

## Context

A block that went out of the plan left an event called "Not planned any more: …". The user wants it gone: the
calendar is Friday's. Google's calendar server has two addresses:

- `/mcp/v1self` is for programs that can't show Google's questions. It has nothing that deletes.
- `/mcp/v1` has `delete_event`, and answers some calls with a question for a person
  ([Google's guide](https://developers.google.com/workspace/guides/mcp-elicitation)). The program shows it, and
  makes the same call again with the answer.

Google decides on each call whether to ask. For a deletion it can do three things: delete, ask, or refuse because
programs like Friday may not do it. Which of them happens for an event without guests in the user's own calendar
isn't documented, so Friday handles all three.

## Decision

**Only deletions go to `/mcp/v1`.** Everything else stays on the address without questions.

**Marked first, then deleted.** The event gets its "Not planned any more" title as before, so whatever goes wrong
afterwards, the calendar never shows something as planned that isn't. What's still there is a **leftover**.

**Only what Friday made.** She deletes an event if all of this is true:

- She got its id from Google when she made it. If that answer was lost, the event has to be the only one that names
  the block, and to have been created after she tried. One that she only found by its note may be the user's copy.
- Its block was taken out of the plan.
- Right before deleting, Google says that it still has that id, the note of that block and the marked title, and
  that nobody was invited to it and it doesn't repeat. Otherwise the user made it their own, and it stays.

Events that Friday knew of before this change count as hers.

**Google's question goes to the user as it is**: the product, the tool, Google's text, its title and its options, in
the app and in the CLI. Friday keeps what Google needs back in memory and gives clients an id for the question. An
answer has to name that id and one of the options that Google offered. There's no default, no "always" of
Friday's own, and no tool of the model's anywhere near. The CLI only takes an answer from a terminal.

**She doesn't insist.** The first question shows that Google asks, so the other deletions of that round wait without
asking. The user goes through them one after another when they like. Closing a question leaves it for later. After
"Don't allow", or when Google refuses, Friday doesn't try again by herself, and the event can still be cleaned up from
Settings or with `friday plan calendar clean-up`.

**Taking it back works.** If a block returns to the plan, its event is made again.

## Consequences

- If Google doesn't ask, leftovers disappear without the user noticing.
- A leftover that Friday only found by its note, after the copy was turned off and on again, stays until the user
  deletes it. Its title says what it is.
- The audit log has each deletion, "Don't allow" and refusal, with the time of the block and without its title.
- Google keeps deleted events in the calendar's bin for about 30 days.
- Phase 10 can show the same questions on the phone: they're ordinary messages. Until then, nothing happens while the
  user is away from the Mac, and the marked events wait.

## Alternatives considered

- **Everything through `/mcp/v1`**: then writing the plan could also wait for a person, and Friday would hold a way to
  delete where she doesn't need it.
- **Saving Google's question** to show it later: it holds the event's title, it expires, and asking again costs one call.
- **Asking the user before every deletion ourselves**: Google already does that when it matters, and what's deleted is
  a copy of what the user took out of the plan.
- **An "always allow"**: Google doesn't offer it for deletions, and Friday wouldn't add one of her own.
