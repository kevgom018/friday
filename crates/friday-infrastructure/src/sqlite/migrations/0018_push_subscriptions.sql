-- Schema version 18. Where to send a device's notifications (docs/decisions/0044-notifications.md).
CREATE TABLE push_subscriptions (
    device_id TEXT PRIMARY KEY REFERENCES devices (id) ON DELETE CASCADE,
    address   TEXT NOT NULL UNIQUE,     -- at the push service; useless without Friday's key
    key       TEXT NOT NULL,            -- the device's public key, to encrypt for it
    secret    TEXT NOT NULL             -- known to the device and Friday, not to the push service
);
