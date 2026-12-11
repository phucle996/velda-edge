CREATE TABLE IF NOT EXISTS audit_logs (
    id          BIGSERIAL PRIMARY KEY,
    request_id  TEXT NOT NULL DEFAULT '',
    actor_id    TEXT NOT NULL DEFAULT '',
    actor_name  TEXT NOT NULL DEFAULT '',
    method      TEXT NOT NULL,
    path        TEXT NOT NULL,
    status_code INT NOT NULL,
    remote_ip   TEXT NOT NULL DEFAULT '',
    duration_ms BIGINT NOT NULL DEFAULT 0,
    detail      TEXT NOT NULL DEFAULT '',
    created_at  TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_audit_logs_created ON audit_logs (created_at DESC);

CREATE TABLE IF NOT EXISTS audit_log_batches (
    id           BIGSERIAL PRIMARY KEY,
    min_ts       BIGINT NOT NULL,
    max_ts       BIGINT NOT NULL,
    event_count  INT NOT NULL,
    actors       TEXT NOT NULL DEFAULT '',
    methods_mask SMALLINT NOT NULL DEFAULT 0,
    codec        SMALLINT NOT NULL DEFAULT 1,
    payload      BYTEA NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_audit_log_batches_max_ts ON audit_log_batches (max_ts DESC);
