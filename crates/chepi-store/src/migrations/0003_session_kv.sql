-- 0003: the session key-value store (v1.5 §6 session.rs): the backend the
-- strands `Storage` trait persists conversation snapshots into. Keys are
-- opaque strings (the session namespace's full path); values are raw
-- bytes, written by the SDK.

CREATE TABLE session_kv (
    key        TEXT PRIMARY KEY,
    value      BLOB NOT NULL,
    updated_at INTEGER NOT NULL
);
