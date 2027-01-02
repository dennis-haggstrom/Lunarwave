-- The seasons picked for a show, as "1,2". NULL: all of it (and films).
ALTER TABLE requests ADD COLUMN seasons TEXT;
-- How many episodes of those seasons were here when they were asked for:
-- the request has arrived once there are more.
ALTER TABLE requests ADD COLUMN seasons_had INTEGER NOT NULL DEFAULT 0;
