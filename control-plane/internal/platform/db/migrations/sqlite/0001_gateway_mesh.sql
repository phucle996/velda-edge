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
