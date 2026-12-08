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
