-- Velda Edge Control Plane — Native AI Gateway (PostgreSQL)

CREATE TABLE IF NOT EXISTS llm_upstreams (
    id                        TEXT PRIMARY KEY,
    transport                 TEXT NOT NULL DEFAULT 'http1',
    tls_enabled               BOOLEAN NOT NULL DEFAULT FALSE,
    tls_sni                   TEXT NOT NULL DEFAULT '',
    tls_insecure_skip_verify  BOOLEAN NOT NULL DEFAULT FALSE,
    base_path                 TEXT NOT NULL DEFAULT '',
    endpoints_json            JSONB NOT NULL DEFAULT '[]'::jsonb,
    models_json               JSONB NOT NULL DEFAULT '[]'::jsonb,
    kv_cache_affinity         BOOLEAN NOT NULL DEFAULT TRUE,
    max_inflight_per_endpoint INTEGER NOT NULL DEFAULT 0,
    ttft_timeout_ms           BIGINT NOT NULL DEFAULT 30000,
    provider_api_key_enc      TEXT NOT NULL DEFAULT '',
    owner_id                  TEXT NOT NULL DEFAULT '',
    owner_level               INTEGER NOT NULL DEFAULT 0,
    enabled                   BOOLEAN NOT NULL DEFAULT TRUE,
    version                   BIGINT NOT NULL DEFAULT 1,
    created_at                TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at                TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_llm_upstreams_owner ON llm_upstreams (owner_id, owner_level);

CREATE TABLE IF NOT EXISTS ai_keys (
    id                  TEXT PRIMARY KEY,
    name                TEXT NOT NULL DEFAULT '',
    key_prefix          TEXT NOT NULL DEFAULT '',
    key_hash            TEXT NOT NULL UNIQUE,
    allow_all_models    BOOLEAN NOT NULL DEFAULT FALSE,
    allowed_models_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    tokens_5h_limit     BIGINT NOT NULL DEFAULT 0,
    tokens_7d_limit     BIGINT NOT NULL DEFAULT 0,
    max_inflight        INTEGER NOT NULL DEFAULT 0,
    expires_at          TIMESTAMPTZ NULL,
    owner_id            TEXT NOT NULL DEFAULT '',
    owner_level         INTEGER NOT NULL DEFAULT 0,
    enabled             BOOLEAN NOT NULL DEFAULT TRUE,
    version             BIGINT NOT NULL DEFAULT 1,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_ai_keys_owner ON ai_keys (owner_id, owner_level);
