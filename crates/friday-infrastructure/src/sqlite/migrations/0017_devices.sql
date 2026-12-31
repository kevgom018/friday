-- Schema version 17. Paired devices, and who asked for and approved what's in the audit log
-- (docs/decisions/0042-paired-devices.md).
CREATE TABLE devices (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL UNIQUE COLLATE NOCASE,
    token_hash TEXT NOT NULL UNIQUE,            -- SHA-256 of a random token, which only the device has
    paired_at  TEXT NOT NULL,
    last_seen  TEXT NOT NULL
);

-- Missing for what's from before this, and for what nobody asked for.
ALTER TABLE audit_log ADD COLUMN source TEXT;
ALTER TABLE audit_log ADD COLUMN answered_by TEXT;
