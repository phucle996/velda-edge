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

CREATE TABLE IF NOT EXISTS copilot_messages (
    id              BIGSERIAL PRIMARY KEY,
    user_id         TEXT NOT NULL,
    role            TEXT NOT NULL,
    content         TEXT NOT NULL,
    bundle_json     TEXT NOT NULL DEFAULT '',
    validation_json TEXT NOT NULL DEFAULT '',
    repaired        BOOLEAN NOT NULL DEFAULT FALSE,
    loaded_docs     TEXT NOT NULL DEFAULT '',
    lookup_rounds   INTEGER NOT NULL DEFAULT 0,
    applied         BOOLEAN NOT NULL DEFAULT FALSE,
    provider        TEXT NOT NULL DEFAULT '',
    model           TEXT NOT NULL DEFAULT '',
    created_at      TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_copilot_messages_user_id ON copilot_messages (user_id, id);
