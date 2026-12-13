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

CREATE TABLE IF NOT EXISTS containers (
    id              TEXT PRIMARY KEY,
    artifact_sha256 TEXT NOT NULL,
    config_json     JSONB NOT NULL DEFAULT '{}'::jsonb,
    enabled         BOOLEAN NOT NULL DEFAULT TRUE,
    version         BIGINT NOT NULL DEFAULT 1,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_containers_artifact ON containers (artifact_sha256);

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
    id                TEXT PRIMARY KEY,
    kind              TEXT NOT NULL,
    security          TEXT NOT NULL DEFAULT 'plain',
    pool_json         JSONB NOT NULL DEFAULT '{}'::jsonb,
    tls_json          JSONB,
    settings_json     JSONB NOT NULL DEFAULT '{}'::jsonb,
    connection_key    TEXT NOT NULL DEFAULT '',
    connection_secret TEXT NOT NULL DEFAULT '',
    owner_id          TEXT NOT NULL DEFAULT '',
    owner_level       INTEGER NOT NULL DEFAULT 0,
    enabled           BOOLEAN NOT NULL DEFAULT TRUE,
    version           BIGINT NOT NULL DEFAULT 1,
    created_at        TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at        TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_etps_connection_key ON etps (connection_key);
CREATE INDEX IF NOT EXISTS idx_etps_owner ON etps (owner_id);
CREATE INDEX IF NOT EXISTS idx_etps_owner_level ON etps (owner_level);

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
    upstream_id           TEXT NOT NULL DEFAULT '',
    container_id          TEXT NOT NULL DEFAULT '',
    etp_id                TEXT NOT NULL DEFAULT '',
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
CREATE INDEX IF NOT EXISTS idx_routes_container ON routes (container_id);
CREATE INDEX IF NOT EXISTS idx_routes_etp ON routes (etp_id);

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

CREATE TABLE IF NOT EXISTS plugin_artifacts (
    sha256                TEXT PRIMARY KEY,
    wasm_zstd             BYTEA NOT NULL,
    source_zstd           BYTEA,
    language              TEXT NOT NULL,
    meta_json             JSONB NOT NULL,
    raw_size_bytes        BIGINT NOT NULL,
    compressed_size_bytes BIGINT NOT NULL,
    created_by            TEXT NOT NULL DEFAULT '',
    created_at            TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_plugin_artifacts_created_at ON plugin_artifacts (created_at DESC);

CREATE TABLE IF NOT EXISTS iam_roles (
    id         TEXT PRIMARY KEY,
    name_idx   TEXT NOT NULL UNIQUE,
    payload    BYTEA NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS iam_users (
    id             TEXT PRIMARY KEY,
    username_idx   TEXT NOT NULL UNIQUE,
    payload        BYTEA NOT NULL,
    avatar_payload BYTEA,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at     TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS iam_api_tokens (
    id           TEXT PRIMARY KEY,
    key_idx      TEXT NOT NULL UNIQUE,
    payload      BYTEA NOT NULL,
    last_used_at TIMESTAMPTZ,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE OR REPLACE FUNCTION notify_iam_api_token_change() RETURNS TRIGGER AS $$
BEGIN
    PERFORM pg_notify('velda_auth_invalidate', 'token:*');
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS trg_iam_api_tokens_invalidate ON iam_api_tokens;
CREATE TRIGGER trg_iam_api_tokens_invalidate
AFTER DELETE OR UPDATE OF key_idx, payload ON iam_api_tokens
FOR EACH ROW EXECUTE FUNCTION notify_iam_api_token_change();

CREATE TABLE IF NOT EXISTS iam_oidc_providers (
    id         TEXT PRIMARY KEY,
    slug_idx   TEXT NOT NULL UNIQUE,
    payload    BYTEA NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS iam_sessions (
    token_hash TEXT PRIMARY KEY,
    id         TEXT NOT NULL,
    user_id    TEXT NOT NULL REFERENCES iam_users(id) ON DELETE CASCADE,
    payload    BYTEA NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_iam_sessions_id ON iam_sessions (id);
CREATE INDEX IF NOT EXISTS idx_iam_sessions_user ON iam_sessions (user_id);
CREATE INDEX IF NOT EXISTS idx_iam_sessions_expires ON iam_sessions (expires_at);

CREATE TABLE IF NOT EXISTS iam_user_identities (
    id            TEXT PRIMARY KEY,
    user_id       TEXT NOT NULL REFERENCES iam_users(id) ON DELETE CASCADE,
    provider_id   TEXT NOT NULL REFERENCES iam_oidc_providers(id) ON DELETE CASCADE,
    subject_idx   TEXT NOT NULL,
    payload       BYTEA NOT NULL,
    linked_at     TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    last_login_at TIMESTAMPTZ,
    UNIQUE (provider_id, subject_idx),
    UNIQUE (user_id, provider_id)
);
CREATE INDEX IF NOT EXISTS idx_iam_user_identities_user ON iam_user_identities (user_id);

CREATE TABLE IF NOT EXISTS auth_flows (
    token_hash    TEXT PRIMARY KEY,
    kind          TEXT NOT NULL,
    user_id       TEXT NOT NULL DEFAULT '',
    provider_id   TEXT NOT NULL DEFAULT '',
    code_verifier TEXT NOT NULL DEFAULT '',
    expires_at    TIMESTAMPTZ NOT NULL,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_auth_flows_expires ON auth_flows (expires_at);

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
    merged_pr_id  TEXT,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_change_commits_author ON change_commits (author_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_change_commits_author_unmerged ON change_commits (author_id, merged_pr_id, created_at);

CREATE TABLE IF NOT EXISTS change_requests (
    id               TEXT PRIMARY KEY,
    kind             TEXT NOT NULL DEFAULT 'commit_bundle',
    title            TEXT NOT NULL,
    description      TEXT NOT NULL DEFAULT '',
    status           TEXT NOT NULL DEFAULT 'open',
    mode             TEXT NOT NULL DEFAULT 'merge',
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

CREATE TABLE IF NOT EXISTS pr_comments (
    id          BIGSERIAL PRIMARY KEY,
    pr_id       TEXT NOT NULL REFERENCES change_requests(id) ON DELETE CASCADE,
    author_id   TEXT NOT NULL,
    author_name TEXT NOT NULL,
    body        TEXT NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_pr_comments_pr ON pr_comments (pr_id, id ASC);

CREATE TABLE IF NOT EXISTS discussions (
    id           TEXT PRIMARY KEY,
    title        TEXT NOT NULL,
    body         TEXT NOT NULL DEFAULT '',
    status       TEXT NOT NULL DEFAULT 'open',
    labels_json  JSONB NOT NULL DEFAULT '[]'::jsonb,
    linked_pr_id TEXT,
    author_id    TEXT NOT NULL,
    author_name  TEXT NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at   TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    closed_at    TIMESTAMPTZ
);
CREATE INDEX IF NOT EXISTS idx_discussions_status ON discussions (status, updated_at DESC);

CREATE TABLE IF NOT EXISTS discussion_comments (
    id            BIGSERIAL PRIMARY KEY,
    discussion_id TEXT NOT NULL REFERENCES discussions(id) ON DELETE CASCADE,
    author_id     TEXT NOT NULL,
    author_name   TEXT NOT NULL,
    body          TEXT NOT NULL,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_discussion_comments_disc ON discussion_comments (discussion_id, id ASC);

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

CREATE TABLE IF NOT EXISTS obs_connections (
    id            TEXT PRIMARY KEY,
    name          TEXT NOT NULL,
    signal        TEXT NOT NULL,
    provider      TEXT NOT NULL,
    endpoint      TEXT NOT NULL,
    auth_json     JSONB NOT NULL DEFAULT '{}'::jsonb,
    tls_json      JSONB NOT NULL DEFAULT '{}'::jsonb,
    settings_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    is_default    BOOLEAN NOT NULL DEFAULT FALSE,
    enabled       BOOLEAN NOT NULL DEFAULT TRUE,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_obs_connections_signal ON obs_connections (signal);

CREATE TABLE IF NOT EXISTS copilot_settings (
    id          TEXT PRIMARY KEY,
    provider    TEXT NOT NULL DEFAULT 'openai',
    endpoint    TEXT NOT NULL DEFAULT '',
    model       TEXT NOT NULL DEFAULT '',
    api_key     TEXT NOT NULL DEFAULT '',
    temperature DOUBLE PRECISION NOT NULL DEFAULT 0.2,
    max_tokens  INTEGER NOT NULL DEFAULT 2048,
    enabled     BOOLEAN NOT NULL DEFAULT FALSE,
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS copilot_messages (
    id              BIGSERIAL PRIMARY KEY,
    user_id         TEXT NOT NULL,
    role            TEXT NOT NULL,
    content         TEXT NOT NULL,
    bundle_json     TEXT NOT NULL DEFAULT '',
    validation_json TEXT NOT NULL DEFAULT '',
    repaired        BOOLEAN NOT NULL DEFAULT FALSE,
    loaded_docs     TEXT NOT NULL DEFAULT '',
    lookup_rounds   INTEGER NOT NULL DEFAULT 0,
    applied         BOOLEAN NOT NULL DEFAULT FALSE,
    provider        TEXT NOT NULL DEFAULT '',
    model           TEXT NOT NULL DEFAULT '',
    created_at      TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_copilot_messages_user_id ON copilot_messages (user_id, id);
