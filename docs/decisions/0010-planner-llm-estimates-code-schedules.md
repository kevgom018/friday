# 0010. Planner: the model estimates, code schedules

- **Status**: Accepted (Phase 5). [ADR 0031](0031-plans-are-proposals.md) changes who judges lead time: code does.
- **Date**: 2026-12-21
- **Requirements**: FR-14, FR-30, FR-31, FR-32, FR-33

## Context

The core feature: given goals, deadlines, the calendar and routines, propose a plan,
such as when to study for an exam over the next one to three weeks. Language models are
good at judging how hard something is and breaking it into steps, and bad at reliable
arithmetic over time slots: they double-book, ignore sleep, and miscount hours.

## Decision

Split the work:

- **The model** breaks goals into tasks, estimates effort, and judges how much lead
  time each deadline needs given how busy the coming weeks are (the adaptive 1/2/3+
  week horizon).
- **Deterministic code** computes free time from calendar busy time, routines and
  sleep, and places blocks into it, respecting priorities and deadlines.
- The result is a **proposal** on the work board. Nothing is written to a calendar until
  the user approves; conflicts are surfaced with options, never overwritten.
- Re-planning runs nightly and when something new arrives or a block is missed.

## Consequences

- Plans never double-book or schedule over sleep, and are testable.
- The model's judgment still drives what matters and how much time it needs.
- The scheduler is real code to write and maintain (constraints, preferences such as
  no studying after 22:00).

## Alternatives considered

- **Let the model write the schedule**: fast to build, unreliable in exactly the way
  that matters.
- **A pure constraint solver with no model**: can't estimate effort or read course
  material.
