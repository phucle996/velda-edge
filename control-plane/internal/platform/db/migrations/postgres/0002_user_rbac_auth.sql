CREATE TABLE IF NOT EXISTS iam_roles (
    id         TEXT PRIMARY KEY,
    name_idx   TEXT NOT NULL UNIQUE,
    payload    BYTEA NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS iam_users (
    id             TEXT PRIMARY KEY,
    username_idx   TEXT NOT NULL UNIQUE,
    payload        BYTEA NOT NULL,
    avatar_payload BYTEA,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at     TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS iam_api_tokens (
    id           TEXT PRIMARY KEY,
    key_idx      TEXT NOT NULL UNIQUE,
    payload      BYTEA NOT NULL,
    last_used_at TIMESTAMPTZ,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE OR REPLACE FUNCTION notify_iam_api_token_change() RETURNS TRIGGER AS $$
BEGIN
    PERFORM pg_notify('velda_auth_invalidate', 'token:*');
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS trg_iam_api_tokens_invalidate ON iam_api_tokens;
CREATE TRIGGER trg_iam_api_tokens_invalidate
AFTER DELETE OR UPDATE OF key_idx, payload ON iam_api_tokens
FOR EACH ROW EXECUTE FUNCTION notify_iam_api_token_change();

CREATE TABLE IF NOT EXISTS iam_oidc_providers (
    id         TEXT PRIMARY KEY,
    slug_idx   TEXT NOT NULL UNIQUE,
    payload    BYTEA NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS iam_sessions (
    token_hash TEXT PRIMARY KEY,
    id         TEXT NOT NULL,
    user_id    TEXT NOT NULL REFERENCES iam_users(id) ON DELETE CASCADE,
    payload    BYTEA NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_iam_sessions_id ON iam_sessions (id);
CREATE INDEX IF NOT EXISTS idx_iam_sessions_user ON iam_sessions (user_id);
CREATE INDEX IF NOT EXISTS idx_iam_sessions_expires ON iam_sessions (expires_at);

CREATE TABLE IF NOT EXISTS iam_user_identities (
    id            TEXT PRIMARY KEY,
    user_id       TEXT NOT NULL REFERENCES iam_users(id) ON DELETE CASCADE,
    provider_id   TEXT NOT NULL REFERENCES iam_oidc_providers(id) ON DELETE CASCADE,
    subject_idx   TEXT NOT NULL,
    payload       BYTEA NOT NULL,
    linked_at     TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    last_login_at TIMESTAMPTZ,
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
    expires_at    TIMESTAMPTZ NOT NULL,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_auth_flows_expires ON auth_flows (expires_at);
