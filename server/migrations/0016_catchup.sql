-- Live TV catch-up: how many days back the provider keeps this channel
-- (0 = none), from the playlist or Xtream's channel list.
ALTER TABLE channels ADD COLUMN archive_days INTEGER NOT NULL DEFAULT 0;
