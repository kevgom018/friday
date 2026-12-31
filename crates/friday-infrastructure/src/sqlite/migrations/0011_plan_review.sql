-- Schema version 11. What Friday remembers from looking at the plan by herself
-- (docs/decisions/0034-planning-again.md). One row.
CREATE TABLE plan_review (
    only        INTEGER PRIMARY KEY CHECK (only = 1),
    night       TEXT,                           -- the last one, as a local date
    reviewed_at TEXT,
    calls       INTEGER NOT NULL DEFAULT 0,     -- to the model, since that night
    problem     TEXT                            -- why the last try didn't work out
);
INSERT INTO plan_review (only) VALUES (1);

-- The exams and assignments that she looked at, so she suggests something for each only once.
CREATE TABLE plan_known (item TEXT PRIMARY KEY) WITHOUT ROWID;  -- 'event <id>' or 'task <id>'
