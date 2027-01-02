# Friday documentation

Friday is a personal AI assistant that runs on your own computers. It keeps your goals,
tasks and schedule, reads your email, calendars and Moodle, and turns
them into concrete next steps: what is due, what to do today, how to prepare for an exam.

These docs are written for two readers: people working on Friday, and AI coding agents
working on it with them. Each file covers one topic, starts with a summary, and links
to the code it describes, so either reader can jump in at any file.

## Map

| File | Read it to learn |
| --- | --- |
| [plan.md](plan.md) | The roadmap: phases, what's done, what's next. Temporary; see below. |
| [requirements.md](requirements.md) | What Friday must do (functional) and how well (non-functional), with IDs and status. |
| [features.md](features.md) | What exists today and what is planned, feature by feature, with how to use it. |
| [architecture.md](architecture.md) | The components, how a request flows through them, and the security model. |
| [data-model.md](data-model.md) | The SQLite schema, conventions for ids and time, and how migrations work. |
| [ipc-protocol.md](ipc-protocol.md) | The daemon's socket protocol, message by message. Reference for client authors. |
| [technology.md](technology.md) | The libraries and tools Friday uses, and why each was chosen. |
| [configuration.md](configuration.md) | `friday.toml`, environment variables, file locations and keychain entries. |
| [operations.md](operations.md) | Installing, updating, running as a service, logs and troubleshooting. |
| [development.md](development.md) | Building, testing, code conventions, and how to add a tool, provider or migration. |
| [decisions/](decisions/README.md) | Architecture decision records: the significant choices and their reasons. |

New here? Read [architecture.md](architecture.md), then [development.md](development.md).
Want to know whether something exists? Check [features.md](features.md).

## Status words

Used the same way in every file:

- **Implemented**: in the code, tested, usable today.
- **Partial**: some of it works; the entry says what's missing.
- **Planned**: agreed and scheduled for a phase in [plan.md](plan.md), not built yet.
- **Proposed**: an idea under consideration, not yet agreed.

## Keeping the docs true

The docs are part of the change, not a follow-up. A pull request that changes behavior
updates the matching doc in the same commit:

| If you change... | ...update |
| --- | --- |
| A user-visible feature | [features.md](features.md), and the status in [requirements.md](requirements.md) |
| The database schema | [data-model.md](data-model.md) (and add a migration) |
| A socket message | [ipc-protocol.md](ipc-protocol.md), and bump `PROTOCOL_VERSION` if incompatible |
| A config option or env var | [configuration.md](configuration.md) and `friday.example.toml` |
| A dependency or tool | [technology.md](technology.md) |
| A significant design choice | A new record in [decisions/](decisions/README.md) |
| What a phase delivers | [plan.md](plan.md) |

Write plainly: short sentences, concrete examples, no marketing. Prefer a table or a
list to a long paragraph. Link to code by path (`crates/friday-domain/src/work.rs`).
Describe what *is*; put what *will be* in the planned sections, marked as such.

### About plan.md

[plan.md](plan.md) is the working roadmap while Friday is being built. Each phase's
results move into the standalone docs as the phase lands. When every phase is done,
plan.md is deleted, and these docs must stand on their own without it.

## Glossary

The words Friday's code, docs and interfaces use, each with one meaning
([ADR 0016](decisions/0016-domain-driven-design.md)). A type has the same name as the thing.

**Conversations**

| Term | Meaning |
| --- | --- |
| **Conversation** | One chat thread, saved in the database, reopenable from any client. |
| **Transcript** | Everything said in a conversation, as people see it. |
| **Context** (model context) | The messages still sent to the model. The transcript can be longer; see [ADR 0007](decisions/0007-restart-context-instead-of-trimming.md). |
| **Source** | Which client something came from: `cli`, `app`, or the name of a device. |

**The assistant**

| Term | Meaning |
| --- | --- |
| **Turn** | One thing the user says and everything Friday does until she has answered. It's saved whole or not at all. |
| **Step** | One call to the model within a turn. |
| **Agent loop** | Send the conversation to the model, run the tools it asks for, send the results back, repeat until it answers. |
| **Tool** | Something Friday can do, described to the model with a JSON Schema. |
| **Provider** | A model backend: Gemini, Claude, Ollama, vLLM. Configured in `friday.toml`. |
| **Stand-in** | A model on this computer that answers while the usual one can't be reached. In the settings, `offline_provider`. |

**Approvals and audit**

| Term | Meaning |
| --- | --- |
| **Approval** | A tool waiting for the user's yes or no. Any client can answer; the first answer counts. |
| **Audit log** | A permanent record of what Friday did: one entry per tool call, and one per plan proposed or answered. The user's other edits aren't in it. |
| **Outcome** | How a tool call ended: `ok`, `error`, `declined`, `unknown_tool`. |

