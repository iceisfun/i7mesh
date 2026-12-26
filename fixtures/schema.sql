PRAGMA application_id = 0x49374D48; -- I7MH
PRAGMA user_version = 1;
PRAGMA foreign_keys = ON;
CREATE TABLE objects (
    digest TEXT PRIMARY KEY CHECK(length(digest)=64),
    kind TEXT NOT NULL, 
    codec TEXT NOT NULL CHECK(codec='raw'),
    nbytes INTEGER NOT NULL CHECK(nbytes>=0),
    data BLOB NOT NULL CHECK(length(data)=nbytes)
) STRICT, WITHOUT ROWID;
CREATE TABLE header (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    document_id TEXT NOT NULL,
    root TEXT NOT NULL REFERENCES objects(digest)
) STRICT;
