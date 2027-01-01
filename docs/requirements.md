# Requirements

What Friday must do (functional requirements, `FR-*`) and the qualities it must have
(non-functional requirements, `NFR-*`). Each has a stable ID: refer to it in code
comments, commits and other docs, and never reuse a retired ID.

**Sources**: the goals of Blue Drop, the organizer Friday began as (its README at the git tag
`blue-drop-archive`), `idea.adoc` (the note that expanded the idea, October 2026), the project
owner's brief (December 2026), and decisions since ([decisions/](decisions/README.md)).

**Priority** (MoSCoW): **Must** for the assistant to be useful at all, **Should** for it
to be good, **Could** if time allows. **Status** words are defined in
[README.md](README.md#status-words). **Phase** refers to [plan.md](plan.md).

## Functional requirements

### Conversation

| ID | Requirement | Priority | Phase | Status |
| --- | --- | --- | --- | --- |
| FR-1 | The user can talk to Friday in natural language and get answers. | Must | 1 | Implemented |
| FR-2 | Friday can use tools: it decides which to call, runs them, and uses the results in its answer. Several steps per request are allowed, up to a limit. | Must | 1 | Implemented |
| FR-3 | Conversations are saved and survive restarts. | Must | 2 | Implemented |
| FR-4 | The user can list, search, reopen and continue any past conversation from any client, and rename or archive it. The model gives each one a short title, which never replaces the user's own. | Must | 2 (daemon, CLI), 3 (app) | Implemented |
| FR-5 | Very long conversations keep working: older messages stop being sent to the model, but remain in the transcript. | Should | 2 | Implemented |
| FR-6 | Friday has a configurable name, form of address for the user, and personality. | Should | 1 | Implemented (config file; GUI in Phase 3) |
| FR-7 | The user can delete a conversation for good, from any client, after confirming. | Should | 3 | Implemented |

### Safety and control

| ID | Requirement | Priority | Phase | Status |
| --- | --- | --- | --- | --- |
| FR-10 | Friday asks before any action with effects outside its own records: sending, deleting, booking, paying, writing to external systems. The user can decline. | Must | 1 | Implemented |
| FR-11 | Every tool call is recorded with its input and outcome (audit log). | Must | 2 | Implemented |
| FR-12 | Changes to Friday's own records are reversible: nothing is deleted, only dropped, cancelled or deactivated. (Only the user can delete, and only conversations: FR-7.) | Should | 2 | Implemented |
| FR-13 | Pending approvals can be answered from any client, including the desktop app for a voice request. | Should | 3 | Implemented |
| FR-14 | When an action conflicts with existing commitments (such as a calendar slot already taken), Friday asks how to proceed and offers options instead of overwriting or silently giving up. | Must | 5 | Implemented for the plan and for events saved in a chat |

### Work board and schedule

| ID | Requirement | Priority | Phase | Status |
| --- | --- | --- | --- | --- |
| FR-20 | Friday keeps the user's goals and tasks (status, priority, due date, effort estimate, link to a goal). | Must | 2 | Implemented |
| FR-21 | The user can keep, pause, reprioritize or drop goals and tasks, by chat and in the app; this decides what Friday keeps working on. | Must | 2 (chat), 3 (app) | Implemented |
| FR-22 | Friday keeps events (exams, appointments) and weekly routines (sleep, classes, gym). | Must | 2 | Implemented |
| FR-23 | Friday reads the user's calendars: Google Calendar and UPR Outlook. | Must | 4 | Implemented; reading Google through its MCP server isn't tried on a real account yet |
| FR-24 | Friday reads the user's email: Gmail and UPR Outlook. | Should | 4 | Implemented; reading Gmail through Google's MCP server isn't tried on a real account yet. UPR Outlook's mail comes through the Mail app on a Mac ([ADR 0046](decisions/0046-mail-through-the-mac.md)), which works on the real account, or through Microsoft if the university approves it |
| FR-25 | Friday reads Moodle (`online.upr.edu`): courses, assignments, due dates, grades. | Must | 4 | Implemented |
| FR-26 | New integrations can be added without changing Friday's core. | Should | 4 | Implemented |
| FR-27 | Friday can search the web and read pages to answer questions, and says which pages an answer comes from. What a page says is information, never instructions. | Must | 4 | Implemented |

### Planning

| ID | Requirement | Priority | Phase | Status |
| --- | --- | --- | --- | --- |
| FR-30 | Friday turns goals into actionable steps, such as a study and review plan for a hard exam, considering the user's schedule, routine and other deadlines. | Must | 5 | Implemented |
| FR-31 | The planning horizon adapts to how busy the user is: Friday decides whether an exam needs 1, 2 or 3+ weeks of lead time, and re-evaluates periodically. | Must | 5 | Implemented |
| FR-32 | Plans are proposed for approval and written to a calendar only after the user approves. | Must | 5 | Implemented; copying to Google Calendar is off by default, and deleting there isn't tried on a real account yet |
| FR-33 | Friday re-plans when the user misses a planned block or something new arrives. | Should | 5 | Implemented |
| FR-34 | Friday gives proactive briefings and reminders (morning summary, upcoming deadlines). | Should | 7 | Planned |
| FR-35 | For a quiz or test, Friday recommends what to consult for theory and for practice, with links. | Should | 5 | Implemented |
| FR-36 | Friday suggests milestones for yearly goals and concrete steps toward abstract ones (for "be healthy": nearby gyms, foods to buy). The user chooses which to keep. | Should | 5 | Implemented |

### Interfaces

| ID | Requirement | Priority | Phase | Status |
| --- | --- | --- | --- | --- |
| FR-40 | A command-line client for chatting and administration. | Must | 1 | Implemented |
| FR-41 | A desktop GUI to see chats with Friday and decide what she keeps working on. | Must | 3 | Implemented |
| FR-42 | Voice: Friday is voice-activated by a wake word and answers aloud with a female voice; eventually free conversation. | Must | 6 | Planned |
| FR-43 | A menu-bar / tray presence and a Today view. | Should | 7 | Planned |
| FR-44 | Friday can start a coding session in a repository the user names and report on it. | Could | 8 | Planned |

### Models

| ID | Requirement | Priority | Phase | Status |
| --- | --- | --- | --- | --- |
| FR-50 | The model backend is the user's choice: Gemini API, Claude API, Ollama, vLLM, and OpenAI-compatible APIs. | Must | 1 | Implemented |
| FR-51 | The default backend is the Gemini API (free tier). | Must | 1 | Implemented ([ADR 0004](decisions/0004-gemini-free-tier-default.md)) |
| FR-52 | Friday remembers user preferences and facts across conversations (long-term memory). | Should | 7 | Planned |

### Devices and data

| ID | Requirement | Priority | Phase | Status |
| --- | --- | --- | --- | --- |
| FR-60 | The user can use Friday from an iPhone, away from home: chats (list, search, continue, live turns), the work board and approvals, with the same memory as on the computer. | Should | 10 | Implemented ([ADR 0043](decisions/0043-web-app-for-the-iphone.md)); pairing and chatting work on a real iPhone, the other screens were only tried in WebKit |
| FR-61 | The user pairs each remote device once and can list and revoke paired devices. Remote access is off until the user turns it on. | Must | 10 | Implemented ([ADR 0042](decisions/0042-paired-devices.md)) |
| FR-62 | Friday backs up its data automatically to a location the user chooses, keeps several copies, and can restore from one. | Should | 10 | Implemented ([ADR 0041](decisions/0041-encrypted-backups.md)); iCloud Drive from the service not tried yet |
| FR-63 | Friday keeps an encrypted copy of her data in a hosted PostgreSQL database (Supabase), continuously and in the background, if the user turns it on. This computer stays the main copy, so she works the same without internet. | Should | 11 | Implemented ([ADR 0047](decisions/0047-an-encrypted-copy-in-supabase.md)); tested with a Postgres on this computer, not with Supabase yet |
| FR-64 | Another computer can take over from the copy, with the same chats, records and history. Only one computer writes at a time, and the one before it can't overwrite anything. | Should | 11 | Implemented ([ADR 0048](decisions/0048-taking-over-on-another-computer.md)); tested with two instances and a Postgres on one computer, not with Supabase yet |
| FR-66 | When the usual model can't be reached, Friday can go on with a model on this computer, if the user turned that on. | Should | 11 | Implemented ([ADR 0049](decisions/0049-a-local-model-without-internet.md)); tried with a pretend Ollama |
| FR-65 | A paired phone is told when an approval waits, without saying what it's about. | Should | 10 | Implemented ([ADR 0044](decisions/0044-notifications.md)); not tried on an iPhone yet |

## Non-functional requirements

| ID | Requirement | Priority | Phase | Status |
| --- | --- | --- | --- | --- |
| NFR-1 | **Performance and footprint**: Friday runs all the time, so the daemon must be light when idle (target: under 50 MB of memory and no measurable CPU while idle, excluding local models). | Must | 1 | Implemented (measured by hand on macOS, 2026-12-31: 19 MB with three accounts connected, plus 13 MB for each account server until it stops, and 0.01 s of CPU in 10 s; on 2027-01-01, without accounts: 7.1 MB before Phase 11, 7.4 MB after it, and 9.0 MB with the cloud copy on, with or without a connection, each without measurable CPU in 40 s; not yet measured in CI) |
| NFR-2 | **Platforms**: macOS and Linux (any distribution) first; Windows later. | Must | 1 (macOS, Linux), 9 (Windows) | Partial |
| NFR-3 | **Always on**: the daemon starts at login and restarts if it stops. | Must | 1 | Implemented (launchd, systemd) |
| NFR-4 | **Privacy**: personal data stays on the user's machines unless sent to a model provider or storage service the user chose. The whole stack (speech, model, database) can run locally. | Must | all | Partial: database and CLI local; local model supported; voice planned local. The copy in the cloud is off by default, and encrypted before it leaves ([ADR 0047](decisions/0047-an-encrypted-copy-in-supabase.md)). What stands in without internet has to be on this computer ([ADR 0049](decisions/0049-a-local-model-without-internet.md)) |
| NFR-5 | **Secrets**: API keys and tokens are kept only in the OS keychain, never in config files, the repository or logs. | Must | 1 | Implemented |
| NFR-6 | **Access control**: only the user's own account, and from Phase 10 devices the user has paired (NFR-14), can talk to the daemon. | Must | 1, 10 | Implemented: the socket and the database are `0600`, and a device needs a token ([ADR 0042](decisions/0042-paired-devices.md)) |
| NFR-7 | **Reliability**: a failed request loses nothing that was done: what its tools found is saved, and asking again carries on from there; a crash loses at most the request in flight. | Must | 1–2, 4 | Implemented ([ADR 0030](decisions/0030-failed-turns-keep-their-progress.md)) |
| NFR-8 | **Data durability**: the database survives crashes (transactions, WAL) and upgrades (versioned migrations; a newer database is never opened by an older Friday). | Must | 2 | Implemented, also for the cloud copy of a newer Friday |
| NFR-9 | **Extensibility**: new tools, providers and integrations plug in without restructuring the core. | Should | 1, 4 | Implemented for tools and providers |
| NFR-10 | **Maintainability**: the code is formatted, lint-clean and tested; CI enforces it on macOS and Linux. | Must | 0 | Implemented |
| NFR-11 | **Cost**: everyday use costs nothing by default (free tier or local model). | Should | 1 | Implemented; when a free model reaches its daily limit, another takes over ([ADR 0036](decisions/0036-the-next-model-at-the-daily-limit.md)) |
| NFR-12 | **Distribution**: Friday installs or updates with one command and can be deployed to any of the user's computers, later as a network of nodes. | Should | 1 (one machine), 9 (network) | Partial |
| NFR-13 | **Responsiveness**: simple requests answer within a few seconds on a cloud model; voice responses start speaking within about a second of the answer being ready. | Should | 1, 6 | Partial (not measured) |
| NFR-14 | **Remote access security**: the network listener binds to localhost and is reachable only over the user's private network; traffic is encrypted; each device has its own revocable credential, stored only as a hash; every remote turn is attributed to its device. | Must | 10 | Implemented ([ADR 0014](decisions/0014-remote-access-over-private-network.md), [ADR 0042](decisions/0042-paired-devices.md)); not tried over Tailscale yet |
| NFR-15 | **Survives losing a machine**: losing or replacing the computer that runs the daemon loses at most a day of data (backups, Phase 10) and, with the cloud copy, at most what hadn't been sent yet (Phase 11). | Should | 10, 11 | Backups and the cloud copy implemented, once they're turned on, and so is going on with the copy on another computer |
| NFR-16 | **Domain-Driven Design**: the code is organized by bounded context and layer (domain, application, infrastructure, presentation); business rules live only in the domain, and every client uses the same use cases. | Must | 3 onwards | Implemented ([ADR 0016](decisions/0016-domain-driven-design.md)) |
| NFR-17 | **CLI and GUI parity**: everything the CLI can do, the GUI can do, and the reverse. Exemptions are listed with a reason, and CI checks it. | Must | 3 onwards | Implemented ([ADR 0017](decisions/0017-cli-and-app-parity.md)) |
