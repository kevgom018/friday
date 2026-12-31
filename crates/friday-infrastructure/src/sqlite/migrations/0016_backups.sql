-- Schema version 16. How the last backup went (docs/decisions/0041-encrypted-backups.md). One row.
CREATE TABLE backup_state (
    only    INTEGER PRIMARY KEY CHECK (only = 1),
    night   TEXT,                               -- the last one with a backup, as a local date
    made_at TEXT,
    problem TEXT                                -- why the last try didn't work out
);
INSERT INTO backup_state (only) VALUES (1);
