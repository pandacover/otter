CREATE TABLE projects (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    cwd TEXT NOT NULL UNIQUE,
    scratch INTEGER NOT NULL DEFAULT 0,
    pinned INTEGER NOT NULL DEFAULT 0,
    updated INTEGER NOT NULL
) STRICT;

CREATE TABLE threads (
    id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT NOT NULL REFERENCES projects(id),
    title TEXT NOT NULL,
    cwd TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'idle',
    native_id TEXT UNIQUE,
    model TEXT,
    effort TEXT,
    parent_id TEXT REFERENCES threads(id) ON DELETE SET NULL,
    read_only INTEGER NOT NULL DEFAULT 0,
    inherited_read_only INTEGER NOT NULL DEFAULT 0,
    pinned INTEGER NOT NULL DEFAULT 0,
    archived INTEGER NOT NULL DEFAULT 0,
    updated INTEGER NOT NULL,
    draft TEXT NOT NULL DEFAULT '',
    revision INTEGER NOT NULL DEFAULT 0,
    attachments TEXT NOT NULL DEFAULT '[]' CHECK (json_type(attachments)='array'),
    extra TEXT NOT NULL DEFAULT '{}' CHECK (json_type(extra)='object')
) STRICT;
CREATE INDEX recent ON threads(project_id, updated DESC);
CREATE INDEX children ON threads(parent_id);
CREATE TABLE selection (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    active_id TEXT REFERENCES threads(id) ON DELETE SET NULL
) STRICT;
INSERT INTO selection(singleton) VALUES(1);

CREATE TABLE stashes (
    id TEXT PRIMARY KEY NOT NULL,
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    text TEXT NOT NULL,
    attachments TEXT NOT NULL CHECK (json_type(attachments)='array'),
    created INTEGER NOT NULL
) STRICT;
CREATE INDEX saved ON stashes(thread_id, created DESC);

CREATE TABLE messages (
    rowid INTEGER PRIMARY KEY,
    id TEXT NOT NULL UNIQUE,
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    role TEXT NOT NULL,
    text TEXT NOT NULL,
    extra TEXT NOT NULL CHECK (json_type(extra)='object'),
    UNIQUE(thread_id, seq)
) STRICT;

-- Index only text. SQLite's implicit rowid would change under VACUUM, so use
-- an explicit stable row number for external-content FTS.
CREATE VIRTUAL TABLE message_index USING fts5(
    text, content='messages', content_rowid='rowid', tokenize='unicode61'
);
CREATE TRIGGER message_delete AFTER DELETE ON messages BEGIN
    INSERT INTO message_index(message_index,rowid,text) VALUES('delete',old.rowid,old.text);
END;
CREATE TRIGGER message_update AFTER UPDATE OF text ON messages
WHEN old.text IS NOT new.text BEGIN
    INSERT INTO message_index(message_index,rowid,text) VALUES('delete',old.rowid,old.text);
    INSERT INTO message_index(rowid,text) VALUES(new.rowid,new.text);
END;
PRAGMA user_version=1;
