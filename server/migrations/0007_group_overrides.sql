-- The Keeper's corrections per provider group: its country, whether it is
-- PPV, or hidden for everyone. NULL = use what was worked out.
CREATE TABLE tv_group_overrides (
    group_name TEXT PRIMARY KEY,
    country    TEXT,
    ppv        INTEGER,
    hidden     INTEGER NOT NULL DEFAULT 0
);

-- Start everyone again on the default countries (Sweden): the first
-- version kept choices that still showed other countries.
DELETE FROM tv_countries;
