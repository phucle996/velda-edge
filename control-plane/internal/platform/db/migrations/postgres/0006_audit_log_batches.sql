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
