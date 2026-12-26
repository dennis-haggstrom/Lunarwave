-- How each person wants subtitles to look, as "size,colour,behind"
-- ("large,yellow,shade"). NULL is the ordinary look.
ALTER TABLE users ADD COLUMN sub_look TEXT;
