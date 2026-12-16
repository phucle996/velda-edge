-- Velda Edge Control Plane — AI Gateway Models (B2) & Flat Hash-Keyed AI Keys (SQLite)

CREATE TABLE IF NOT EXISTS ai_models (
    id              TEXT PRIMARY KEY,
    model_name      TEXT NOT NULL,
    llm_upstream_id TEXT NOT NULL,
    guardrail_json  TEXT NULL,
    tokens_5h_limit INTEGER NOT NULL DEFAULT 0,
    tokens_7d_limit INTEGER NOT NULL DEFAULT 0,
    max_inflight    INTEGER NOT NULL DEFAULT 0,
    owner_id        TEXT NOT NULL DEFAULT '',
    owner_level     INTEGER NOT NULL DEFAULT 0,
    enabled         INTEGER NOT NULL DEFAULT 1,
    version         INTEGER NOT NULL DEFAULT 1,
    created_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX IF NOT EXISTS idx_ai_models_owner ON ai_models (owner_id, owner_level);

ALTER TABLE llm_upstreams DROP COLUMN models_json;

CREATE TABLE ai_keys_v2 (
    key_hash            TEXT PRIMARY KEY,
    name                TEXT NOT NULL DEFAULT '',
    key_prefix          TEXT NOT NULL DEFAULT '',
    allowed_models_json TEXT NOT NULL DEFAULT '[]',
    tokens_5h_limit     INTEGER NOT NULL DEFAULT 0,
    tokens_7d_limit     INTEGER NOT NULL DEFAULT 0,
    max_inflight        INTEGER NOT NULL DEFAULT 0,
    expires_at          TEXT NULL,
    owner_id            TEXT NOT NULL DEFAULT '',
    owner_level         INTEGER NOT NULL DEFAULT 0,
    created_at          TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

INSERT INTO ai_keys_v2 (
    key_hash, name, key_prefix, allowed_models_json,
    tokens_5h_limit, tokens_7d_limit, max_inflight, expires_at,
    owner_id, owner_level, created_at
)
SELECT
    key_hash,
    name,
    key_prefix,
    CASE WHEN allow_all_models != 0 THEN '["*"]' ELSE allowed_models_json END,
    tokens_5h_limit,
    tokens_7d_limit,
    max_inflight,
    expires_at,
    owner_id,
    owner_level,
    created_at
FROM ai_keys
WHERE enabled != 0;

DROP TABLE ai_keys;
ALTER TABLE ai_keys_v2 RENAME TO ai_keys;
CREATE INDEX IF NOT EXISTS idx_ai_keys_owner ON ai_keys (owner_id, owner_level);
