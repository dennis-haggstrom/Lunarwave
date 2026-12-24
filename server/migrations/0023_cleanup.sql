-- Clean-up suggestions: films the Keeper chose to keep aren't suggested again.
CREATE TABLE cleanup_keep (
    movie_id INTEGER PRIMARY KEY REFERENCES movies(id) ON DELETE CASCADE,
    kept_at  TEXT NOT NULL
);

-- SQLite gives the id of the newest row out again once that row is removed.
-- What people saved for a removed film or show must not end up on the next
-- one, so it goes with it. Watch time stays (hours watched still count), but
-- under a negative id that nothing else gets.
CREATE TRIGGER movies_gone AFTER DELETE ON movies BEGIN
    DELETE FROM my_list WHERE kind = 'movie' AND item_id = OLD.id;
    DELETE FROM ratings WHERE kind = 'movie' AND item_id = OLD.id;
    UPDATE OR REPLACE watch_time SET item_id = -OLD.id WHERE kind = 'movie' AND item_id = OLD.id;
END;
CREATE TRIGGER shows_gone AFTER DELETE ON shows BEGIN
    DELETE FROM my_list WHERE kind = 'show' AND item_id = OLD.id;
    DELETE FROM ratings WHERE kind = 'show' AND item_id = OLD.id;
    DELETE FROM follows WHERE show_id = OLD.id;
END;
CREATE TRIGGER episodes_gone AFTER DELETE ON episodes BEGIN
    UPDATE OR REPLACE watch_time SET item_id = -OLD.id WHERE kind = 'episode' AND item_id = OLD.id;
END;

-- The same for what was removed before this version.
DELETE FROM my_list WHERE kind = 'movie' AND item_id NOT IN (SELECT id FROM movies);
DELETE FROM my_list WHERE kind = 'show' AND item_id NOT IN (SELECT id FROM shows);
DELETE FROM ratings WHERE kind = 'movie' AND item_id NOT IN (SELECT id FROM movies);
DELETE FROM ratings WHERE kind = 'show' AND item_id NOT IN (SELECT id FROM shows);
DELETE FROM follows WHERE show_id NOT IN (SELECT id FROM shows);
UPDATE OR REPLACE watch_time SET item_id = -item_id WHERE kind = 'movie' AND item_id > 0 AND item_id NOT IN (SELECT id FROM movies);
UPDATE OR REPLACE watch_time SET item_id = -item_id WHERE kind = 'episode' AND item_id > 0 AND item_id NOT IN (SELECT id FROM episodes);
