-- Schema version 9. Tasks that Friday suggests for a goal or an exam, and records that remember whose
-- private content they may hold (docs/decisions/0032-records-stay-private.md).
ALTER TABLE tasks ADD COLUMN event_id TEXT REFERENCES events (id) ON DELETE SET NULL; -- prepares for it
ALTER TABLE proposals ADD COLUMN suggestions TEXT NOT NULL DEFAULT '[]';              -- JSON array
-- Names of accounts, such as `gmail, moodle`, as in conversations.private_sources.
ALTER TABLE goals ADD COLUMN private_sources TEXT NOT NULL DEFAULT '';
ALTER TABLE tasks ADD COLUMN private_sources TEXT NOT NULL DEFAULT '';
ALTER TABLE events ADD COLUMN private_sources TEXT NOT NULL DEFAULT '';
ALTER TABLE routines ADD COLUMN private_sources TEXT NOT NULL DEFAULT '';
