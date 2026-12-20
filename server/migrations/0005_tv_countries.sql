-- Each channel's country (worked out from its group and name), and the
-- countries each person wants to see. No rows for a person = all.
ALTER TABLE channels ADD COLUMN country TEXT;
CREATE TABLE tv_countries (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    country TEXT NOT NULL,
    PRIMARY KEY (user_id, country)
);
