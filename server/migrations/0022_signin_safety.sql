-- Signed-in devices: a public id (the token itself never leaves the
-- server again), when and where each was last used.
ALTER TABLE sessions ADD COLUMN public_id TEXT;
ALTER TABLE sessions ADD COLUMN last_seen TEXT;
ALTER TABLE sessions ADD COLUMN last_ip TEXT;
UPDATE sessions SET public_id = lower(hex(randomblob(12)));
CREATE UNIQUE INDEX sessions_public_id ON sessions(public_id);

-- Two-step sign-in (TOTP, RFC 6238). totp_pending is a key being set up;
-- totp_last is the last time step used, so a code works only once.
ALTER TABLE users ADD COLUMN totp_key TEXT;
ALTER TABLE users ADD COLUMN totp_pending TEXT;
ALTER TABLE users ADD COLUMN totp_last INTEGER NOT NULL DEFAULT 0;

-- One-time codes for when the phone is lost (SHA-256; the codes are random).
CREATE TABLE recovery_codes (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    hash    TEXT NOT NULL,
    used_at TEXT,
    PRIMARY KEY (user_id, hash)
);
