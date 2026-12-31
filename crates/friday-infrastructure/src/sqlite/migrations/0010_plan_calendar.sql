-- Schema version 10. The plan's copy in a calendar of the user's
-- (docs/decisions/0033-the-plan-in-google-calendar.md). One row while it's on, and none otherwise.
CREATE TABLE plan_calendar (
    only        INTEGER PRIMARY KEY CHECK (only = 1),
    calendar_id TEXT NOT NULL,                  -- Friday writes nowhere else
    problem     TEXT,                           -- why the last try failed
    synced_at   TEXT
);

CREATE TABLE block_copies (
    block_id    TEXT PRIMARY KEY REFERENCES blocks (id) ON DELETE CASCADE,
    entry_id    TEXT,                           -- the event's id; missing until Google confirmed it
    status      TEXT NOT NULL CHECK (status IN ('planned', 'retired', 'deleted')),
    starts_at   TEXT NOT NULL,                  -- when it is there, as far as Friday knows
    ends_at     TEXT NOT NULL,
    writing     TEXT,                           -- JSON [start, end]: begun, and not confirmed yet
    tried_at    TEXT NOT NULL
);
