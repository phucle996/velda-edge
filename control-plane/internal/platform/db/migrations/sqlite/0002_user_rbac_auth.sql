CREATE TABLE IF NOT EXISTS iam_roles (
    id         TEXT PRIMARY KEY,
    name_idx   TEXT NOT NULL UNIQUE,
    payload    BLOB NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE IF NOT EXISTS iam_users (
    id             TEXT PRIMARY KEY,
    username_idx   TEXT NOT NULL UNIQUE,
    payload        BLOB NOT NULL,
    avatar_payload BLOB,
    created_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE IF NOT EXISTS iam_api_tokens (
    id           TEXT PRIMARY KEY,
    key_idx      TEXT NOT NULL UNIQUE,
    payload      BLOB NOT NULL,
    last_used_at TEXT,
    created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE IF NOT EXISTS iam_oidc_providers (
    id         TEXT PRIMARY KEY,
    slug_idx   TEXT NOT NULL UNIQUE,
    payload    BLOB NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE IF NOT EXISTS iam_sessions (
    token_hash TEXT PRIMARY KEY,
    id         TEXT NOT NULL,
    user_id    TEXT NOT NULL REFERENCES iam_users(id) ON DELETE CASCADE,
    payload    BLOB NOT NULL,
    expires_at TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX IF NOT EXISTS idx_iam_sessions_id ON iam_sessions (id);
CREATE INDEX IF NOT EXISTS idx_iam_sessions_user ON iam_sessions (user_id);
CREATE INDEX IF NOT EXISTS idx_iam_sessions_expires ON iam_sessions (expires_at);

CREATE TABLE IF NOT EXISTS iam_user_identities (
    id            TEXT PRIMARY KEY,
    user_id       TEXT NOT NULL REFERENCES iam_users(id) ON DELETE CASCADE,
    provider_id   TEXT NOT NULL REFERENCES iam_oidc_providers(id) ON DELETE CASCADE,
    subject_idx   TEXT NOT NULL,
    payload       BLOB NOT NULL,
    linked_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    last_login_at TEXT,
    UNIQUE (provider_id, subject_idx),
    UNIQUE (user_id, provider_id)
);
CREATE INDEX IF NOT EXISTS idx_iam_user_identities_user ON iam_user_identities (user_id);

CREATE TABLE IF NOT EXISTS auth_flows (
    token_hash    TEXT PRIMARY KEY,
    kind          TEXT NOT NULL,
    user_id       TEXT NOT NULL DEFAULT '',
    provider_id   TEXT NOT NULL DEFAULT '',
    code_verifier TEXT NOT NULL DEFAULT '',
    expires_at    TEXT NOT NULL,
    created_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX IF NOT EXISTS idx_auth_flows_expires ON auth_flows (expires_at);
