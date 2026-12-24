-- "ёлка" and "елка" are one word to a reader and two to FTS5. The index now holds the
-- text with е; queries are folded the same way in Rust (stem::fold_yo). The tables keep
-- external content, so snippets still show the words as they were written.
--
-- Never run the FTS 'rebuild' command on these two tables: it reads the original text
-- and would bring ё back into the index.

DROP TRIGGER tasks_ai;
DROP TRIGGER tasks_au;
DROP TRIGGER tasks_ad;

CREATE TRIGGER tasks_ai AFTER INSERT ON tasks BEGIN
    INSERT INTO tasks_fts(rowid, title, description, tags)
    VALUES (new.rowid, replace(replace(new.title, 'ё', 'е'), 'Ё', 'Е'),
            replace(replace(new.description, 'ё', 'е'), 'Ё', 'Е'),
            replace(replace(new.tags, 'ё', 'е'), 'Ё', 'Е'));
END;

CREATE TRIGGER tasks_au AFTER UPDATE ON tasks BEGIN
    INSERT INTO tasks_fts(tasks_fts, rowid, title, description, tags)
    VALUES ('delete', old.rowid, replace(replace(old.title, 'ё', 'е'), 'Ё', 'Е'),
            replace(replace(old.description, 'ё', 'е'), 'Ё', 'Е'),
            replace(replace(old.tags, 'ё', 'е'), 'Ё', 'Е'));
    INSERT INTO tasks_fts(rowid, title, description, tags)
    VALUES (new.rowid, replace(replace(new.title, 'ё', 'е'), 'Ё', 'Е'),
            replace(replace(new.description, 'ё', 'е'), 'Ё', 'Е'),
            replace(replace(new.tags, 'ё', 'е'), 'Ё', 'Е'));
END;

CREATE TRIGGER tasks_ad AFTER DELETE ON tasks BEGIN
    INSERT INTO tasks_fts(tasks_fts, rowid, title, description, tags)
    VALUES ('delete', old.rowid, replace(replace(old.title, 'ё', 'е'), 'Ё', 'Е'),
            replace(replace(old.description, 'ё', 'е'), 'Ё', 'Е'),
            replace(replace(old.tags, 'ё', 'е'), 'Ё', 'Е'));
END;

INSERT INTO tasks_fts(tasks_fts) VALUES ('delete-all');
INSERT INTO tasks_fts(rowid, title, description, tags)
SELECT rowid, replace(replace(title, 'ё', 'е'), 'Ё', 'Е'),
            replace(replace(description, 'ё', 'е'), 'Ё', 'Е'),
            replace(replace(tags, 'ё', 'е'), 'Ё', 'Е') FROM tasks;

DROP TRIGGER notes_ai;
DROP TRIGGER notes_au;
DROP TRIGGER notes_ad;

CREATE TRIGGER notes_ai AFTER INSERT ON notes BEGIN
    INSERT INTO notes_fts(rowid, title, content, tags)
    VALUES (new.rowid, replace(replace(new.title, 'ё', 'е'), 'Ё', 'Е'),
            replace(replace(new.content, 'ё', 'е'), 'Ё', 'Е'),
            replace(replace(new.tags, 'ё', 'е'), 'Ё', 'Е'));
END;

CREATE TRIGGER notes_au AFTER UPDATE ON notes BEGIN
    INSERT INTO notes_fts(notes_fts, rowid, title, content, tags)
    VALUES ('delete', old.rowid, replace(replace(old.title, 'ё', 'е'), 'Ё', 'Е'),
            replace(replace(old.content, 'ё', 'е'), 'Ё', 'Е'),
            replace(replace(old.tags, 'ё', 'е'), 'Ё', 'Е'));
    INSERT INTO notes_fts(rowid, title, content, tags)
    VALUES (new.rowid, replace(replace(new.title, 'ё', 'е'), 'Ё', 'Е'),
            replace(replace(new.content, 'ё', 'е'), 'Ё', 'Е'),
            replace(replace(new.tags, 'ё', 'е'), 'Ё', 'Е'));
END;

CREATE TRIGGER notes_ad AFTER DELETE ON notes BEGIN
    INSERT INTO notes_fts(notes_fts, rowid, title, content, tags)
    VALUES ('delete', old.rowid, replace(replace(old.title, 'ё', 'е'), 'Ё', 'Е'),
            replace(replace(old.content, 'ё', 'е'), 'Ё', 'Е'),
            replace(replace(old.tags, 'ё', 'е'), 'Ё', 'Е'));
END;

INSERT INTO notes_fts(notes_fts) VALUES ('delete-all');
INSERT INTO notes_fts(rowid, title, content, tags)
SELECT rowid, replace(replace(title, 'ё', 'е'), 'Ё', 'Е'),
            replace(replace(content, 'ё', 'е'), 'Ё', 'Е'),
            replace(replace(tags, 'ё', 'е'), 'Ё', 'Е') FROM notes;

-- The stemmed index is filled by Rust, which now folds the letter too.
INSERT OR REPLACE INTO notes_stem_dirty(rowid_ref) SELECT rowid FROM notes;
