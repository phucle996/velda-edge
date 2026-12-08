CREATE TABLE IF NOT EXISTS copilot_settings (
    id          TEXT PRIMARY KEY,
    provider    TEXT NOT NULL DEFAULT 'openai',
    endpoint    TEXT NOT NULL DEFAULT '',
    model       TEXT NOT NULL DEFAULT '',
    api_key     TEXT NOT NULL DEFAULT '',
    temperature DOUBLE PRECISION NOT NULL DEFAULT 0.2,
    max_tokens  INTEGER NOT NULL DEFAULT 2048,
    enabled     BOOLEAN NOT NULL DEFAULT FALSE,
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
