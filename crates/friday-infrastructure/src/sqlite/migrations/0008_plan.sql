-- Schema version 8. The plan: blocks of time for tasks, and what Friday proposed to change about
-- them (docs/decisions/0031-plans-are-proposals.md).
CREATE TABLE blocks (
    id         TEXT PRIMARY KEY,
    task_id    TEXT NOT NULL REFERENCES tasks (id) ON DELETE CASCADE,
    starts_at  TEXT NOT NULL,
    ends_at    TEXT NOT NULL,
    status     TEXT NOT NULL DEFAULT 'planned'
               CHECK (status IN ('planned', 'done', 'missed', 'skipped', 'dropped', 'removed')),
    pinned     INTEGER NOT NULL DEFAULT 0,      -- the user chose this time
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX blocks_by_start ON blocks (starts_at);

-- What the user saw and answered. At most one is open.
CREATE TABLE proposals (
    number        INTEGER PRIMARY KEY,          -- grows with time
    id            TEXT NOT NULL UNIQUE,
    revision      INTEGER NOT NULL,
    status        TEXT NOT NULL CHECK (status IN ('open', 'approved', 'declined', 'replaced', 'undone')),
    daily_minutes INTEGER,                      -- allowed for this plan only
    buffer_hours  INTEGER,
    content       TEXT NOT NULL,                -- JSON: the changes, and what doesn't fit
    needs         TEXT NOT NULL,                -- JSON array: what it answers, or left open
    created_at    TEXT NOT NULL,
    decided_at    TEXT
);
CREATE UNIQUE INDEX one_open_proposal ON proposals (status) WHERE status = 'open';
