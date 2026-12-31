-- Schema version 6. What the calendar an event was imported from says about it. Those columns, the
-- title, the times and the place follow that calendar; notes and status belong to the user
-- (docs/decisions/0024-who-owns-imported-items.md).
ALTER TABLE events ADD COLUMN description TEXT;
ALTER TABLE events ADD COLUMN link TEXT;
ALTER TABLE events ADD COLUMN gone INTEGER NOT NULL DEFAULT 0;  -- cancelled or removed there
