-- Schema version 7. Whether an event takes up the user's time. The planner works around those
-- that do.
ALTER TABLE events ADD COLUMN shown_as TEXT NOT NULL DEFAULT 'busy'   -- how its calendar marks it
    CHECK (shown_as IN ('busy', 'free'));
ALTER TABLE events ADD COLUMN availability TEXT                       -- the user's own answer
    CHECK (availability IN ('busy', 'free'));
