# 0023. A conversation with private content in it stays private

- **Status**: Accepted (Phase 4); changed by [ADR 0049](0049-a-local-model-without-internet.md): a model on this computer may stand in
- **Date**: 2026-12-30
- **Requirements**: FR-10, FR-24, FR-25, FR-27, NFR-4

## Context

Once an email or a grade is in a conversation, the model can put it anywhere: in a search, in a
page's address, in what it sends to another integration. An email can also ask for exactly
that. Asking the model not to isn't a guarantee.

The owner uses Gemini's free tier for everything for now
([ADR 0004](0004-gemini-free-tier-default.md)), and may later want private content to stay on a
model at home.

## Decision

- Each tool says **whose private content** its answer holds. Services such as email, calendars
  and Moodle, and every integration, count. The user's own words and public pages don't.
- A conversation remembers those sources **for good**, even when the model's context restarts:
  an answer may repeat what the restart took out.
- In such a conversation, every web search asks first and shows the exact words. An
  integration's tool asks when there is content in it from anyone else, even if it's trusted.
- `private_provider` in `friday.toml` optionally names the model provider for these
  conversations. Friday switches as soon as a tool brings private content in, before any model
  sees it, and titles follow the same rule. If that provider fails, the turn fails; it never
  falls back to the usual one. (Since ADR 0049, a model on this computer can stand in for it
  while it can't be reached, if the user turned that on.)

## Consequences

- A hostile email can't make Friday send anything out by itself: every way out asks.
- Asking about private things and the web in one conversation means more questions. A new
  conversation starts clean.
- Without `private_provider`, private content goes to the default provider.
- All integrations count as private, even one about the weather, because Friday can't tell.

## Alternatives considered

- **Looking for private content in each search**: a reworded or encoded grade passes any filter.
- **No web in private conversations at all**: safer, but "is this email a known scam?" is a fair
  question.
- **Forgetting after a while**: the content is still in what the model reads.
