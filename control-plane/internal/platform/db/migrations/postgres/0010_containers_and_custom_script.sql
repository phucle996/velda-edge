UPDATE plugins
SET kind = 'custom_script'
WHERE kind = 'custom_container';

CREATE TABLE IF NOT EXISTS containers (
    id              TEXT PRIMARY KEY,
    artifact_sha256 TEXT NOT NULL,
    config_json     JSONB NOT NULL DEFAULT '{}'::jsonb,
    enabled         BOOLEAN NOT NULL DEFAULT TRUE,
    version         BIGINT NOT NULL DEFAULT 1,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS idx_containers_artifact ON containers (artifact_sha256);

ALTER TABLE routes ADD COLUMN IF NOT EXISTS container_id TEXT NOT NULL DEFAULT '';
CREATE INDEX IF NOT EXISTS idx_routes_container ON routes (container_id);
