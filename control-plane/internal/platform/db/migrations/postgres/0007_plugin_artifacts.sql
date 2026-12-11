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
