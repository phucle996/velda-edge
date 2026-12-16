CREATE TABLE llm_upstreams_v2 (
    id                        TEXT PRIMARY KEY,
    transport                 TEXT NOT NULL DEFAULT 'http1',
    base_path                 TEXT NOT NULL DEFAULT '',
    endpoints_json            TEXT NOT NULL DEFAULT '[]',
    headers_json              TEXT NOT NULL DEFAULT '[]',
    kv_cache_affinity         INTEGER NOT NULL DEFAULT 1,
    max_inflight_per_endpoint INTEGER NOT NULL DEFAULT 0,
    ttft_timeout_ms           INTEGER NOT NULL DEFAULT 30000,
    owner_id                  TEXT NOT NULL DEFAULT '',
    owner_level               INTEGER NOT NULL DEFAULT 0,
    enabled                   INTEGER NOT NULL DEFAULT 1,
    version                   INTEGER NOT NULL DEFAULT 1,
    created_at                TEXT NOT NULL,
    updated_at                TEXT NOT NULL
);

INSERT INTO llm_upstreams_v2 (
    id, transport, base_path, endpoints_json, headers_json,
    kv_cache_affinity, max_inflight_per_endpoint, ttft_timeout_ms,
    owner_id, owner_level, enabled, version, created_at, updated_at
)
SELECT
    id, transport, base_path, endpoints_json, '[]',
    kv_cache_affinity, max_inflight_per_endpoint, ttft_timeout_ms,
    owner_id, owner_level, enabled, version, created_at, updated_at
FROM llm_upstreams;

DROP TABLE llm_upstreams;
ALTER TABLE llm_upstreams_v2 RENAME TO llm_upstreams;
CREATE INDEX IF NOT EXISTS idx_llm_upstreams_owner ON llm_upstreams(owner_id, owner_level);
