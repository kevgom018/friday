# 0035. Milestones are goals, and study material is links that a search found

- **Status**: Accepted (Phase 5)
- **Date**: 2026-12-31
- **Requirements**: FR-35, FR-36, FR-27, NFR-4

## Context

A yearly goal needs steps in between, and a vague one ("be healthy") needs something concrete to begin with.
Before a quiz, the user wants to know what to read and what to practice with. For both, a model has good ideas,
and also makes up dates and addresses. And looking something up tells the search service what the user is
working on.

## Decision

**A milestone is a goal that belongs to another goal** (`parent_id`). It has its own date, status and tasks, and
everything that works for goals works for it, such as **Suggest tasks**. There's one level: a milestone has none of
its own. While its goal is paused, its tasks aren't planned. It's as private as its goal.

**Milestones are suggested, not saved.** The user picks which to keep, and only those become goals. The model says
what and about how many weeks each takes. The dates are worked out from that: spread up to the goal's date, or over
a year at most.

**Study material belongs to a task**: up to four pages for the theory and four for practice, each with a link and
what it's good for.

**The user sees the words before anything is searched.** Friday writes them, the user changes them or says no, and
the search service gets exactly those. The model never searches here by itself, also when the title it read asks
for it. The audit log has each search.

**Links can't be made up.** The model gets the results with numbers and answers with numbers. The address, the
title and everything else come from the search. No page is opened to choose.

**Neither happens without the user.** The nightly run ([ADR 0034](0034-planning-again.md)) does no searches and
suggests no milestones.

**It works without a model**, just less well: then the search is for the task's title, and the first pages are kept.

## Consequences

- Finding material takes two requests to the model and one or two searches.
- Friday hasn't read the pages. What she says about one comes from the search's excerpt.
- For an exam in the calendar, material is found for its tasks, after **Prepare for this**.
- "Gyms nearby" are found when the user searches for them. Friday doesn't know where the user lives, unless they
  write it in the search.

## Alternatives considered

- **Milestones as something of their own**, with a table and screens: more to build and learn, for the same fields.
- **Asking the model for links directly**: many would be wrong, and an address could carry private content out.
- **Searching at once when the task isn't private**: one click less, but most of these tasks come from Moodle.
