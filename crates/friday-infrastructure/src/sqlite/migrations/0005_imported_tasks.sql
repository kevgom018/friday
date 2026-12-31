-- Schema version 5. What the system a task was imported from says about it. Those columns, the
-- title and the due date follow that system; the rest belongs to the user
-- (docs/decisions/0024-who-owns-imported-items.md).
ALTER TABLE tasks ADD COLUMN description TEXT;
ALTER TABLE tasks ADD COLUMN link TEXT;
ALTER TABLE tasks ADD COLUMN submitted INTEGER NOT NULL DEFAULT 0;  -- handed in there
ALTER TABLE tasks ADD COLUMN gone INTEGER NOT NULL DEFAULT 0;       -- no longer there
