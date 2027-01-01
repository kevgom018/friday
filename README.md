# Friday

A personal AI assistant that runs on your own computers. Friday keeps your goals, tasks
and schedule, and turns them into concrete next steps: what is due, what to do today,
how to prepare for an exam. She plans when to work on what around your calendar, and nothing
is planned until you approve it. She searches the web, and reads your Moodle, calendars and
email. Voice is on the way.

## Where it comes from

Friday began as Blue Drop, an organizer for busy college students. Its goals are still
Friday's goals:

| Blue Drop's goal | In Friday |
| --- | --- |
| Gather what's due from Moodle, Outlook, Gmail and their calendars into one to-do list | Here: Moodle, Google and Outlook fill the work board and the schedule. Email is read when you ask |
| Judge how hard and how long each task is, and plan its preparation, work and review before the deadline | Here: Friday estimates each task and proposes when to prepare, with time to spare before the deadline |
| A to-do list that develops itself over the coming day, week and month | Here: she plans again every night, when something arrives and when you miss a block, and you approve |
| Recommend what to consult, for theory and practice, before a quiz or test | Here: pages to understand it and to practice, with links |
| Yearly goals with milestones, and concrete steps toward abstract ones such as "be healthy" | Here: Friday suggests milestones and steps, and you choose which to keep |

Friday expands on that idea: from a student's organizer to a personal assistant you talk to,
by text and later by voice. She works with the model you choose, runs on your own computers,
asks before acting, and can be reached from your phone.

The code is new, in Rust. The original Python code is kept at the `blue-drop-archive` tag.

## Status

Phases 0–5, 10 and 11 are built: a background daemon, and a CLI and a desktop app that can both do
everything: chat with tools on Gemini (default), Claude, Ollama or vLLM, saved conversations, a
work board, a schedule, approvals and an audit log; web access; Moodle, Google, Outlook and, on a Mac, an account in
the Mail app, read-only; and the planner, which can copy the plan to a Google calendar of its own. That copy is
off by default. Your iPhone can use Friday too, over your own private network, and backups are made every night, encrypted,
and an encrypted copy in your own Supabase project is always up to date;
all three are off until you turn them on. Not tried for real yet: Google's servers for AI agents, deleting events there,
notifications on an iPhone, Supabase itself, and a real local model in place of the usual one. Another computer can take over from the copy, and
a model on your computer can answer while the internet is down. See [docs/plan.md](docs/plan.md).

## Quick start

macOS or Linux, with Rust 1.94.1 or later (<https://rustup.rs>) and Node.js 22 or later for
the app (<https://nodejs.org>). Linux also needs [a few packages](docs/operations.md#install).

```sh
scripts/install.sh            # build and install everything, run fridayd at login
friday auth set gemini        # a free key from https://aistudio.google.com/apikey
open -a Friday                # the app, or from the applications menu on Linux
friday                        # or chat in the terminal
```

Then, for each one you want ([how](docs/operations.md)):

```sh
friday auth set tavily                 # web search, with a free key from https://app.tavily.com
friday integrations connect moodle
friday integrations connect google     # or outlook; on a Mac, mail reads an account in the Mail app
```

Some other commands:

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
