# 0020. Web search through a separate search service

- **Status**: Accepted (implemented in Phase 4)
- **Date**: 2026-12-30
- **Requirements**: FR-27, FR-50, NFR-4, NFR-5, NFR-11

## Context

Friday needs to search the web (FR-27). Some model providers sell search as part of their
API, so the model searches by itself. Search services (such as Brave Search and Tavily)
offer it on its own, with their own key. The owner can switch between Gemini, Claude,
Ollama and vLLM (FR-50), and a local model has no built-in search at all.

## Decision

Friday searches through a **separate search service with its own key**, whichever model is in
use. `web_search` is a Friday tool like any other, and the service sits behind an interface of
ours, so changing it doesn't touch the rest. Its key lives in the OS keychain.

Which service is chosen at the start of Phase 4, by comparing current prices, free
allowances, terms and what each keeps about searches.

## Consequences

- Search works the same with every model, local ones included, and is in the audit log.
- Friday sees each result's address, which the rules for `read_page` need: it opens
  addresses from search results without asking, and asks before others.
- One more account and key to set up. Without a key, Friday says how to add one and
  everything else keeps working.
- What Friday searches for goes to one more company, even with a local model. The search
  service joins the list of places data may go (NFR-4), and `web_search` must not be needed
  for anything else to work.
- The free allowance has to cover everyday use for NFR-11 to hold.

## Alternatives considered

- **The model provider's built-in search**: no extra key, but it works only with that
  provider, behaves differently in each, and hides from Friday what was searched and read.
- **Reading a search engine's result pages**: no key, but fragile and usually against the
  engine's terms.
- **Hosting a search engine ourselves** (such as SearXNG): private and free of keys, but one
  more server to run, and it depends on other engines tolerating it. It can be added later
  behind the same interface.
