-- Velda Edge Control Plane — Initial PostgreSQL Schema

CREATE TABLE IF NOT EXISTS listeners (
    id                      TEXT PRIMARY KEY,
    address                 TEXT NOT NULL,
    transport_protocol      TEXT NOT NULL DEFAULT 'tcp',
    application_protocol    TEXT NOT NULL DEFAULT 'http',
    application_version     TEXT,
    streaming_json          JSONB NOT NULL DEFAULT '[]'::jsonb,
    tls_enabled             BOOLEAN NOT NULL DEFAULT FALSE,
    telemetry_sampling_json JSONB,
    protocol_config_json    JSONB NOT NULL DEFAULT '{}'::jsonb,
    enabled                 BOOLEAN NOT NULL DEFAULT TRUE,
    version                 BIGINT NOT NULL DEFAULT 1,
    created_at              TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at              TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS upstreams (
    id                   TEXT PRIMARY KEY,
    mode                 TEXT NOT NULL DEFAULT 'endpoints',
    transport_protocol   TEXT NOT NULL DEFAULT 'tcp',
    application_protocol TEXT NOT NULL DEFAULT 'http1',
    streaming_json       JSONB NOT NULL DEFAULT '[]'::jsonb,
    target_json          JSONB,
    resolver_json        JSONB,
    endpoints_json       JSONB NOT NULL DEFAULT '[]'::jsonb,
    load_balancer_json   JSONB NOT NULL DEFAULT '{"algorithm":"round_robin"}'::jsonb,
    timeouts_json        JSONB NOT NULL DEFAULT '{"connect_ms":500,"idle_ms":30000}'::jsonb,
    health_check_json    JSONB,
    tls_json             JSONB,
    pool_json            JSONB,
    buffer_json          JSONB,
    enabled              BOOLEAN NOT NULL DEFAULT TRUE,
    version              BIGINT NOT NULL DEFAULT 1,
    created_at           TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at           TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS tls_profiles (
    id            TEXT PRIMARY KEY,
    sni_json      JSONB NOT NULL DEFAULT '[]'::jsonb,
    cert_pem      TEXT NOT NULL,
    key_pem       TEXT NOT NULL,
    client_ca_pem TEXT,
    versions_json JSONB NOT NULL DEFAULT '["tls1.3"]'::jsonb,
    alpn_json     JSONB NOT NULL DEFAULT '["h2","http/1.1"]'::jsonb,
    enabled       BOOLEAN NOT NULL DEFAULT TRUE,
    version       BIGINT NOT NULL DEFAULT 1,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS etps (
    id            TEXT PRIMARY KEY,
    kind          TEXT NOT NULL,
    security      TEXT NOT NULL DEFAULT 'plain',
    pool_json     JSONB NOT NULL DEFAULT '{}'::jsonb,
    tls_json      JSONB,
    settings_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    enabled       BOOLEAN NOT NULL DEFAULT TRUE,
    version       BIGINT NOT NULL DEFAULT 1,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS plugins (
    id          TEXT PRIMARY KEY,
    kind        TEXT NOT NULL,
    phase       TEXT NOT NULL,
    config_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    enabled     BOOLEAN NOT NULL DEFAULT TRUE,
    version     BIGINT NOT NULL DEFAULT 1,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_plugins_kind ON plugins (kind);
CREATE INDEX IF NOT EXISTS idx_plugins_phase ON plugins (phase);

CREATE TABLE IF NOT EXISTS routes (
    id                    TEXT PRIMARY KEY,
    kind                  TEXT NOT NULL DEFAULT 'l7',
    listener_id           TEXT NOT NULL,
    upstream_id           TEXT NOT NULL,
    match_json            JSONB NOT NULL DEFAULT '{}'::jsonb,
    timeouts_json         JSONB NOT NULL DEFAULT '{}'::jsonb,
    session_affinity_json JSONB,
    plugins_json          JSONB NOT NULL DEFAULT '{}'::jsonb,
    enabled               BOOLEAN NOT NULL DEFAULT TRUE,
    version               BIGINT NOT NULL DEFAULT 1,
    created_at            TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at            TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_routes_listener ON routes (listener_id);
CREATE INDEX IF NOT EXISTS idx_routes_upstream ON routes (upstream_id);

CREATE TABLE IF NOT EXISTS releases (
    revision      BIGINT PRIMARY KEY,
    config_hash   TEXT NOT NULL,
    manifest_json JSONB NOT NULL,
    domains_json  JSONB NOT NULL,
    bundle_json   BYTEA NOT NULL,
    zstd_payload  BYTEA NOT NULL,
    gzip_payload  BYTEA NOT NULL,
    summary       TEXT NOT NULL DEFAULT '',
    source_pr_id  TEXT,
    created_by    TEXT NOT NULL DEFAULT 'system',
    is_active     BOOLEAN NOT NULL DEFAULT FALSE,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_releases_active ON releases (is_active);

CREATE TABLE IF NOT EXISTS users (
    id                   TEXT PRIMARY KEY,
    username             TEXT NOT NULL UNIQUE,
    password_hash        TEXT NOT NULL,
    role                 TEXT NOT NULL DEFAULT 'viewer',
    enabled              BOOLEAN NOT NULL DEFAULT TRUE,
    must_change_password BOOLEAN NOT NULL DEFAULT FALSE,
    created_at           TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at           TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS sessions (
    token_hash TEXT PRIMARY KEY,
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    expires_at TIMESTAMPTZ NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_sessions_user ON sessions (user_id);
CREATE INDEX IF NOT EXISTS idx_sessions_expires ON sessions (expires_at);

CREATE TABLE IF NOT EXISTS roles (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL UNIQUE,
    description TEXT NOT NULL DEFAULT '',
    is_system   BOOLEAN NOT NULL DEFAULT FALSE,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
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
    base_revision BIGINT NOT NULL DEFAULT 0,
    mode          TEXT NOT NULL DEFAULT 'merge',
    message       TEXT NOT NULL,
    payload_json  JSONB NOT NULL,
    payload_hash  TEXT NOT NULL,
    summary       TEXT NOT NULL DEFAULT '',
    created_at    TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_change_commits_author ON change_commits (author_id, created_at DESC);

CREATE TABLE IF NOT EXISTS change_requests (
    id               TEXT PRIMARY KEY,
    kind             TEXT NOT NULL DEFAULT 'draft_release',
    title            TEXT NOT NULL,
    description      TEXT NOT NULL DEFAULT '',
    status           TEXT NOT NULL DEFAULT 'open',
    mode             TEXT NOT NULL DEFAULT 'replace',
    base_revision    BIGINT NOT NULL DEFAULT 0,
    commit_ids_json  JSONB NOT NULL DEFAULT '[]'::jsonb,
    payload_json     JSONB NOT NULL DEFAULT '{}'::jsonb,
    payload_hash     TEXT NOT NULL DEFAULT '',
    diff_json        JSONB NOT NULL DEFAULT '{}'::jsonb,
    summary          TEXT NOT NULL DEFAULT '',
    author_id        TEXT NOT NULL,
    author_name      TEXT NOT NULL,
    reviewer_id      TEXT,
    reviewer_name    TEXT,
    review_comment   TEXT NOT NULL DEFAULT '',
    applied_revision BIGINT,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    reviewed_at      TIMESTAMPTZ,
    merged_at        TIMESTAMPTZ
);
CREATE INDEX IF NOT EXISTS idx_change_requests_status ON change_requests (status, created_at DESC);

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

CREATE TABLE IF NOT EXISTS obs_connections (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    signal      TEXT NOT NULL,
    provider    TEXT NOT NULL,
    endpoint    TEXT NOT NULL,
    auth_json   JSONB NOT NULL DEFAULT '{}'::jsonb,
    tls_json    JSONB NOT NULL DEFAULT '{}'::jsonb,
    is_default  BOOLEAN NOT NULL DEFAULT FALSE,
    enabled     BOOLEAN NOT NULL DEFAULT TRUE,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_obs_connections_signal ON obs_connections (signal);
