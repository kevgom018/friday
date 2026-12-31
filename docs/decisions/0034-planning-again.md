# 0034. Friday plans again by herself, and only ever proposes

- **Status**: Accepted (Phase 5)
- **Date**: 2026-12-31
- **Requirements**: FR-31, FR-33, NFR-4, NFR-7, NFR-11

## Context

A plan goes out of date: a block is missed, a professor posts an assignment, an exam moves. Friday should notice
without being asked. But then nobody is there to answer a question, stop her, or see that something is wrong. And
what arrives was written by other people.

## Decision

**She only proposes.** What runs without the user can make, replace or take back a proposal, mark a block as
missed, and nothing else. It has no tools, searches nothing, and never writes to an account.

**When**: once a night, from 03:00; when something arrives from an account; when the plan or the settings change;
and one hour after a block ends without the user saying what became of it. Until then it counts as work done, and
after that as missed. They can still say that it was done. What the user adds on the board themselves waits for
the night, or for **Plan my work**, so that Friday doesn't comment on every edit.

**What needs no model comes first.** Missed blocks, new times and what no longer fits are arithmetic, so they work
offline and without a key.

**The model is asked little.** Only how to prepare for a new exam (an event within eight weeks with such a word in
its title, in English or Spanish), and how long a new assignment takes. Each is asked about once, whatever the
user answers. At most five requests go out from one night to the next, failures included. Nothing new means no
requests. `suggest = false` in `[planner]` turns this off. An exam or assignment from an account goes to the
provider for private content, if the user chose one.

**She doesn't nag.** What the user declined isn't proposed again until something about it is different: other work,
other minutes, another deadline, or a block that has to go. An open proposal stays as long as it's right. Once its
first block should have begun, it's worked out again three hours after it was made at the earliest. Times that the
user picked in it stay.

**A failure costs nothing else.** If the model can't be reached, the rest of the round is done already. She tries
again after half an hour, then an hour, and so on, and `friday status` and the app's status say so. If a night
passes while the computer sleeps, it's made up for once, after waking.

## Consequences

- The first time, Friday looks at everything that was imported already, five items a night.
- An exam with an unusual title isn't noticed. **Prepare for this** works for any event.
- Skipping a block brings a proposal with another time moments later, also when the deadline is still far away:
  work that has begun goes on.
- The audit log says which plans Friday proposed by herself (`by_herself`).
- Exams with the same title count as one per night, so a weekly quiz is prepared for one at a time.

## Alternatives considered

- **Changing the plan without asking** when it's only a small move: convenient, but then the calendar changes by
  itself, and FR-32 says no.
- **Letting the model decide what's new or urgent**: more flexible, but it costs a request each time, and what
  strangers write could then steer when Friday acts.
- **A job of the operating system** (launchd, cron): it would wake the computer, and be a second thing to install.
