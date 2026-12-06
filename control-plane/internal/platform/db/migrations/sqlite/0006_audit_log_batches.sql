CREATE TABLE IF NOT EXISTS audit_log_batches (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    min_ts       INTEGER NOT NULL,
    max_ts       INTEGER NOT NULL,
    event_count  INTEGER NOT NULL,
    actors       TEXT NOT NULL DEFAULT '',
    methods_mask INTEGER NOT NULL DEFAULT 0,
    codec        INTEGER NOT NULL DEFAULT 1,
    payload      BLOB NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_audit_log_batches_max_ts ON audit_log_batches (max_ts DESC);
