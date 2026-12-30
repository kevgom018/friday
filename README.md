# Friday

A personal AI assistant that runs on your own computers. Friday keeps your goals, tasks
and schedule, and turns them into concrete next steps: what is due, what to do today,
how to prepare for an exam. Email, calendars and Moodle, a planner and voice are on the way.

The original Python "Blue Drop" organizer is archived at the `blue-drop-archive` tag.

**Status**: Phases 0–3 are done: a background daemon, and a CLI and a desktop app that can
both do everything: chat with tools on Gemini (default), Claude, Ollama or vLLM, saved
conversations, a work board, a schedule, approvals and an audit log. Next: calendars, email
and Moodle. See [docs/plan.md](docs/plan.md).

## Quick start

macOS or Linux, with Rust 1.94.1 or later (<https://rustup.rs>) and Node.js 22 or later for
the app (<https://nodejs.org>). Linux also needs [a few packages](docs/operations.md#install).

```sh
scripts/install.sh            # build and install everything, run fridayd at login
friday auth set gemini        # a free key from https://aistudio.google.com/apikey
open -a Friday                # the app, or from the applications menu on Linux
friday                        # or chat in the terminal
```

```sh
friday history                # saved conversations
friday chat --resume          # continue the last one
friday --help
```

On the Gemini free tier, Google may use what you send to improve its products. To use
Claude or a local model instead, see [docs/configuration.md](docs/configuration.md).

## Documentation

| | |
| --- | --- |
| [docs/README.md](docs/README.md) | Index, conventions, glossary |
| [docs/features.md](docs/features.md) | What Friday does today and what's planned |
| [docs/requirements.md](docs/requirements.md) | Functional and non-functional requirements |
| [docs/architecture.md](docs/architecture.md) | How it's built |
| [docs/configuration.md](docs/configuration.md) · [docs/operations.md](docs/operations.md) | Setting up and running it |
| [docs/development.md](docs/development.md) | Working on it |
| [docs/decisions/](docs/decisions/README.md) | Why it's built this way |

## Development

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
cd apps/desktop && npm run check
```

Contributors and AI agents: read [AGENTS.md](AGENTS.md) first.
