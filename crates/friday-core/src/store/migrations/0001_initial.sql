-- Schema version 1. Never edit a migration once it has shipped: add a new file instead
-- (see docs/data-model.md). Timestamps are RFC 3339 UTC strings unless a column says
-- otherwise; ids are random UUIDs (v4) stored as text.

-- A conversation with Friday, from any client (CLI, desktop app, voice).
CREATE TABLE conversations (
    id            TEXT PRIMARY KEY,
    title         TEXT,
    source        TEXT NOT NULL,                -- cli | app | voice | ...
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL,
    archived      INTEGER NOT NULL DEFAULT 0,
    -- Messages with seq below this are kept for the transcript but no longer sent to
    -- the model (see docs/decisions/0007-restart-context-instead-of-trimming.md).
    context_start INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX conversations_by_update ON conversations (archived, updated_at DESC);

-- Every message of a conversation, in order, in the provider-neutral shape of
-- friday_core::llm::Message (role plus a JSON array of content blocks).
CREATE TABLE messages (
    conversation_id TEXT NOT NULL REFERENCES conversations (id) ON DELETE CASCADE,
    seq             INTEGER NOT NULL,
    role            TEXT NOT NULL CHECK (role IN ('user', 'assistant')),
    content         TEXT NOT NULL,
    provider        TEXT,                       -- the provider that wrote an assistant message
    created_at      TEXT NOT NULL,
    PRIMARY KEY (conversation_id, seq)
);

-- Something the user wants to achieve, such as "pass Calculus II".
CREATE TABLE goals (
    id          TEXT PRIMARY KEY,
    title       TEXT NOT NULL,
    notes       TEXT,
    status      TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'paused', 'done', 'dropped')),
    priority    INTEGER NOT NULL DEFAULT 2 CHECK (priority BETWEEN 1 AND 3),   -- 1 high, 3 low
    target_date TEXT,                                                          -- local date, YYYY-MM-DD
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);

-- A concrete piece of work, optionally toward a goal.
CREATE TABLE tasks (
    id               TEXT PRIMARY KEY,
    title            TEXT NOT NULL,
    notes            TEXT,
    status           TEXT NOT NULL DEFAULT 'todo'
                     CHECK (status IN ('todo', 'in_progress', 'paused', 'done', 'dropped')),
    priority         INTEGER NOT NULL DEFAULT 2 CHECK (priority BETWEEN 1 AND 3),
    due              TEXT,              -- local time: YYYY-MM-DD or YYYY-MM-DDTHH:MM
    estimate_minutes INTEGER CHECK (estimate_minutes > 0),
    goal_id          TEXT REFERENCES goals (id) ON DELETE SET NULL,
    source           TEXT NOT NULL DEFAULT 'user',   -- user | friday | moodle | ...
    external_id      TEXT,                           -- the item's id in its source system
    created_at       TEXT NOT NULL,
    updated_at       TEXT NOT NULL,
    UNIQUE (source, external_id)
);
CREATE INDEX tasks_by_status ON tasks (status, due);

-- Something at a fixed time: a class session, an exam, an appointment.
CREATE TABLE events (
    id          TEXT PRIMARY KEY,
    title       TEXT NOT NULL,
    starts_at   TEXT NOT NULL,                  -- UTC instant
    ends_at     TEXT NOT NULL,                  -- UTC instant, after starts_at
    all_day     INTEGER NOT NULL DEFAULT 0,
    location    TEXT,
    notes       TEXT,
    status      TEXT NOT NULL DEFAULT 'confirmed' CHECK (status IN ('confirmed', 'cancelled')),
    source      TEXT NOT NULL DEFAULT 'user',   -- user | google | outlook | moodle | ...
    external_id TEXT,
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    UNIQUE (source, external_id)
);
CREATE INDEX events_by_start ON events (starts_at);

-- A weekly habit or commitment the planner must respect: sleep, classes, gym.
CREATE TABLE routines (
    id         TEXT PRIMARY KEY,
    title      TEXT NOT NULL,
    kind       TEXT NOT NULL DEFAULT 'other'
               CHECK (kind IN ('sleep', 'class', 'work', 'exercise', 'meal', 'study', 'other')),
    days       TEXT NOT NULL,                   -- comma-separated: mon,tue,wed,thu,fri,sat,sun
    start_time TEXT NOT NULL,                   -- local HH:MM
    end_time   TEXT NOT NULL,                   -- local HH:MM; earlier than start = ends next day
    active     INTEGER NOT NULL DEFAULT 1,
    notes      TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

-- What Friday did: every tool call, with its input and outcome.
CREATE TABLE audit_log (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    at              TEXT NOT NULL,
    conversation_id TEXT REFERENCES conversations (id) ON DELETE SET NULL,
    tool            TEXT NOT NULL,
    input           TEXT NOT NULL,              -- JSON
    outcome         TEXT NOT NULL CHECK (outcome IN ('ok', 'error', 'declined', 'unknown_tool')),
    detail          TEXT                        -- error message or the start of the output
);
CREATE INDEX audit_by_time ON audit_log (at DESC);
