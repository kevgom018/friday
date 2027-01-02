# Daemon protocol

How clients talk to `fridayd`. This is the reference for anyone writing a client.
In Rust, `friday_protocol::Client` does the connecting, framing and version check. Code: `crates/friday-protocol`; the
daemon's answers are in `crates/friday-core/src/connection.rs` and `requests.rs`.

**Protocol version: 3** (`PROTOCOL_VERSION`; reported by `status`).

## Transport

Programs on this computer use a socket. A [paired device](#from-a-paired-device) uses the same messages over a WebSocket.

- A Unix domain socket at `paths::socket_path()`: `~/Library/Application Support/friday/fridayd.sock`
  on macOS, `$XDG_RUNTIME_DIR/friday/fridayd.sock` on Linux, or
  `$FRIDAY_DATA_DIR/fridayd.sock`. Mode `0600`: only the user's account can connect.
- **Framing**: one JSON object per line (newline-delimited JSON, UTF-8). Blank lines are
  ignored.
- Every message has a `"type"` field in snake_case. Unknown fields are ignored, so
  adding an optional field is a compatible change.
- A connection carries one request at a time: send a request, read until its final
  reply, then send the next. Use separate connections for parallel work, such as one
  for chatting and one subscribed to events. The exception is a running `chat`, during
  which a client may send `answer_approval` and `cancel_turn`.
- **On connecting, send `status` and check `protocol`.** If it isn't the version the client
  was built for, tell the user to update instead of guessing.
- Keys never travel over the socket. A client that saves one writes it to the keychain and
  sends `reload_credentials` with its name.

## Requests and replies

| Client sends | Daemon replies |
| --- | --- |
| `chat` | `turn_started`, then any of `stand_in` / `text_delta` / `text` / `tool_started` / `tool_finished` / `confirm_request` / `approval_resolved` / `rejected`, then `done`, `cancelled` or `error` |
| `cancel_turn` | `ok` |
| `list_conversations` | `conversations` |
| `get_conversation` | `conversation` |
| `rename_conversation` | `ok` |
| `archive_conversation` | `ok` |
| `delete_conversation` | `ok` |
| `list_approvals` | `approvals` |
| `answer_approval` | `ok` |
| `list_work` | `work` |
| `save_goal` | `goal` |
| `save_task` | `task` |
| `place_task` | `task` |
| `sort_tasks` | `ok` |
| `suggest_milestones` | `milestones` |
| `suggest_searches` | `searches` |
| `find_material`, `drop_material` | `task` |
| `list_schedule` | `schedule` |
| `set_event_busy` | `calendar_event` |
| `get_plan`, `make_plan`, `prepare`, `edit_suggestion`, `approve_plan`, `decline_plan`, `undo_plan`, `set_plan_calendar`, `set_block` | `plan` |
| `edit_plan`, `move_block` | `plan`, or `conflict` |
| `list_leftovers` | `leftovers` |
| `delete_leftover`, `answer_leftover` | `leftover` |
| `list_audit` | `audit` |
| `get_settings` | `settings` |
| `update_settings` | `settings` |
| `init_config` | `settings` |
| `reload_credentials` | `ok` |
| `list_integrations` | `integrations` |
| `connect_integration` | `integration` |
| `disconnect_integration` | `integration` |
| `refresh_integration` | `integration` |
| `get_backups`, `set_backups`, `make_backup` | `backups` |
| `apply_restore` | `ok`, and then every connection closes |
| `take_over_cloud` | `cloud_taken_over` |
| `list_unsent` | `unsent` |
| `get_cloud`, `turn_on_cloud`, `turn_off_cloud`, `replace_cloud` | `cloud` |
| `find_cloud` | `cloud_found` |
| `check_cloud` | `cloud_checked` |
| `list_devices`, `set_remote`, `revoke_device` | `devices` |
| `pair_device` | `pairing` |
| `cancel_pairing` | `ok` |
| `subscribe` | `ok`, then `event` messages until the connection closes |
| `status` | `status` |

Any request can get `error` instead: `{"type": "error", "message": "..."}`, and so does a
line that isn't a message. The connection stays open after an error.

Wherever a request takes the id of something, it accepts the full id or any unique prefix.

### chat

Say something to Friday.

```json
{"type": "chat", "text": "What's due this week?"}
{"type": "chat", "conversation": "c69deec9", "text": "And next week?", "source": "app"}
```

| Field | Required | Meaning |
| --- | --- | --- |
| `text` | yes | What the user said. |
| `conversation` | no | Continue this conversation. Leave out to start a new one. |
| `source` | no | Which client this is (`cli`, `app`, `voice`); recorded on new conversations. Default `cli`. For a paired device it's ignored: Friday uses the name that the user gave it. |
| `key` | no | Something random that names this message. Send the same one with the same message after a lost connection, and Friday won't answer it twice. |

If a message with that `key` arrived before, the only reply is `already_started`, with its conversation, and nothing runs. The
daemon remembers the last 200, until it restarts:

```json
{"type": "already_started", "conversation": "c69deec9-12be-497d-91a6-aaf48bb252d4"}
```

The daemon replies, in order:

```json
{"type": "turn_started", "conversation": "c69deec9-12be-497d-91a6-aaf48bb252d4"}
{"type": "tool_started", "name": "list_work", "input": {}}
{"type": "tool_finished", "name": "list_work", "ok": true}
{"type": "text_delta", "text": "You have two "}
{"type": "text_delta", "text": "things due: ..."}
{"type": "text", "text": "You have two things due: ..."}
{"type": "done", "text": "You have two things due: ..."}
```

- `{"type": "stand_in", "model": "qwen3:8b", "instead_of": "gemini-helium"}` comes before the first answer of a model on
  this computer, while the usual one can't be reached. At most once in a turn for the same pair.
- `turn_started` always comes first and carries the full conversation id; keep it to
  continue the conversation.
- `text_delta` is a piece of the text being written. The `text` that follows has the whole
  block and replaces the pieces, so a client can ignore the deltas. A provider that can't
  stream sends no deltas, only `text`.
- `text` can come several times (text before and after tool calls); `done.text` is all
  of it joined with newlines.
- `error` instead of `done` means the turn failed. If tools had finished, their results are saved, and
  sending the same `text` to the conversation again carries on from there. Otherwise nothing is
  saved. `get_conversation` tells which: see `unfinished`.
- **The turn doesn't depend on the client.** If it disconnects, the turn goes on and is
  saved ([ADR 0018](decisions/0018-turns-outlive-clients.md)).

**Confirmation.** If a tool needs approval, the daemon sends

```json
{"type": "confirm_request", "approval": "5f0c...", "tool": "save_note", "input": {"text": "..."},
 "reason": "It adds to your notes file."}
```

and the turn waits for an `answer_approval` from this connection or any other. Whoever
answers, this client gets

```json
{"type": "approval_resolved", "approval": "5f0c...", "approved": true, "by": "app"}
```

so a client that is asking the user should stop asking. `approved` and `by` are missing if
the turn was stopped instead.

**During a turn**, `answer_approval` and `cancel_turn` get no reply of their own on this
connection: `approval_resolved` and `cancelled` show that they worked. If they didn't, or
for any other message, the reply is `{"type": "rejected", "message": "..."}` and the turn
goes on.

### cancel_turn

```json
{"type": "cancel_turn", "conversation": "c69deec9"}
```

Stops what Friday is doing in a conversation, whoever started it, and any turns waiting
behind it. Nothing is saved; a tool already running finishes first. The client that started
the turn gets `cancelled`.

### list_approvals, answer_approval

```json
{"type": "list_approvals"}
{"type": "approvals", "items": [
  {"id": "5f0c...", "conversation": "c69deec9-...", "tool": "save_note",
   "input": {"text": "..."}, "reason": "It adds to your notes file.",
   "requested_at": "2026-12-29T15:00:00Z"}
]}
{"type": "answer_approval", "approval": "5f0c", "approve": true, "source": "app"}
```

Oldest first. The first answer counts; a later one gets an `error`. `source` (default `cli`)
says which client answered.

### list_conversations

```json
{"type": "list_conversations", "limit": 20, "search": "calculus", "include_archived": false}
```

All fields are optional (`limit` defaults to 50, at most 500). `search` matches titles
and message text, case-insensitively. Newest activity first.

```json
{"type": "conversations", "items": [
  {"id": "c69deec9-...", "title": "Calculus exam prep", "source": "cli",
   "created_at": "2026-12-28T04:25:45Z", "updated_at": "2026-12-28T04:25:58Z",
   "archived": false, "message_count": 12}
]}
```

`title` is `null` until the first turn is saved, then the first question. Soon after `done`,
the model's title replaces it and a `conversation_updated` event says so.

### get_conversation

```json
{"type": "get_conversation", "conversation": "c69deec9"}
```

```json
{"type": "conversation",
 "summary": {"id": "c69deec9-...", "title": "...", "...": "..."},
 "transcript": [
   {"kind": "user", "seq": 0, "at": "2026-12-28T04:25:45Z", "text": "Add a task..."},
   {"kind": "tool_call", "seq": 1, "at": "...", "id": "call_1", "tool": "save_task", "input": {"title": "..."}},
   {"kind": "tool_result", "seq": 2, "at": "...", "tool_use_id": "call_1", "output": "{...}", "is_error": false},
   {"kind": "assistant", "seq": 3, "at": "...", "text": "Added it to your board."}
 ]}
```

An answer with links can have `"known_links": ["https://..."]`: those the user wrote or a search
found. A client that shows only a link's words must show the whole address of any other, and ask,
before opening it ([ADR 0029](decisions/0029-links-show-where-they-go.md)).

If Friday is answering in this conversation right now, there is also
`"active_turn": {"text": "...", "source": "cli"}`: what the user said, which joins the
transcript when the turn is done.

If a failed turn left its question without an answer, there is also `"unfinished": "Any news?"`. The
transcript then ends with what Friday found. Sending that text with `chat` carries on from there,
without adding the question again ([ADR 0030](decisions/0030-failed-turns-keep-their-progress.md)).
It stays until that turn is done, so a client shows it only when there's no `active_turn`.

Transcript items (`kind`): `user`, `assistant`, `tool_call`, `tool_result`. Runtime
context and provider-internal blocks are left out. `seq` is the stored message
number; one message can produce several items.

### rename_conversation, archive_conversation

```json
{"type": "rename_conversation", "conversation": "c69deec9", "title": "Calculus exam prep"}
{"type": "archive_conversation", "conversation": "c69deec9"}
{"type": "archive_conversation", "conversation": "c69deec9", "archived": false}
```

`archived` defaults to `true`; send `false` to unarchive. Both reply `ok` and publish a
`conversation_updated` event.

### delete_conversation

```json
{"type": "delete_conversation", "conversation": "c69deec9"}
```

Removes the conversation and its messages for good, replies `ok` and publishes
`conversation_deleted`. Audit entries stay, without their `conversation`. While a turn runs
there it's an `error`. Clients ask the user before sending this.

### list_work, save_goal, save_task

```json
{"type": "list_work", "include_closed": false}
{"type": "work", "goals": [{"id": "...", "title": "...", "status": "active", "priority": 2, "...": "..."}],
 "tasks": [{"id": "...", "title": "...", "status": "todo", "priority": 1, "due": "2027-01-15", "...": "..."}]}
{"type": "save_task", "title": "Read chapter 7", "due": "2027-01-15", "estimate_minutes": 90}
{"type": "save_task", "id": "ab12", "status": "paused", "due": ""}
```

Without `id`, creates (a `title` is required); with one, edits. A missing field is left
alone, an empty string clears an optional one, and `estimate_minutes: 0` clears the
estimate. The reply is the saved record. A task copied from an account has `imported`:
`description`, `link`, `submitted` and `gone`. Its `title` and `due` can't be changed: that's an
`error` that says where they can. Fields and values:
[data-model.md](data-model.md#goals-and-tasks-the-work-board).

Tasks come in the order of the board. `placed` is true for one that the user put where it is.

### place_task, sort_tasks

```json
{"type": "place_task", "task": "ab12", "before": "cd34"}
{"type": "task", "task": {"id": "ab12...", "placed": true, "...": "..."}}
{"type": "sort_tasks", "status": "todo"}
{"type": "ok"}
```

`place_task` puts a task right before another with the same `status`, or last without `before`. `sort_tasks` puts the
tasks with a status back in order of due date and priority.

### suggest_milestones

```json
{"type": "suggest_milestones", "goal": "ab12"}
{"type": "milestones", "milestones": [{"title": "Run 5 km", "target_date": "2027-03-01"}]}
{"type": "save_goal", "title": "Run 5 km", "target_date": "2027-03-01", "parent_id": "ab12"}
```

Asks the model, which can take a while, and saves nothing. To keep one, save it as a goal with that `parent_id`. An
empty `parent_id` makes a milestone a goal of its own.

### suggest_searches, find_material, drop_material

```json
{"type": "suggest_searches", "task": "cd34"}
{"type": "searches", "theory": "limits explained", "practice": "limits practice problems"}
{"type": "find_material", "task": "cd34", "theory": "limits explained", "practice": "limits old exams"}
{"type": "task", "task": {"id": "...", "material": [{"kind": "theory", "title": "...", "link": "https://...", "why": "..."}], "...": "..."}}
{"type": "drop_material", "task": "cd34", "link": "https://..."}
```

`suggest_searches` only writes the words. **Show them to the user before `find_material`**, which sends exactly what
it gets to the search service, and keeps the best pages with the task in place of those of the same kind. Either
kind can be left out.

### list_schedule

```json
{"type": "list_schedule", "from": "2027-01-11", "days": 7, "include_cancelled": false}
{"type": "schedule",
 "events": [{"id": "...", "title": "Exam", "start": "2027-01-15T09:00-04:00", "end": "...", "all_day": false, "status": "confirmed", "...": "..."}],
 "routines": [{"id": "...", "title": "Sleep", "kind": "sleep", "days": ["mon"], "start_time": "23:00", "end_time": "07:00", "...": "..."}]}
```

`from` defaults to today and `days` to 7 (at most 62). Routines are the active ones. An event
copied from a calendar has `imported`, as tasks do; with `gone`, it's listed only with
`include_cancelled`.

While the plan is copied to Google Calendar, this and `get_plan` also make Friday look there for what the user
moved or deleted, at most once a minute. The reply doesn't wait for it: a `plan_updated` event follows if
something changed.

An event has `busy`, whether it takes up the user's time, and `busy_chosen`, whether the user said
so or Friday worked it out.

### set_event_busy

```json
{"type": "set_event_busy", "event": "ab12", "busy": false}
{"type": "calendar_event", "event": {"id": "ab12...", "busy": false, "busy_chosen": true, "...": "..."}}
```

Without `busy`, Friday decides again.

### The plan

```json
{"type": "get_plan", "from": "2027-01-11", "days": 7}
{"type": "make_plan", "daily_minutes": 240, "buffer_hours": 6}
{"type": "plan", "plan": {
  "blocks": [{"id": "...", "task_id": "...", "title": "Read chapter 7", "start": "2027-01-11T16:00-04:00", "end": "...",
              "status": "planned", "chosen": false, "in_calendar": true}],
  "proposal": {"id": "ab12...", "version": 1,
    "suggestions": [{"task_id": "...", "title": "Review limits", "minutes": 90, "is_new": true, "serves": "Calculus exam"}],
    "changes": [{"block": "...", "task_id": "...", "title": "Read chapter 7",
                 "from": {"start": "...", "end": "..."}, "to": {"start": "...", "end": "..."}}],
    "short": [{"task_id": "...", "title": "Practice", "minutes": 60}],
    "ways_out": [{"daily_minutes": 210}, {"buffer_hours": 6}],
    "later": [{"task_id": "...", "title": "Final", "from": "2027-04-20"}],
    "overdue": [], "limits": {}, "created_at": "..."},
  "can_undo": false, "without_estimate": 2,
  "calendar": {"synced_at": "2027-01-11T15:00:00Z"}}}
```

Every message about the plan is answered with `plan`. `from` defaults to a week ago, and without
`days` everything to come is included. `proposal` is missing when nothing waits for an answer.

A change without `from` is a new block, and one without `to` takes a block out. `short` is what
doesn't fit before its deadline; sending `make_plan` with any one of `ways_out` makes everything fit.
Both fields of `make_plan` are optional and count for that plan only.

```json
{"type": "edit_plan", "plan": "ab12", "version": 1, "block": "cd34", "start": "2027-01-15T16:00", "minutes": 60}
{"type": "approve_plan", "plan": "ab12", "version": 2}
{"type": "decline_plan", "plan": "ab12", "version": 2}
{"type": "undo_plan"}
```

`edit_plan` gives a block another time or length, or without both, leaves its change out. It makes a
new `version`. `approve_plan` names the version that the user saw: with an old one, or when a time
isn't free any more, the reply is an `error` and nothing is planned. In the second case there's a new
proposal to look at.

```json
{"type": "set_plan_calendar", "on": true}
```

Copies the plan to the user's "Friday" calendar in Google Calendar, or stops that. The client signs in first and
saves that in the keychain. The reply is an `error` when that calendar can't be found. While it's on, the plan has
`calendar`, with a `problem` if the last try failed, and a block that is there has `in_calendar`.

```json
{"type": "list_leftovers"}
{"type": "leftovers", "items": [{"block": "ab12…", "title": "Read", "start": "...", "end": "...", "because": "asks"}]}
{"type": "delete_leftover", "block": "ab12…"}
{"type": "leftover", "because": "asks", "question": {"id": "...", "product": "Google Calendar", "tool": "delete_event",
 "message": "**Not planned any more: Read** ...", "title": "Allow Friday to use delete_event?",
 "options": [{"value": "ALLOW_ONCE", "label": "Allow once"}, {"value": "DENY_ONCE", "label": "Don't allow"}]}}
{"type": "answer_leftover", "block": "ab12…", "question": "...", "choice": "ALLOW_ONCE"}
```

Leftovers are events of blocks that aren't planned any more. Friday deletes them by herself; those that she couldn't
are counted in the plan's `calendar`: `leftovers` in all, and `asking` for those that Google has a question about.
`because` is `asks`, `kept` or `refused`. A `leftover` without `because` is gone. With a `question`, nothing happened
yet: show its `message` (Markdown) and `title`, and a button for each option, and send the `value` that the user picked.
A client must never pick one. Without `choice`, the user closed it, and it can be asked again. An answer can lead to
another question. Each question is good for one answer.

```json
{"type": "prepare", "item": "ab12"}
{"type": "edit_suggestion", "plan": "ab12", "version": 1, "task": "cd34", "title": "Review limits", "minutes": 60}
```

`prepare` asks the model for the tasks that lead to a goal or an event, or how long a task takes that has
no estimate, and proposes a plan with them. `item` is the id of any of those. `suggestions` are tasks
(`is_new`), or estimates for tasks that are there; approving the plan puts them on the board.
`edit_suggestion` changes one, or without `title` and `minutes`, leaves it out. The rest of the plan is
worked out again, and times that the user picked in it stay.

```json
{"type": "set_block", "block": "cd34", "status": "done"}
{"type": "move_block", "block": "cd34", "start": "2027-01-15T16:00"}
{"type": "conflict", "with": ["Dentist"], "free": [{"start": "2027-01-15T17:00-04:00", "end": "..."}]}
```

A block is `planned`, `done`, `missed`, `skipped` or `dropped`
([what they mean](data-model.md#blocks-and-proposals-the-plan)); `missed` can't be set. `conflict` says
that something is at that time, so nothing changed, and which times are free.

### list_audit

```json
{"type": "list_audit", "limit": 50, "before": 812, "conversation": "c69deec9", "outcome": "declined"}
{"type": "audit", "items": [
  {"id": 811, "at": "2026-12-29T15:00:00Z", "conversation": "c69deec9-...", "tool": "save_note",
   "input": {"text": "..."}, "outcome": "declined", "detail": null, "source": "iPhone", "answered_by": "app"}
]}
```

`source` is the client that asked, and `answered_by` the one where the user said yes or no. Each is left out if there's
none, and for entries from before Friday kept them.

Newest first. All fields are optional (`limit` defaults to 50, at most 500). For the next
page, send the last `id` as `before`.

### get_settings, update_settings, init_config, reload_credentials

```json
{"type": "get_settings"}
{"type": "settings", "settings": {
  "location": "/Users/me/Library/Application Support/friday/friday.toml", "exists": true,
  "default_provider": "gemini", "providers": [{"name": "gemini", "model": "gemini-helium", "fallback_models": ["gemini-3.8-flash"], "is_here": false},
    {"name": "ollama", "model": "qwen3:8b", "fallback_models": [], "is_here": true}],
  "private_provider": "ollama", "offline_provider": "ollama",
  "keys": [{"name": "gemini", "used_for": "model"}, {"name": "tavily", "used_for": "search"}],
  "assistant_name": "Friday", "user_name": "boss", "persona": null}}
{"type": "update_settings", "default_provider": "claude", "models": {"claude": "claude-opus-5-5"},
 "fallback_models": {"gemini": ["gemini-4-hydrogen", "gemini-3.8-flash"]}, "persona": ""}
```

`update_settings` edits `friday.toml`, keeping its comments, and applies the change at once
(running turns finish as they began). An empty string clears `private_provider`, `offline_provider`, `user_name` or
`persona`. Only a provider that `is_here`, on this computer, can be the `offline_provider`. `fallback_models` replaces the whole list of a provider; a provider without that field can't have one. `planner` has the [preferences for planning](configuration.md#planner), and in an update
only those that change; an empty string in its `days` makes that day like the others. `keys` lists what a key can be saved for, not whether there is one.
Unknown fields are refused: in particular a provider's address can only be changed in the
file, because pointing a provider at another server would send it the user's key.

`init_config` writes the annotated example if there's no file. `reload_credentials` reads
a key from the keychain again, after a client changed it: the one in the optional `name`, such as `gemini`, or any
of them. `fridayd` keeps the others that it has read, so that macOS doesn't ask about them again
([ADR 0045](decisions/0045-signed-programs-on-macos.md)). `connect_integration` and `set_plan_calendar` do this for
their own sign-in.

### list_integrations, connect_integration, preview_disconnect, disconnect_integration, choose_calendars, refresh_integration

```json
{"type": "list_integrations"}
{"type": "integrations", "items": [
  {"name": "moodle", "account": true, "state": "connected", "problem": null, "...": "..."},
  {"name": "weather", "account": false, "state": "failing", "problem": "there is no program `weather-mcp`; ...",
   "last_refresh": "2026-12-30T15:00:00Z", "tools": 0}
]}
{"type": "connect_integration", "name": "weather"}
{"type": "integration", "integration": {"name": "weather", "state": "connected", "...": "..."}}
```

They are the user's accounts (`account` is true), which are always listed (`mail` only on a Mac), and the ones in
`friday.toml`; a client can't add one, because it names a program to run. Before connecting an
account, the client signs in and saves the result in the keychain; it never sends it here.
Disconnecting one removes it from the keychain.
`state` is `disconnected`, `connected` or `failing` (connected, but it didn't answer the last
time; `problem` says what to do). `last_refresh` is the last time it answered, and `tools` how
many tools it offers now.

`disconnect_integration`, `connect_integration`, `choose_calendars` and `refresh_integration` reply when the server has answered or failed, which can take up to 30 seconds, and a minute for `mail`.
If connecting fails the reply is `error` and it stays as it was. If refreshing fails the reply
is still `integration`, with the `problem`.

`google` also has `calendars`, once it was read, and `held_back` if Google has events that it doesn't let Friday read
any more. `choose_calendars` takes the ids of the calendars to read, reads them at once, and drops what came from the
others. One that's `busy_only` can't be chosen.

```json
{"type": "choose_calendars", "name": "google", "calendars": ["me@example.com"]}
{"type": "integration", "integration": {"name": "google", "state": "connected", "held_back": 2, "calendars": [
  {"id": "me@example.com", "name": "Me", "chosen": true, "busy_only": false}, "..."], "...": "..."}}
```

`mail` is one account in the Mac's Mail app. There's nothing to sign in to: the client shows the accounts that are there, and
connects the one that the user chooses. It may be connected already; then this changes it.

```json
{"type": "list_mail_accounts"}
{"type": "mail_accounts", "items": [{"id": "5E1F...", "name": "University", "chosen": false, "is_outlook": true}]}
{"type": "choose_mail_account", "account": "5E1F...", "is_outlook": true}
{"type": "integration", "integration": {"name": "mail", "state": "connected",
  "mail_account": {"name": "University", "is_outlook": true}, "...": "..."}}
```

`is_outlook` says that it's what the user calls their Outlook mail. In the list it's a guess, except for the one that's `chosen`. Both
can open Mail, and the first time macOS asks the user, so the replies can take two minutes. Elsewhere than on a Mac they
get `error`.

Disconnecting `google` deletes the events that were copied from it. `preview_disconnect` says how many, for a client to
tell the user before it disconnects, and which chats have something from Google in them. For the others, whose copies
stay, everything is 0.

```json
{"type": "preview_disconnect", "name": "google"}
{"type": "disconnect_preview", "events": 120, "with_notes": 3, "chats": [{"id": "...", "title": "...", "...": "..."}], "stops_plan_copy": true}
```

`stops_plan_copy`: the plan is copied to a calendar there. When Friday gives the sign-in back, Google probably ends everything
that it allowed her, the copy included.

Refreshing `google` also brings the plan's calendar up to date, if the plan is copied to it. How that went is in
`plan_calendar`, as in [the plan](#the-plan). One side can fail and the other not:

```json
{"type": "integration", "integration": {"name": "google", "state": "connected", "...": "..."},
 "plan_calendar": {"problem": "...", "synced_at": "2026-12-30T15:00:00Z", "leftovers": 0, "asking": 0}}
```

### get_backups, set_backups, make_backup, apply_restore

```json
{"type": "set_backups", "nightly": true, "folder": "~/Documents/Friday", "keep": 7}
{"type": "backups", "backups": {"nightly": true, "folder": "/Users/me/Documents/Friday", "is_chosen": true, "keep": 7,
 "has_passphrase": true, "made_at": "2027-01-12T07:00:05Z", "items": [
   {"name": "friday-20270112T070005Z.tar.age", "made_at": "2027-01-12T07:00:05Z", "bytes": 1200000}]}}
```

In `set_backups` a missing field is left alone, and an empty `folder` goes back to the usual one. Turning `nightly` on
needs a passphrase in the keychain, which the client saves there before it sends `reload_credentials`; it never travels
here. `make_backup` replies when the backup is in the folder and was opened again to check it. `problem` says why the
last try didn't work.

Restoring is mostly the client's work, because it replaces what the daemon runs on
([ADR 0041](decisions/0041-encrypted-backups.md)). The client opens the file, asks the user, puts the files ready in the
data folder, and sends `apply_restore`. The daemon replies `ok`, starts again with them, and answers on the same socket
a moment later. With nothing ready it replies `error`.

### get_cloud, turn_on_cloud, turn_off_cloud, check_cloud, find_cloud, replace_cloud, take_over_cloud, list_unsent

```json
{"type": "get_cloud"}
{"type": "cloud", "cloud": {"state": "on", "is_whole": true, "waiting": 3, "arrived_at": "2027-01-12T15:00:00Z",
 "problem": "Supabase can't be reached", "bytes": 61000000, "space": 500000000, "room": "plenty",
 "has_connection": true, "has_passphrase": true}}
{"type": "turn_off_cloud", "delete": false}
{"type": "check_cloud"}
{"type": "cloud_checked", "items": [{"what": "chats", "same": 40, "different": 0, "only_here": 0, "only_there": 0, "waiting": 1}]}
{"type": "find_cloud"}
{"type": "cloud_found", "found": {"here": [{"what": "chats", "count": 41}], "seen": "...",
 "there": {"changed_at": "2027-01-12T15:00:00Z", "counts": [{"what": "chats", "count": 40}], "bytes": 61000000}}}
{"type": "replace_cloud", "seen": "...", "delete_first": false}
{"type": "take_over_cloud", "seen": "..."}
{"type": "cloud_taken_over", "aside": "/.../before-takeover-20270112T150000Z"}
{"type": "list_unsent"}
{"type": "unsent", "items": [{"what": "tasks", "label": "Read chapter 4", "is_deleted": false, "count": 1}]}
```

The encrypted copy ([ADR 0047](decisions/0047-an-encrypted-copy-in-supabase.md)). `state` is `off`, `on`, `asks` (nothing is sent until the user
decides) or `taken` (another computer has taken over), and `why` says why for the last two: `found`, `restored`, `set_back`, `claimed` or `cloned`. `is_whole` says whether
everything arrived once, `waiting` how many changes are still to be sent, and `problem` why they can't be now. `room` is `plenty`, `filling`, `nearly_full` or `full`.

Turning it on needs the passphrase of the backups and the connection in the keychain (`supabase`), which the client saves there before it
sends `reload_credentials`. It replies at once, and the first copy follows in the background. If there's a copy already that isn't this
computer's, the state becomes `asks`. `check_cloud` downloads the whole copy, so it takes a while, and replies `error` if anything in it was
changed or is missing. What's `waiting` is no difference. `find_cloud` compares the two in counts; without `counts`, the passphrase doesn't open the one
there. `replace_cloud` writes a new copy with a new key, and is refused if what's there isn't what the user `seen` any more.

`take_over_cloud` downloads and checks the copy, and makes this computer the one that writes ([ADR 0048](decisions/0048-taking-over-on-another-computer.md)). It's refused if another computer took over since
`seen`. If the passphrase here doesn't open the copy, the client first saves the right one in the keychain as `cloud-passphrase`, and sends `reload_credentials`. `aside` is the folder with what was here
before, and `unsent` the file with what was never sent from here, if there was anything. Then the daemon starts again, as after `apply_restore`, so the connection closes.
`list_unsent` is empty except while the state is `taken`. In `get_cloud`, `set_aside` is the file from the last time.

While the state is `taken`, everything that changes something is answered with `error`, or with `rejected` during a turn.

### list_devices, set_remote, pair_device, cancel_pairing, revoke_device

```json
{"type": "set_remote", "enabled": true, "address": "https://desk.example.ts.net"}
{"type": "devices", "remote": {"enabled": true, "address": "https://desk.example.ts.net", "port": 7433, "is_listening": true,
 "devices": [{"name": "iPhone", "paired_at": "2027-01-12T15:00:00Z", "last_seen": "2027-01-12T18:00:00Z", "is_connected": true, "is_notified": true}]}}
{"type": "pair_device", "name": "iPhone"}
{"type": "pairing", "pairing": {"name": "iPhone", "code": "ABCD-EFGH", "expires_at": "2027-01-12T15:10:00Z",
 "address": "https://desk.example.ts.net", "qr": ["1110...", "..."]}}
```

In `set_remote` a missing field is left alone. `problem` says why remote access doesn't work although it's on. `pair_device`
replaces a code that was waiting, and works only while Friday listens. `qr` draws the address, not the code: a row
of `0` and `1` for each line. `revoke_device` takes the `device`'s name, and closes its connections.

### subscribe

```json
{"type": "subscribe"}
```

The daemon replies `ok`, then sends `{"type": "event", "event": {...}}` for everything
that happens, from every client, until the connection closes. A subscribed connection
accepts no further requests (it answers them with `error`); open another connection for
those.

| Event `kind` | Fields | When |
| --- | --- | --- |
| `conversation_updated` | `conversation` (a summary, as in `list_conversations`) | Created, renamed (by the user or the model), archived, or a turn saved |
| `conversation_deleted` | `conversation` (its id) | Deleted for good |
| `turn_started` | `conversation`, `text`, `source` | A client sent `chat` |
| `text_delta` | `conversation`, `text` | A piece of the text being written |
| `text` | `conversation`, `text` | A whole block of text; replaces the pieces |
| `stand_in` | `conversation`, `model`, `instead_of` | `instead_of` can't be reached, so `model` on this computer answers |
| `tool_started` | `conversation`, `name`, `input` | A tool began |
| `tool_finished` | `conversation`, `name`, `ok` | A tool ended |
| `confirm_requested` | `approval` (as in `list_approvals`) | A turn is waiting for a yes or no, from any client |
| `approval_resolved` | `approval` (its id), `conversation`, `approved`, `by` | Answered; without `approved` and `by`, the turn was stopped |
| `turn_finished` | `conversation`, `ok`, `stopped`, `error` (only for a failure) | A turn ended. Only for turns that had a `turn_started`: one that never began is news only to the client that asked for it. |
| `work_updated` | `item` (`goal` or `task`), `id`, `title`, `status` | A goal or task was saved, by anyone |
| `schedule_updated` | | An event or routine was saved |
| `plan_updated` | | A block changed, or what's proposed |
| `settings_updated` | | `friday.toml` was edited through the daemon |
| `backups_updated` | | A backup was made or couldn't be, or how they're made changed |
| `cloud_updated` | | Something about the cloud copy changed: read it again |
| `devices_updated` | | A device was paired, connected, left or lost its access, or remote access changed |
| `work_imported` | | An account's tasks were copied, and some are new or different |
| `integration_updated` | `integration` (as in `list_integrations`) | Connected, disconnected, refreshed or failing |
| `status_updated` | `state` | What `status` reports changed |
| `lagged` | `missed` | This subscriber fell behind and missed events: refetch what it shows |

Example:

```json
{"type": "event", "event": {"kind": "turn_finished", "conversation": "c69deec9-...", "ok": true, "stopped": false}}
```

### status

```json
{"type": "status"}
```

```json
{"type": "status", "state": "ready", "provider": "gemini", "model": "gemini-helium",
 "key": "keychain", "search_key": "none", "planning": {"reviewed_at": "2027-01-11T07:00:02.000Z"},
 "version": "0.1.0", "protocol": 3}
```

| Field | Meaning |
| --- | --- |
| `state` | `loading` (macOS may be asking about the key), `ready`, or `needs_setup`: everything but `chat` works |
| `model` | The model that answers now |
| `used_up` | Models that would answer first, if their requests for the day weren't used up: `[{"model": "...", "until": "..."}]`. Left out when there are none |
| `unreachable` | The usual model, if it couldn't be reached the last time. Then `provider` and `model` are those on this computer that answer instead. Otherwise left out |
| `problem` | What's missing, when `state` is `needs_setup` |
| `key` | Where the key was found: `keychain`, `environment` or `none`. Missing until loaded |
| `search_key` | The same, for the key to search the web |
| `planning` | When Friday last looked at the plan for the night (`reviewed_at`), and what has to wait (`problem`) |
| `backup` | Whether backups are made every night (`nightly`), when the last one was made (`made_at`), and why the last try didn't work (`problem`) |
| `cloud` | How the cloud copy is doing: `state`, `waiting`, `arrived_at`, `problem` and `room`, as in `get_cloud`. Left out while it's off |
| `remote` | Whether remote access is on, and the devices: as in `list_devices` |

Answers at once, even while loading.

## From a paired device

Off until the user turns it on ([ADR 0042](decisions/0042-paired-devices.md)). `fridayd` listens on `127.0.0.1` and a private
network publishes that port as the `address`, with HTTPS. Code: `crates/fridayd/src/remote.rs`, and `apps/desktop/phone/socket.ts` for the
other end.

| Request | Answer |
| --- | --- |
| `POST /pair` with `{"code": "ABCD-EFGH"}` | 200 with the cookie, or 403 with `{"problem": "wrong"}`, or `"over"` when the code doesn't work any more |
| `GET /session` | 200 with `{"device": "iPhone", "protocol": 3}`, or 401 if it isn't paired. It sends the cookie again, so that its 400 days start over |
| `GET /ws` | A WebSocket, or 401 |
| `GET /push` | `{"key": "BA8x...", "address": null}`: the key that notifications are signed with, and where this device's go now |
| `PUT /push` with `{"endpoint": "https://web.push.apple.com/...", "keys": {"p256dh": "...", "auth": "..."}}` | 200 once the first notification is on its way, or 502 with a `problem` to show ([ADR 0044](decisions/0044-notifications.md)) |
| `DELETE /push` | 200, and there are no more notifications |
| Any other `GET` | A file of the web app ([ADR 0043](decisions/0043-web-app-for-the-iphone.md)). These need no pairing, and have nothing of the user's |

Everything has to ask for exactly that address (`Host`, or 421) and come from its own pages (`Origin`, or 403).

**Lanes.** One WebSocket does the work of many connections. Each message says which one it's for, and a lane begins with its
first message. In a lane everything is as on the socket: one request at a time, and one lane for `subscribe`. The device closes
one by leaving out the `message`, or uses it again for its next request.

```json
{"lane": 1, "message": {"type": "subscribe"}}
{"lane": 2, "message": {"type": "chat", "text": "What's due?", "key": "0b1c..."}}
{"lane": 2}
```

At most 32 lanes, 256 KB for each message and 4 WebSockets for each device. The daemon pings every 20 seconds, and
gives up on a device that's silent for 60. It closes with a code of its own:

| Code | Why |
| --- | --- |
| 4001 | The device's access was taken away |
| 4002 | Remote access was turned off |
| 4003 | It sent something that isn't a message, or too much |

**What it may not do** gets `error`: `update_settings`, `init_config`, `reload_credentials`, `connect_integration`,
`preview_disconnect`, `disconnect_integration`, `choose_calendars`, `list_mail_accounts`, `choose_mail_account`, `set_plan_calendar`, and everything about backups, the
cloud copy and devices. It doesn't get the events `backups_updated`, `cloud_updated` and `devices_updated`. `status` leaves out `backup` and `remote`, and has `cloud` only
if the copy is behind or the user has to do something. The list
is in `crates/friday-core/src/permissions.rs`.

## Versioning

- Adding an optional field, a new request, a new reply or a new event kind is
  compatible: clients must ignore what they don't know.
- Removing or renaming a message or field, or changing its meaning, is incompatible:
  bump `PROTOCOL_VERSION` and update this document in the same change.

| Version | Change |
| --- | --- |
| 1 | Phase 1: `chat` with a client-chosen session name, `reset`, `status`. |
| 2 | Phase 2: stored conversations (`turn_started`, `list_conversations`, `get_conversation`, `rename_conversation`, `archive_conversation`), `subscribe` and events, `protocol` in `status`; `reset` removed. |
| 3 | Phase 3: approvals have ids and can be answered from any connection (`answer_approval` replaces `confirm`); turns outlive their client; `cancel_turn`, `text_delta`, work board, schedule, audit and settings requests; `status` has a `state`; a malformed line gets `error` instead of closing the connection. Added since: `delete_conversation`, `conversation_deleted`; in Phase 4 the integration requests, `integration_updated`, an optional `reason` on approvals and `confirm_request`, `private_provider` and `keys` in the settings, and `search_key` in `status`; in Phase 5 the requests about [the plan](#the-plan), `plan_updated`, `set_event_busy`, milestones (`parent_id` on goals) and study material (`material` on tasks), `planner` in the settings, and `planning` in `status`; `fallback_models` in the settings and `used_up` in `status`; after it, `plan_calendar` in `integration`, `place_task`, `sort_tasks` and `placed` on tasks, `list_leftovers`, `delete_leftover`, `answer_leftover`, `leftovers` and `asking` in the plan's `calendar`, `choose_calendars`, `preview_disconnect`, `disconnect_preview`, and `calendars` and `held_back` on integrations; in Phase 10 the requests about backups, `backups_updated`, and `backup` in `status`; paired devices: their requests, `devices_updated`, `remote` in `status`, `key` in `chat` and `already_started`, and `source` and `answered_by` in `list_audit`; `is_notified` on devices; `stops_plan_copy` in `disconnect_preview`; `list_mail_accounts`, `mail_accounts`, `choose_mail_account`, and `mail_account` on integrations; in Phase 11 the requests about the cloud copy, `cloud_updated`, and `cloud` in `status`; `offline_provider` and `is_here` in the settings, `stand_in`, and `unreachable` in `status`. |

## Adding a message

Add it to `ClientMessage`, and to a capability in
`crates/friday-protocol/src/capabilities.rs`: it won't compile otherwise. A capability has to
be offered by the CLI and the app ([ADR 0017](decisions/0017-cli-and-app-parity.md)).
