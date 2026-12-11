CREATE TABLE IF NOT EXISTS plugin_artifacts (
    sha256                TEXT PRIMARY KEY,
    wasm_zstd             BLOB NOT NULL,
    source_zstd           BLOB,
    language              TEXT NOT NULL,
    meta_json             TEXT NOT NULL,
    raw_size_bytes        INTEGER NOT NULL,
    compressed_size_bytes INTEGER NOT NULL,
    created_by            TEXT NOT NULL DEFAULT '',
    created_at            TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX IF NOT EXISTS idx_plugin_artifacts_created_at ON plugin_artifacts (created_at DESC);
