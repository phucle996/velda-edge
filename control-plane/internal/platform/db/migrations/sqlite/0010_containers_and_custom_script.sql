UPDATE plugins
SET kind = 'custom_script'
WHERE kind = 'custom_container';

CREATE TABLE IF NOT EXISTS containers (
    id              TEXT PRIMARY KEY,
    artifact_sha256 TEXT NOT NULL,
    config_json     TEXT NOT NULL DEFAULT '{}',
    enabled         INTEGER NOT NULL DEFAULT 1,
    version         INTEGER NOT NULL DEFAULT 1,
    created_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX IF NOT EXISTS idx_containers_artifact ON containers (artifact_sha256);

ALTER TABLE routes ADD COLUMN container_id TEXT NOT NULL DEFAULT '';
CREATE INDEX IF NOT EXISTS idx_routes_container ON routes (container_id);
