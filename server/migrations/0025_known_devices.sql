-- Devices each person has signed in with, and roughly from where, so that
-- the Keeper hears about a sign-in that is new (safety::tell_sign_in).
-- Kept after signing out: the same phone signing in again is not news.
CREATE TABLE known_devices (
    user_id  INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    device   TEXT NOT NULL,
    place    TEXT NOT NULL,
    first_at TEXT NOT NULL,
    PRIMARY KEY (user_id, device, place)
);
