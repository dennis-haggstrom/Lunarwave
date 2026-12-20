-- The subtitle language each person gets by default (e.g. "sv").
-- NULL means subtitles start off.
ALTER TABLE users ADD COLUMN sub_lang TEXT;
