-- A sign-in on a shared device that someone else took over: it does nothing
-- until its person's PIN is typed there. (From this version on, sign-ins are
-- also kept as hashes; see auth::scramble_sign_ins.)
ALTER TABLE sessions ADD COLUMN locked INTEGER NOT NULL DEFAULT 0;
