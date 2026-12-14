-- Velda Edge Control Plane — Observability Alerts (PostgreSQL)

CREATE TABLE IF NOT EXISTS obs_alert_channels (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    kind        TEXT NOT NULL,
    config_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    secrets_enc TEXT NOT NULL DEFAULT '',
    enabled     BOOLEAN NOT NULL DEFAULT TRUE,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS obs_alert_rules (
    id                TEXT PRIMARY KEY,
    name              TEXT NOT NULL,
    description       TEXT NOT NULL DEFAULT '',
    builtin           BOOLEAN NOT NULL DEFAULT FALSE,
    source            TEXT NOT NULL,
    connection_id     TEXT NOT NULL DEFAULT '',
    query             TEXT NOT NULL DEFAULT '',
    operator          TEXT NOT NULL DEFAULT 'gt',
    threshold         DOUBLE PRECISION NOT NULL DEFAULT 0,
    eval_interval_sec INTEGER NOT NULL DEFAULT 60,
    for_duration_sec  INTEGER NOT NULL DEFAULT 60,
    cooldown_sec      INTEGER NOT NULL DEFAULT 300,
    severity          TEXT NOT NULL DEFAULT 'warning',
    channel_ids_json  JSONB NOT NULL DEFAULT '[]'::jsonb,
    enabled           BOOLEAN NOT NULL DEFAULT TRUE,
    state             TEXT NOT NULL DEFAULT 'ok',
    pending_since     TIMESTAMPTZ NULL,
    last_eval_at      TIMESTAMPTZ NULL,
    last_fired_at     TIMESTAMPTZ NULL,
    silenced_until    TIMESTAMPTZ NULL,
    last_value        DOUBLE PRECISION NULL,
    last_detail       TEXT NOT NULL DEFAULT '',
    last_error        TEXT NOT NULL DEFAULT '',
    created_at        TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at        TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_obs_alert_rules_state ON obs_alert_rules (state);

CREATE TABLE IF NOT EXISTS obs_alert_events (
    id              BIGSERIAL PRIMARY KEY,
    rule_id         TEXT NOT NULL,
    rule_name       TEXT NOT NULL,
    severity        TEXT NOT NULL,
    event_type      TEXT NOT NULL,
    value           DOUBLE PRECISION NULL,
    summary         TEXT NOT NULL DEFAULT '',
    deliveries_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_obs_alert_events_created ON obs_alert_events (created_at DESC);
CREATE INDEX IF NOT EXISTS idx_obs_alert_events_rule ON obs_alert_events (rule_id, id DESC);
