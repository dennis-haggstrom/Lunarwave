-- Which refresh last saw a channel, so a refresh can write in small
-- batches (other writes, like signing in, never wait long).
ALTER TABLE channels ADD COLUMN seen_at TEXT;
