# 0036. The next model takes over at the daily limit

- **Status**: Accepted
- **Date**: 2026-12-31
- **Requirements**: FR-50, NFR-7, NFR-11

## Context

Each free Gemini model has its own number of requests a day ([ADR 0004](0004-gemini-free-tier-default.md)). One
question takes several, one for each round of tools, so a busy day uses them up. Until now Friday then stopped
([ADR 0030](0030-failed-turns-keep-their-progress.md)) until the user chose another model, and later chose the
first one again.

## Decision

**A provider has a list of models that take over** (`fallback_models`), in the user's order. When the server says
that a model's requests for the day are used up, the same request goes to the next one. The first is used again
when its day starts.

**Only at the daily limit.** A model that's busy, or has had too many requests this minute, is asked again a few
times, as before. Google answers both with status 429, and even for a used-up day says to come back in some
seconds. The name of the allowance (`quotaId`) tells them apart.

**Only within one provider.** Private content never goes to another company because an allowance ran out
([ADR 0023](0023-private-conversations.md)). Without a connection, [ADR 0049](0049-a-local-model-without-internet.md) applies instead.

**The user can see it.** `friday status` and the app name the model that answers now, and which are used up until
when.

**Nothing is stored.** After a restart or a change of settings, the first model is asked again, and at worst refuses
once. When all are used up, the first is still asked, since the user may have got a larger allowance.

## Consequences

- A refusal comes before the first word of a reply, so nothing is said or done twice.
- Answers can differ in quality during a day, or between the steps of one turn.
- Google's day starts at midnight in California. Friday takes 08:00 UTC, so in summer she goes back an hour late.
- `reasoning_effort` goes to all models in the list, so it has to suit each of them.
- Other servers name their limits differently and aren't recognized; Friday stops there, as before.

## Alternatives considered

- **Another provider as the next one**: works when Google is down, too, but private content could go somewhere the
  user didn't choose for it, and Claude costs money.
- **Changing the model at any failure**: a busy model is usually back in seconds, and a mistake in the request fails
  with every model.
- **Counting requests to switch in time**: the limits differ by model and change, and other programs may use the
  same project.
