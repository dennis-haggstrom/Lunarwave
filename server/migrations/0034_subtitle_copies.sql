-- 1: not the original, but the converted film as it was before its subtitles
-- were put in. Its picture and sound are the same as the new version's.
ALTER TABLE originals ADD COLUMN copy INTEGER NOT NULL DEFAULT 0;
