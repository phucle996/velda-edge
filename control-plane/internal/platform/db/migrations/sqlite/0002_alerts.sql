-- Velda Edge Control Plane — Observability Alerts (SQLite)

CREATE TABLE IF NOT EXISTS obs_alert_channels (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    kind        TEXT NOT NULL,
    config_json TEXT NOT NULL DEFAULT '{}',
    secrets_enc TEXT NOT NULL DEFAULT '',
    enabled     INTEGER NOT NULL DEFAULT 1,
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE IF NOT EXISTS obs_alert_rules (
    id                TEXT PRIMARY KEY,
    name              TEXT NOT NULL,
    description       TEXT NOT NULL DEFAULT '',
    builtin           INTEGER NOT NULL DEFAULT 0,
    source            TEXT NOT NULL,
    connection_id     TEXT NOT NULL DEFAULT '',
    query             TEXT NOT NULL DEFAULT '',
    operator          TEXT NOT NULL DEFAULT 'gt',
    threshold         REAL NOT NULL DEFAULT 0,
    eval_interval_sec INTEGER NOT NULL DEFAULT 60,
    for_duration_sec  INTEGER NOT NULL DEFAULT 60,
    cooldown_sec      INTEGER NOT NULL DEFAULT 300,
    severity          TEXT NOT NULL DEFAULT 'warning',
    channel_ids_json  TEXT NOT NULL DEFAULT '[]',
    enabled           INTEGER NOT NULL DEFAULT 1,
    state             TEXT NOT NULL DEFAULT 'ok',
    pending_since     TEXT NULL,
    last_eval_at      TEXT NULL,
    last_fired_at     TEXT NULL,
    silenced_until    TEXT NULL,
    last_value        REAL NULL,
    last_detail       TEXT NOT NULL DEFAULT '',
    last_error        TEXT NOT NULL DEFAULT '',
    created_at        TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at        TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX IF NOT EXISTS idx_obs_alert_rules_state ON obs_alert_rules (state);

CREATE TABLE IF NOT EXISTS obs_alert_events (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    rule_id         TEXT NOT NULL,
    rule_name       TEXT NOT NULL,
    severity        TEXT NOT NULL,
    event_type      TEXT NOT NULL,
    value           REAL NULL,
    summary         TEXT NOT NULL DEFAULT '',
    deliveries_json TEXT NOT NULL DEFAULT '[]',
    created_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX IF NOT EXISTS idx_obs_alert_events_created ON obs_alert_events (created_at DESC);
CREATE INDEX IF NOT EXISTS idx_obs_alert_events_rule ON obs_alert_events (rule_id, id DESC);
