CREATE TABLE IF NOT EXISTS copilot_settings (
    id          TEXT PRIMARY KEY,
    provider    TEXT NOT NULL DEFAULT 'openai',
    endpoint    TEXT NOT NULL DEFAULT '',
    model       TEXT NOT NULL DEFAULT '',
    api_key     TEXT NOT NULL DEFAULT '',
    temperature REAL NOT NULL DEFAULT 0.2,
    max_tokens  INTEGER NOT NULL DEFAULT 2048,
    enabled     INTEGER NOT NULL DEFAULT 0,
    updated_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
