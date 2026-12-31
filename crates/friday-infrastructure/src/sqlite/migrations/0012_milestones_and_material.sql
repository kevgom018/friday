-- Schema version 12. Goals on the way to another goal, and pages to consult for a task
-- (docs/decisions/0035-milestones-and-material.md).
ALTER TABLE goals ADD COLUMN parent_id TEXT REFERENCES goals (id) ON DELETE SET NULL; -- a milestone of it
ALTER TABLE tasks ADD COLUMN material TEXT NOT NULL DEFAULT '[]';                     -- JSON array
