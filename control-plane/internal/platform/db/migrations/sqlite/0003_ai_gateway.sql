-- Velda Edge Control Plane — Native AI Gateway (SQLite)

CREATE TABLE IF NOT EXISTS llm_upstreams (
    id                        TEXT PRIMARY KEY,
    transport                 TEXT NOT NULL DEFAULT 'http1',
    tls_enabled               INTEGER NOT NULL DEFAULT 0,
    tls_sni                   TEXT NOT NULL DEFAULT '',
    tls_insecure_skip_verify  INTEGER NOT NULL DEFAULT 0,
    base_path                 TEXT NOT NULL DEFAULT '',
    endpoints_json            TEXT NOT NULL DEFAULT '[]',
    models_json               TEXT NOT NULL DEFAULT '[]',
    kv_cache_affinity         INTEGER NOT NULL DEFAULT 1,
    max_inflight_per_endpoint INTEGER NOT NULL DEFAULT 0,
    ttft_timeout_ms           INTEGER NOT NULL DEFAULT 30000,
    provider_api_key_enc      TEXT NOT NULL DEFAULT '',
    owner_id                  TEXT NOT NULL DEFAULT '',
    owner_level               INTEGER NOT NULL DEFAULT 0,
    enabled                   INTEGER NOT NULL DEFAULT 1,
    version                   INTEGER NOT NULL DEFAULT 1,
    created_at                TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at                TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX IF NOT EXISTS idx_llm_upstreams_owner ON llm_upstreams (owner_id, owner_level);

CREATE TABLE IF NOT EXISTS ai_keys (
    id                  TEXT PRIMARY KEY,
    name                TEXT NOT NULL DEFAULT '',
    key_prefix          TEXT NOT NULL DEFAULT '',
    key_hash            TEXT NOT NULL UNIQUE,
    allow_all_models    INTEGER NOT NULL DEFAULT 0,
    allowed_models_json TEXT NOT NULL DEFAULT '[]',
    tokens_5h_limit     INTEGER NOT NULL DEFAULT 0,
    tokens_7d_limit     INTEGER NOT NULL DEFAULT 0,
    max_inflight        INTEGER NOT NULL DEFAULT 0,
    expires_at          TEXT NULL,
    owner_id            TEXT NOT NULL DEFAULT '',
    owner_level         INTEGER NOT NULL DEFAULT 0,
    enabled             INTEGER NOT NULL DEFAULT 1,
    version             INTEGER NOT NULL DEFAULT 1,
    created_at          TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at          TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX IF NOT EXISTS idx_ai_keys_owner ON ai_keys (owner_id, owner_level);
