CREATE TABLE IF NOT EXISTS audit_logs (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    request_id  TEXT NOT NULL DEFAULT '',
    actor_id    TEXT NOT NULL DEFAULT '',
    actor_name  TEXT NOT NULL DEFAULT '',
    method      TEXT NOT NULL,
    path        TEXT NOT NULL,
    status_code INTEGER NOT NULL,
    remote_ip   TEXT NOT NULL DEFAULT '',
    duration_ms INTEGER NOT NULL DEFAULT 0,
    detail      TEXT NOT NULL DEFAULT '',
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX IF NOT EXISTS idx_audit_logs_created ON audit_logs (created_at DESC);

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
