# 0031. A plan is a proposal, and only the user can approve one

- **Status**: Accepted (Phase 5)
- **Date**: 2026-12-31
- **Requirements**: FR-14, FR-30, FR-31, FR-32, FR-33

## Context

[ADR 0010](0010-planner-llm-estimates-code-schedules.md) splits planning between the model, which
estimates, and code, which schedules. It leaves open what a plan is, what approving one means, and
what happens to it when things change. It also lets the model judge how early to start preparing.

## Decision

- **The plan is one aggregate**: the user's *blocks* (time set aside for a task) and the *proposal*
  that waits for their answer. There's at most one open proposal. A newer one replaces it.
- **A proposal is a list of changes**: blocks to add, move or take out. It changes nothing by itself.
  The user can move a block in it, or leave a change out, and then approves or declines the rest.
- **Approving names the version the user saw.** Each edit makes a new version. When an old one is
  approved, or a time in it isn't free any more, nothing happens: Friday makes a new version to look
  at. It's all or nothing.
- **The model can make a plan and see it. It has no tool that approves, edits or undoes one**, and
  only clients send those messages. So nothing that it reads can plan anything.
- **The scheduler is a pure function**: the same work, events, routines, preferences and time always
  give the same plan. Work with the earliest deadline is placed first. When not everything fits, less
  important work gives way. When everything does, it's spread over the days.
- **What doesn't fit is said**, in minutes per task, with ways out: more work in a day, or finishing
  closer to the deadline. Each was tried, and makes everything fit. The user picks; it counts for that
  plan only.
- **Code decides how early to start**, not the model (this changes ADR 0010): the shortest of one,
  two, up to eight weeks in which the work takes at most 70% of the free study time. It's arithmetic,
  and it has to be done again every night, without a model.
- **A new plan changes little.** Blocks stay where they are unless something is in their way, or
  something more important needs the time. Blocks that the user moved are only moved when an event or
  routine takes their time. Time they skipped isn't used again.
- **A taken time is an answer, not an error** (`conflict`): what's there, and the closest free times.
  The model gets the same when it wants to save an event on top of something.
- **Answered needs aren't news.** A proposal remembers what it answers ("this task needs 90 more
  minutes by Friday"). Friday doesn't bring up by herself what the user has seen and answered.
- **Undoing** takes back the last approved plan, except for blocks that have begun or that the user
  changed since.

## Consequences

- Proposed, approved, declined and undone plans are in the audit log, with times but without titles.
- Approving is one decision for a whole plan. For a single block there's editing.
- A plan can be approved late: anything that has begun by then makes it a new version.
- The user can always ask for the same plan again. Only Friday's own proposals hold back.

## Alternatives considered

- **Using the approvals of tool calls** ([ADR 0006](0006-confirm-external-side-effects.md)): those
  belong to a running turn and are lost at a restart. A plan may wait for days.
- **Saving proposed blocks as blocks with a status** makes moves hard to show and to take back.
- **Planning from scratch each time** is simpler, and makes a plan that jumps around every night.
