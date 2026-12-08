CREATE TABLE IF NOT EXISTS users (
    id                   TEXT PRIMARY KEY,
    username             TEXT NOT NULL UNIQUE,
    password_hash        TEXT NOT NULL,
    role                 TEXT NOT NULL DEFAULT '',
    enabled              BOOLEAN NOT NULL DEFAULT TRUE,
    must_change_password BOOLEAN NOT NULL DEFAULT FALSE,
    first_name           TEXT NOT NULL DEFAULT '',
    last_name            TEXT NOT NULL DEFAULT '',
    email                TEXT NOT NULL DEFAULT '',
    phone                TEXT NOT NULL DEFAULT '',
    department           TEXT NOT NULL DEFAULT '',
    bio                  TEXT NOT NULL DEFAULT '',
    avatar_bytes         BYTEA,
    avatar_mime          TEXT NOT NULL DEFAULT '',
    avatar_etag          TEXT NOT NULL DEFAULT '',
    totp_secret          TEXT NOT NULL DEFAULT '',
    totp_enabled         BOOLEAN NOT NULL DEFAULT FALSE,
    totp_recovery_hashes TEXT NOT NULL DEFAULT '[]',
    created_at           TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at           TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS sessions (
    token_hash TEXT PRIMARY KEY,
    id         TEXT NOT NULL DEFAULT '',
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    remote_ip  TEXT NOT NULL DEFAULT '',
    user_agent TEXT NOT NULL DEFAULT '',
    expires_at TIMESTAMPTZ NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_sessions_id ON sessions (id);
CREATE INDEX IF NOT EXISTS idx_sessions_user ON sessions (user_id);
CREATE INDEX IF NOT EXISTS idx_sessions_expires ON sessions (expires_at);

CREATE TABLE IF NOT EXISTS roles (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL UNIQUE,
    description TEXT NOT NULL DEFAULT '',
    is_system   BOOLEAN NOT NULL DEFAULT FALSE,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS role_permissions (
    role_id    TEXT NOT NULL REFERENCES roles(id) ON DELETE CASCADE,
    permission TEXT NOT NULL,
    PRIMARY KEY (role_id, permission)
);

CREATE TABLE IF NOT EXISTS user_roles (
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    role_id TEXT NOT NULL REFERENCES roles(id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, role_id)
);

CREATE TABLE IF NOT EXISTS api_tokens (
    id               TEXT PRIMARY KEY,
    name             TEXT NOT NULL,
    api_key          TEXT NOT NULL UNIQUE,
    secret_hash      TEXT NOT NULL,
    permissions_json TEXT NOT NULL DEFAULT '[]',
    created_by       TEXT NOT NULL DEFAULT 'admin',
    expires_at       TIMESTAMPTZ,
    last_used_at     TIMESTAMPTZ,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_api_tokens_api_key ON api_tokens (api_key);

CREATE OR REPLACE FUNCTION notify_api_token_change() RETURNS TRIGGER AS $$
BEGIN
    PERFORM pg_notify('velda_auth_invalidate', 'token:' || OLD.api_key);
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS trg_api_tokens_invalidate ON api_tokens;
CREATE TRIGGER trg_api_tokens_invalidate
AFTER DELETE OR UPDATE OF secret_hash, permissions_json, expires_at ON api_tokens
FOR EACH ROW EXECUTE FUNCTION notify_api_token_change();

CREATE TABLE IF NOT EXISTS oidc_providers (
    id            TEXT PRIMARY KEY,
    slug          TEXT NOT NULL UNIQUE,
    name          TEXT NOT NULL,
    provider_type TEXT NOT NULL DEFAULT 'oidc',
    issuer_url    TEXT NOT NULL DEFAULT '',
    auth_url      TEXT NOT NULL DEFAULT '',
    token_url     TEXT NOT NULL DEFAULT '',
    userinfo_url  TEXT NOT NULL DEFAULT '',
    client_id     TEXT NOT NULL,
    client_secret TEXT NOT NULL DEFAULT '',
    scopes        TEXT NOT NULL DEFAULT 'openid profile email',
    enabled       BOOLEAN NOT NULL DEFAULT TRUE,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS user_identities (
    id             TEXT PRIMARY KEY,
    user_id        TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    provider_id    TEXT NOT NULL REFERENCES oidc_providers(id) ON DELETE CASCADE,
    subject        TEXT NOT NULL,
    external_email TEXT NOT NULL DEFAULT '',
    external_name  TEXT NOT NULL DEFAULT '',
    linked_at      TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    last_login_at  TIMESTAMPTZ,
    UNIQUE (provider_id, subject),
    UNIQUE (user_id, provider_id)
);
CREATE INDEX IF NOT EXISTS idx_user_identities_user ON user_identities (user_id);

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

INSERT INTO roles (id, name, description, is_system) VALUES
    ('role_admin',      'admin',      'Full administrative access to all control plane resources', TRUE),
    ('role_operator',   'operator',   'Manage gateway config, PR lifecycle, releases, observability, and audit logs', FALSE),
    ('role_editor',     'editor',     'Edit gateway config, author commits/PRs, and read observability signals', FALSE),
    ('role_reviewer',   'reviewer',   'Review PRs, inspect gateway config, audit logs, and observability signals', FALSE),
    ('role_viewer',     'viewer',     'Read-only access to gateway config, releases, and observability signals', FALSE),
    ('role_sync-agent', 'sync-agent', 'Data Plane velda-sync snapshot pull (releases:sync)', FALSE)
ON CONFLICT (id) DO NOTHING;

INSERT INTO role_permissions (role_id, permission) VALUES
    ('role_admin', 'listeners:read'), ('role_admin', 'listeners:write'),
    ('role_admin', 'upstreams:read'), ('role_admin', 'upstreams:write'),
    ('role_admin', 'routes:read'), ('role_admin', 'routes:write'),
    ('role_admin', 'plugins:read'), ('role_admin', 'plugins:write'),
    ('role_admin', 'etp:read'), ('role_admin', 'etp:write'),
    ('role_admin', 'tls:read'), ('role_admin', 'tls:write'),
    ('role_admin', 'config:export'), ('role_admin', 'config:import'), ('role_admin', 'config:validate'),
    ('role_admin', 'changes:read'), ('role_admin', 'changes:commit'),
    ('role_admin', 'changes:pr:create'), ('role_admin', 'changes:pr:comment'),
    ('role_admin', 'changes:pr:review'), ('role_admin', 'changes:pr:merge'),
    ('role_admin', 'releases:sync'), ('role_admin', 'releases:rollback'),
    ('role_admin', 'observability:metrics:read'), ('role_admin', 'observability:logs:read'),
    ('role_admin', 'observability:traces:read'), ('role_admin', 'observability:connections:read'),
    ('role_admin', 'observability:connections:write'), ('role_admin', 'audit:read'),
    ('role_admin', 'users:read'), ('role_admin', 'users:create'), ('role_admin', 'users:update'), ('role_admin', 'users:delete'),
    ('role_admin', 'roles:read'), ('role_admin', 'roles:create'), ('role_admin', 'roles:update'), ('role_admin', 'roles:delete'), ('role_admin', 'roles:assign'),
    ('role_admin', 'tokens:create'), ('role_admin', 'tokens:delete'),
    ('role_admin', 'oidc:read'), ('role_admin', 'oidc:write'),

    ('role_operator', 'listeners:read'), ('role_operator', 'listeners:write'),
    ('role_operator', 'upstreams:read'), ('role_operator', 'upstreams:write'),
    ('role_operator', 'routes:read'), ('role_operator', 'routes:write'),
    ('role_operator', 'plugins:read'), ('role_operator', 'plugins:write'),
    ('role_operator', 'etp:read'), ('role_operator', 'etp:write'),
    ('role_operator', 'tls:read'), ('role_operator', 'tls:write'),
    ('role_operator', 'config:export'), ('role_operator', 'config:import'), ('role_operator', 'config:validate'),
    ('role_operator', 'changes:read'), ('role_operator', 'changes:commit'),
    ('role_operator', 'changes:pr:create'), ('role_operator', 'changes:pr:comment'),
    ('role_operator', 'changes:pr:review'), ('role_operator', 'changes:pr:merge'),
    ('role_operator', 'releases:sync'), ('role_operator', 'releases:rollback'),
    ('role_operator', 'observability:metrics:read'), ('role_operator', 'observability:logs:read'),
    ('role_operator', 'observability:traces:read'), ('role_operator', 'observability:connections:read'),
    ('role_operator', 'observability:connections:write'), ('role_operator', 'audit:read'),

    ('role_editor', 'listeners:read'), ('role_editor', 'listeners:write'),
    ('role_editor', 'upstreams:read'), ('role_editor', 'upstreams:write'),
    ('role_editor', 'routes:read'), ('role_editor', 'routes:write'),
    ('role_editor', 'plugins:read'), ('role_editor', 'plugins:write'),
    ('role_editor', 'etp:read'), ('role_editor', 'etp:write'),
    ('role_editor', 'tls:read'), ('role_editor', 'tls:write'),
    ('role_editor', 'config:export'), ('role_editor', 'config:import'), ('role_editor', 'config:validate'),
    ('role_editor', 'changes:read'), ('role_editor', 'changes:commit'),
    ('role_editor', 'changes:pr:create'), ('role_editor', 'changes:pr:comment'),
    ('role_editor', 'releases:sync'),
    ('role_editor', 'observability:metrics:read'), ('role_editor', 'observability:logs:read'),
    ('role_editor', 'observability:traces:read'), ('role_editor', 'observability:connections:read'),

    ('role_reviewer', 'listeners:read'), ('role_reviewer', 'upstreams:read'),
    ('role_reviewer', 'routes:read'), ('role_reviewer', 'plugins:read'),
    ('role_reviewer', 'etp:read'), ('role_reviewer', 'tls:read'),
    ('role_reviewer', 'config:export'), ('role_reviewer', 'config:validate'),
    ('role_reviewer', 'changes:read'), ('role_reviewer', 'changes:pr:comment'), ('role_reviewer', 'changes:pr:review'),
    ('role_reviewer', 'releases:sync'),
    ('role_reviewer', 'observability:metrics:read'), ('role_reviewer', 'observability:logs:read'),
    ('role_reviewer', 'observability:traces:read'), ('role_reviewer', 'observability:connections:read'),
    ('role_reviewer', 'audit:read'),

    ('role_viewer', 'listeners:read'), ('role_viewer', 'upstreams:read'),
    ('role_viewer', 'routes:read'), ('role_viewer', 'plugins:read'),
    ('role_viewer', 'etp:read'), ('role_viewer', 'tls:read'),
    ('role_viewer', 'config:export'), ('role_viewer', 'changes:read'), ('role_viewer', 'releases:sync'),
    ('role_viewer', 'observability:metrics:read'), ('role_viewer', 'observability:logs:read'),
    ('role_viewer', 'observability:traces:read'), ('role_viewer', 'observability:connections:read'),

    ('role_sync-agent', 'releases:sync')
ON CONFLICT DO NOTHING;
