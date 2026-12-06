-- Velda Edge Control Plane — Initial SQLite Schema

CREATE TABLE IF NOT EXISTS listeners (
    id                      TEXT PRIMARY KEY,
    address                 TEXT NOT NULL,
    transport_protocol      TEXT NOT NULL DEFAULT 'tcp',
    application_protocol    TEXT NOT NULL DEFAULT 'http',
    application_version     TEXT,
    streaming_json          TEXT NOT NULL DEFAULT '[]',
    tls_enabled             INTEGER NOT NULL DEFAULT 0,
    telemetry_sampling_json TEXT,
    protocol_config_json    TEXT NOT NULL DEFAULT '{}',
    enabled                 INTEGER NOT NULL DEFAULT 1,
    version                 INTEGER NOT NULL DEFAULT 1,
    created_at              TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at              TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE IF NOT EXISTS upstreams (
    id                   TEXT PRIMARY KEY,
    mode                 TEXT NOT NULL DEFAULT 'endpoints',
    transport_protocol   TEXT NOT NULL DEFAULT 'tcp',
    application_protocol TEXT NOT NULL DEFAULT 'http1',
    streaming_json       TEXT NOT NULL DEFAULT '[]',
    target_json          TEXT,
    resolver_json        TEXT,
    endpoints_json       TEXT NOT NULL DEFAULT '[]',
    load_balancer_json   TEXT NOT NULL DEFAULT '{"algorithm":"round_robin"}',
    timeouts_json        TEXT NOT NULL DEFAULT '{"connect_ms":500,"idle_ms":30000}',
    health_check_json    TEXT,
    tls_json             TEXT,
    pool_json            TEXT,
    buffer_json          TEXT,
    enabled              INTEGER NOT NULL DEFAULT 1,
    version              INTEGER NOT NULL DEFAULT 1,
    created_at           TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at           TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE IF NOT EXISTS tls_profiles (
    id            TEXT PRIMARY KEY,
    sni_json      TEXT NOT NULL DEFAULT '[]',
    cert_pem      TEXT NOT NULL,
    key_pem       TEXT NOT NULL,
    client_ca_pem TEXT,
    versions_json TEXT NOT NULL DEFAULT '["tls1.3"]',
    alpn_json     TEXT NOT NULL DEFAULT '["h2","http/1.1"]',
    enabled       INTEGER NOT NULL DEFAULT 1,
    version       INTEGER NOT NULL DEFAULT 1,
    created_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE IF NOT EXISTS etps (
    id            TEXT PRIMARY KEY,
    kind          TEXT NOT NULL,
    security      TEXT NOT NULL DEFAULT 'plain',
    pool_json     TEXT NOT NULL DEFAULT '{}',
    tls_json      TEXT,
    settings_json TEXT NOT NULL DEFAULT '{}',
    enabled       INTEGER NOT NULL DEFAULT 1,
    version       INTEGER NOT NULL DEFAULT 1,
    created_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE IF NOT EXISTS plugins (
    id          TEXT PRIMARY KEY,
    kind        TEXT NOT NULL,
    phase       TEXT NOT NULL,
    config_json TEXT NOT NULL DEFAULT '{}',
    enabled     INTEGER NOT NULL DEFAULT 1,
    version     INTEGER NOT NULL DEFAULT 1,
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX IF NOT EXISTS idx_plugins_kind ON plugins (kind);
CREATE INDEX IF NOT EXISTS idx_plugins_phase ON plugins (phase);

CREATE TABLE IF NOT EXISTS routes (
    id                    TEXT PRIMARY KEY,
    kind                  TEXT NOT NULL DEFAULT 'l7',
    listener_id           TEXT NOT NULL,
    upstream_id           TEXT NOT NULL,
    match_json            TEXT NOT NULL DEFAULT '{}',
    timeouts_json         TEXT NOT NULL DEFAULT '{}',
    session_affinity_json TEXT,
    plugins_json          TEXT NOT NULL DEFAULT '{}',
    enabled               INTEGER NOT NULL DEFAULT 1,
    version               INTEGER NOT NULL DEFAULT 1,
    created_at            TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at            TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX IF NOT EXISTS idx_routes_listener ON routes (listener_id);
CREATE INDEX IF NOT EXISTS idx_routes_upstream ON routes (upstream_id);

CREATE TABLE IF NOT EXISTS releases (
    revision      INTEGER PRIMARY KEY,
    config_hash   TEXT NOT NULL,
    manifest_json TEXT NOT NULL,
    domains_json  TEXT NOT NULL,
    bundle_json   BLOB NOT NULL,
    zstd_payload  BLOB NOT NULL,
    gzip_payload  BLOB NOT NULL,
    summary       TEXT NOT NULL DEFAULT '',
    source_pr_id  TEXT,
    created_by    TEXT NOT NULL DEFAULT 'system',
    is_active     INTEGER NOT NULL DEFAULT 0,
    created_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX IF NOT EXISTS idx_releases_active ON releases (is_active);

CREATE TABLE IF NOT EXISTS users (
    id                   TEXT PRIMARY KEY,
    username             TEXT NOT NULL UNIQUE,
    password_hash        TEXT NOT NULL,
    role                 TEXT NOT NULL DEFAULT 'viewer',
    enabled              INTEGER NOT NULL DEFAULT 1,
    must_change_password INTEGER NOT NULL DEFAULT 0,
    created_at           TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at           TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE IF NOT EXISTS sessions (
    token_hash TEXT PRIMARY KEY,
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    expires_at TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX IF NOT EXISTS idx_sessions_user ON sessions (user_id);
CREATE INDEX IF NOT EXISTS idx_sessions_expires ON sessions (expires_at);

CREATE TABLE IF NOT EXISTS roles (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL UNIQUE,
    description TEXT NOT NULL DEFAULT '',
    is_system   INTEGER NOT NULL DEFAULT 0,
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE IF NOT EXISTS role_permissions (
    role_id    TEXT NOT NULL REFERENCES roles(id) ON DELETE CASCADE,
    permission TEXT NOT NULL,
    PRIMARY KEY (role_id, permission)
);

CREATE TABLE IF NOT EXISTS user_roles (
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    role_id TEXT NOT NULL REFERENCES roles(id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, role_id)
);

CREATE TABLE IF NOT EXISTS change_commits (
    id            TEXT PRIMARY KEY,
    author_id     TEXT NOT NULL,
    author_name   TEXT NOT NULL,
    base_revision INTEGER NOT NULL DEFAULT 0,
    mode          TEXT NOT NULL DEFAULT 'merge',
    message       TEXT NOT NULL,
    payload_json  TEXT NOT NULL,
    payload_hash  TEXT NOT NULL,
    summary       TEXT NOT NULL DEFAULT '',
    created_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX IF NOT EXISTS idx_change_commits_author ON change_commits (author_id, created_at DESC);

CREATE TABLE IF NOT EXISTS change_requests (
    id               TEXT PRIMARY KEY,
    kind             TEXT NOT NULL DEFAULT 'draft_release',
    title            TEXT NOT NULL,
    description      TEXT NOT NULL DEFAULT '',
    status           TEXT NOT NULL DEFAULT 'open',
    mode             TEXT NOT NULL DEFAULT 'replace',
    base_revision    INTEGER NOT NULL DEFAULT 0,
    commit_ids_json  TEXT NOT NULL DEFAULT '[]',
    payload_json     TEXT NOT NULL DEFAULT '{}',
    payload_hash     TEXT NOT NULL DEFAULT '',
    diff_json        TEXT NOT NULL DEFAULT '{}',
    summary          TEXT NOT NULL DEFAULT '',
    author_id        TEXT NOT NULL,
    author_name      TEXT NOT NULL,
    reviewer_id      TEXT,
    reviewer_name    TEXT,
    review_comment   TEXT NOT NULL DEFAULT '',
    applied_revision INTEGER,
    created_at       TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at       TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    reviewed_at      TEXT,
    merged_at        TEXT
);
CREATE INDEX IF NOT EXISTS idx_change_requests_status ON change_requests (status, created_at DESC);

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

CREATE TABLE IF NOT EXISTS obs_connections (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    signal      TEXT NOT NULL,
    provider    TEXT NOT NULL,
    endpoint    TEXT NOT NULL,
    auth_json   TEXT NOT NULL DEFAULT '{}',
    tls_json    TEXT NOT NULL DEFAULT '{}',
    is_default  INTEGER NOT NULL DEFAULT 0,
    enabled     INTEGER NOT NULL DEFAULT 1,
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX IF NOT EXISTS idx_obs_connections_signal ON obs_connections (signal);