**Work board and schedule**

| Term | Meaning |
| --- | --- |
| **Work board** | The user's goals and tasks, which decide what Friday keeps working on. |
| **Goal** | An outcome the user is working toward, such as passing a course. |
| **Task** | A concrete piece of work, optionally toward a goal. |
| **Open**, **closed** | Open items are still in play (paused ones too); closed ones are done or dropped. |
| **Dropped** | Given up, but kept. Friday deletes nothing. |
| **Event** | Something at a fixed time in the user's schedule. In code, `CalendarEvent`. |
| **Routine** | A weekly commitment the planner must respect: sleep, classes, gym. |

**The plan**

| Term | Meaning |
| --- | --- |
| **Plan** | When the user's work is planned: the blocks, and the proposal that waits for their answer. |
| **Block** | Time set aside for a task. |
| **Proposal** | What Friday suggests to change about the plan. Nothing in it happens until the user approves it. |
| **Estimate** | How long a task takes in all. Without one, it can't be planned. |
| **Suggestion** | A task, or an estimate for one, that Friday proposes together with a plan. It isn't on the board until the user approves. |
| **Shortage** | Minutes of a task that don't fit before its deadline. |
| **Buffer** | How long before a deadline work should be done. |
| **Leftover** | The event in Google Calendar of a block that isn't planned any more. Friday deletes it, and Google may ask the user first. |
| **Study hours** | When work may be planned. Events, routines and sleep are taken out of them. |

**Integrations**

| Term | Meaning |
| --- | --- |
| **Integration** | An outside service that Friday can read, through a program of its own (an MCP server). Nothing starts until the user connects it. |
| **Account** | An integration that Friday comes with a server for: Moodle, Google, Outlook, and Mail on this Mac. The user signs in to it, or for Mail, chooses an account that is there. |
| **Connect**, **disconnect** | Let Friday use an integration, and stop letting her. Disconnecting an account forgets its sign-in. |
| **Held back** | What Google has and doesn't let Friday read. An event that she had stays as she last saw it; emails are only counted. |
| **Refresh** | Ask an integration again, now. |
| **Import** | Copying an account's tasks and events to Friday's records. Repeating it changes only what's different. |
| **Imported** | Said of a task or event that comes from an account, its **source**. The source owns what it is and when; the user owns the rest. |
| **Gone** | An imported item that its source no longer has. It's kept. |
| **Mailbox** | The mail of an account. It's read when asked, not imported. |
| **Mail on this Mac** | The one account in Apple's Mail app that the user lets Friday read. In code and commands, `mail`. |
| **Private content** | What comes from an account or another integration. Once it's in a conversation, searches ask first. |

**Backups**

| Term | Meaning |
| --- | --- |
| **Backup** | An encrypted copy of what Friday knows, in a folder of the user's. It has no keys or sign-ins. |
| **Passphrase** | What backups are encrypted with. Only the user knows it. |
| **Restore** | Put a backup in the place of what Friday has now, which is moved aside. |

**Devices**

| Term | Meaning |
| --- | --- |
| **Cloud copy** | The encrypted copy of Friday's records in the user's own Supabase project. This computer's database stays the main one. |
| **Connection** | How Friday reaches that project: an address with the password of her role there. |
| **Batch** | Changes that go to the cloud copy together, and arrive all or not at all. |
| **Take over** | To go on with the cloud copy on another computer. That one is the **writer** then, and the one before only reads. |
| **Unsent** | What a computer hadn't sent when another one took over. It stays there, or in a file. |
| **Head** | What the cloud copy says about itself, encrypted: what it has, and the **fingerprint** of all its records. |
| **Notification** | What a paired phone shows when Friday needs the user. It never says why. |
| **Remote access** | Letting devices reach Friday over a private network. Off until the user turns it on. |
| **Device** | Something of the user's that was paired, such as a phone. It has a name, and may do less than the clients on the computer. |
| **Pair** | Give a device its token, by typing a code on it that the computer shows. |
| **Revoke** | Take away a device's access. |

**The system**

| Term | Meaning |
| --- | --- |
| **Client** | Anything that talks to `fridayd`: the `friday` CLI, the desktop app, voice (Phase 6). |
| **Daemon** | `fridayd`, the long-running background process that owns the agent and the database. |
| **Domain event** | A fact about what just changed ("a task was saved"), used to keep clients up to date. |
| **Use case** | Something a client can ask for, such as "rename a conversation". A method on a service in `friday-application`. |
| **Port**, **adapter** | A trait saying what a use case needs, and the code that provides it. |
| **Capability** | Something the user can do in every client ([ADR 0017](decisions/0017-cli-and-app-parity.md)). |
