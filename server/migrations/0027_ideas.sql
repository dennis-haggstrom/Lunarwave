-- How each person wants subtitles to look, as "size,colour,behind"
-- ("large,yellow,shade"). NULL is the ordinary look.
ALTER TABLE users ADD COLUMN sub_look TEXT;

-- 1 once somebody has started an episode again that they had already seen:
-- the next one up is then the one right after it.
ALTER TABLE episode_progress ADD COLUMN again INTEGER NOT NULL DEFAULT 0;
