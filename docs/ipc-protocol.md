# Daemon protocol

How clients talk to `fridayd`. This is the reference for anyone writing a client (the
desktop app in Phase 3, voice in Phase 6). Code: `crates/friday-core/src/ipc.rs`; the
server is in `crates/fridayd/src/main.rs`.

**Protocol version: 2** (`PROTOCOL_VERSION`; reported by `status`).

## Transport

- A Unix domain socket at `paths::socket_path()`: `~/Library/Application Support/friday/fridayd.sock`
  on macOS, `$XDG_RUNTIME_DIR/friday/fridayd.sock` on Linux, or
  `$FRIDAY_DATA_DIR/fridayd.sock`. Mode `0600`: only the user's account can connect.
- **Framing**: one JSON object per line (newline-delimited JSON, UTF-8). Blank lines are
  ignored.
- Every message has a `"type"` field in snake_case. Unknown fields are ignored, so
  adding an optional field is a compatible change.
- A connection carries one request at a time: send a request, read until its final
  reply, then send the next. Use separate connections for parallel work, such as one
  for chatting and one subscribed to events.

## Requests and replies

| Client sends | Daemon replies |
| --- | --- |
| `chat` | `turn_started`, then any of `text` / `tool_started` / `tool_finished` / `confirm_request`, then `done` or `error` |
| `confirm` | (only as the answer to a `confirm_request`) |
| `list_conversations` | `conversations` |
| `get_conversation` | `conversation` |
| `rename_conversation` | `ok` |
| `archive_conversation` | `ok` |
| `subscribe` | `ok`, then `event` messages until the connection closes |
| `status` | `status` |

Any request can get `error` instead: `{"type": "error", "message": "..."}`. The
connection stays open after an error.

Wherever a request takes `conversation`, it accepts the full id or any unique prefix.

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
| `source` | no | Which client this is (`cli`, `app`, `voice`); recorded on new conversations. Default `cli`. |

The daemon replies, in order:

```json
{"type": "turn_started", "conversation": "c69deec9-12be-497d-91a6-aaf48bb252d4"}
{"type": "tool_started", "name": "list_work", "input": {}}
{"type": "tool_finished", "name": "list_work", "ok": true}
{"type": "text", "text": "You have two things due: ..."}
{"type": "done", "text": "You have two things due: ..."}
```

- `turn_started` always comes first and carries the full conversation id; keep it to
  continue the conversation.
- `text` can come several times (text before and after tool calls); `done.text` is all
  of it joined with newlines.
- `error` instead of `done` means the turn failed and nothing was saved.

**Confirmation.** If a tool needs approval, the daemon sends
`{"type": "confirm_request", "tool": "save_note", "input": {"text": "..."}}` and waits.
The client must answer on the same connection with `{"type": "confirm", "approve": true}`
(or `false`) before sending anything else. If the client disconnects, the turn fails.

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

`title` is `null` until the first message is saved.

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
| `conversation_updated` | `conversation` (a summary, as in `list_conversations`) | Created, renamed, archived, or a turn saved |
| `turn_started` | `conversation`, `text`, `source` | A client sent `chat` |
| `text` | `conversation`, `text` | Friday said something |
| `tool_started` | `conversation`, `name`, `input` | A tool began |
| `tool_finished` | `conversation`, `name`, `ok` | A tool ended |
| `confirm_requested` | `conversation`, `tool`, `input` | A turn is waiting for approval from the client that started it |
| `turn_finished` | `conversation`, `ok`, `error` (only when `ok` is false) | A turn ended |
| `lagged` | `missed` | This subscriber fell behind and missed events: refetch what it shows |

Example:

```json
{"type": "event", "event": {"kind": "turn_finished", "conversation": "c69deec9-...", "ok": true}}
```

### status

```json
{"type": "status"}
```

```json
{"type": "status", "provider": "gemini", "model": "gemini-helium", "version": "0.1.0", "protocol": 2}
```

## Versioning

- Adding an optional field, a new request, a new reply or a new event kind is
  compatible: clients must ignore what they don't know.
- Removing or renaming a message or field, or changing its meaning, is incompatible:
  bump `PROTOCOL_VERSION` and update this document in the same change.

| Version | Change |
| --- | --- |
| 1 | Phase 1: `chat` with a client-chosen session name, `reset`, `status`. |
| 2 | Phase 2: stored conversations (`turn_started`, `list_conversations`, `get_conversation`, `rename_conversation`, `archive_conversation`), `subscribe` and events, `protocol` in `status`; `reset` removed. |

## Planned (Phase 3, protocol 3)

- Work-board requests for the app: list and save goals and tasks, with a
  `work_updated` event.
- Approvals from any client: a subscriber can answer a `confirm_requested` event, so
  the app can approve an action requested by voice or the CLI.
