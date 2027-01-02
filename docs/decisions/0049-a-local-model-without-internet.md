# 0049. A model on this computer answers while the usual one can't be reached

- **Status**: Accepted (Phase 11)
- **Date**: 2027-01-01
- **Requirements**: FR-50, FR-66, NFR-4, NFR-7, NFR-11
- **Changes**: [ADR 0023](0023-private-conversations.md), which never let private content go to another provider than the chosen one

## Context

Friday's data is on the computer, so without internet only the model is missing. [ADR 0036](0036-the-next-model-at-the-daily-limit.md) changes models only
within one provider, so that private content never goes to another company by itself. A model on the same computer isn't another company.

## Decision

**A setting names the provider that stands in** (`offline_provider`). It's off by default.

**It has to be on this computer.** Its address must be a loopback one (`localhost`, `127.…`, `::1`): a server elsewhere on the home network doesn't count. Two things could still
make a local address a door to somewhere else, and both are closed:

- Ollama offers models of its own cloud under the local address. Their names (`…:cloud`, `…-cloud`) are refused in the settings, and before each request
  Ollama is asked about the model (`/api/show`). If it names a remote host or a remote model, nothing is sent.
- Requests to a server on this computer use no proxy and follow no redirect.

Another program on this computer that passes on what it gets, such as a proxy of the user's own, can't be recognized.

**Private conversations may use it**, in place of `private_provider` too. That's the change to ADR 0023: what's private stays on the computer, where it already is.

**Only a failed connection counts**: no address found, nobody answers within 5 seconds, or a connection that breaks. A model that's busy, has reached its daily limit, doesn't accept the key
or refuses the request has answered, so what was decided for those cases stays. A model that's only slow isn't replaced either.

**Nothing is done or said twice.** The change happens at one step of a turn: the local model gets the same messages, with the results of the tools that already ran. If the user has seen
part of a reply when the connection breaks, the turn fails as before ([ADR 0030](0030-failed-turns-keep-their-progress.md)), and asking again carries on with the local model.

**The usual model comes back by itself.** After a failure it's left alone for a minute, so a turn with many steps doesn't wait for it each time. Then the next
request tries it first, also in the middle of a turn. Nothing is asked in the background.

**The user can see it**: in the chat before the local model answers, in `friday watch`, in `friday status` and in the app. Each turn is saved with the provider that answered last.

**If the local model can't answer, Friday says why**: its server isn't running, the model can't use tools, or it runs in the cloud.

**What Friday does by herself waits.** Suggestions for the plan keep waiting for the usual model. Nobody is waiting for them, and a local model would keep the computer busy.

**Tools that need the internet** give up after 5 seconds without a connection, and say that the connection may be down.

## Consequences

- A small local model answers worse than the usual one, and makes more mistakes with tools. What needs a yes still needs it.
- Without a connection, the first answer comes some seconds later. With Claude it can be about 15, since its SDK tries three times.
- Gemini refuses a tool call without its signature, and the local model's calls have none. In the current turn they get the placeholder that
  [Google documents for this](https://ai.google.dev/gemini-api/docs/thought-signatures).
- Ollama gives a model only 4,096 tokens of context on computers with little memory for it, and quietly leaves out what doesn't fit. Friday's instructions and tools alone need about as
  much. [operations.md](../operations.md#a-local-model-for-when-the-internet-is-down) says how to give it more; Friday can't do that through the API that she uses.
- It's the connection that decides, not the internet: if only Google is down, the local model answers too.

## Alternatives considered

- **Asking the operating system whether there's internet**: it knows about the network, not about the model's server, and hotel networks claim to work when they don't.
- **Any configured provider as the next one**: then private content could go to a company that the user didn't choose for it.
- **Changing over at any failure**: see ADR 0036. A wrong key would go unnoticed for weeks.
- **Saying the whole reply again with the local model**: the user would read two different answers to one question.
- **Going on until the end of the turn with the model that began it**: a turn that began offline would stay with the smaller model for no reason.
