CREATE TABLE IF NOT EXISTS users (
    id                   TEXT PRIMARY KEY,
    username             TEXT NOT NULL UNIQUE,
    password_hash        TEXT NOT NULL,
    role                 TEXT NOT NULL DEFAULT 'viewer',
    enabled              INTEGER NOT NULL DEFAULT 1,
    must_change_password INTEGER NOT NULL DEFAULT 0,
    first_name           TEXT NOT NULL DEFAULT '',
    last_name            TEXT NOT NULL DEFAULT '',
    email                TEXT NOT NULL DEFAULT '',
    phone                TEXT NOT NULL DEFAULT '',
    department           TEXT NOT NULL DEFAULT '',
    bio                  TEXT NOT NULL DEFAULT '',
    avatar_bytes         BLOB,
    avatar_mime          TEXT NOT NULL DEFAULT '',
    avatar_etag          TEXT NOT NULL DEFAULT '',
    totp_secret          TEXT NOT NULL DEFAULT '',
    totp_enabled         INTEGER NOT NULL DEFAULT 0,
    totp_recovery_hashes TEXT NOT NULL DEFAULT '[]',
    created_at           TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at           TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE IF NOT EXISTS sessions (
    token_hash TEXT PRIMARY KEY,
    id         TEXT NOT NULL DEFAULT '',
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    remote_ip  TEXT NOT NULL DEFAULT '',
    user_agent TEXT NOT NULL DEFAULT '',
    expires_at TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX IF NOT EXISTS idx_sessions_id ON sessions (id);
CREATE INDEX IF NOT EXISTS idx_sessions_user ON sessions (user_id);
CREATE INDEX IF NOT EXISTS idx_sessions_expires ON sessions (expires_at);

CREATE TABLE IF NOT EXISTS roles (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL UNIQUE,
    description TEXT NOT NULL DEFAULT '',
    is_system   INTEGER NOT NULL DEFAULT 0,
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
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
    id           TEXT PRIMARY KEY,
    name         TEXT NOT NULL,
    scope        TEXT NOT NULL,
    role         TEXT NOT NULL DEFAULT 'viewer',
    prefix       TEXT NOT NULL,
    token_hash   TEXT NOT NULL UNIQUE,
    created_by   TEXT NOT NULL DEFAULT 'admin',
    expires_at   TEXT,
    last_used_at TEXT,
    created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX IF NOT EXISTS idx_api_tokens_hash ON api_tokens (token_hash);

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
    enabled       INTEGER NOT NULL DEFAULT 1,
    created_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE IF NOT EXISTS user_identities (
    id             TEXT PRIMARY KEY,
    user_id        TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    provider_id    TEXT NOT NULL REFERENCES oidc_providers(id) ON DELETE CASCADE,
    subject        TEXT NOT NULL,
    external_email TEXT NOT NULL DEFAULT '',
    external_name  TEXT NOT NULL DEFAULT '',
    linked_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    last_login_at  TEXT,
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
    expires_at    TEXT NOT NULL,
    created_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX IF NOT EXISTS idx_auth_flows_expires ON auth_flows (expires_at);

INSERT INTO roles (id, name, description, is_system) VALUES
    ('role_admin',      'admin',      'Full administrative access to all control plane resources', 1),
    ('role_operator',   'operator',   'Manage gateway config, PR lifecycle, releases, observability, and audit logs', 0),
    ('role_editor',     'editor',     'Edit gateway config, author commits/PRs, and read observability signals', 0),
    ('role_reviewer',   'reviewer',   'Review PRs, inspect gateway config, audit logs, and observability signals', 0),
    ('role_viewer',     'viewer',     'Read-only access to gateway config, releases, and observability signals', 0),
    ('role_sync-agent', 'sync-agent', 'Data Plane velda-sync snapshot pull (releases:read)', 0)
ON CONFLICT (id) DO NOTHING;

INSERT INTO role_permissions (role_id, permission) VALUES
    ('role_admin', '*'),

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
    ('role_operator', 'releases:read'), ('role_operator', 'releases:rollback'),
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
    ('role_editor', 'releases:read'),
    ('role_editor', 'observability:metrics:read'), ('role_editor', 'observability:logs:read'),
    ('role_editor', 'observability:traces:read'), ('role_editor', 'observability:connections:read'),

    ('role_reviewer', 'listeners:read'), ('role_reviewer', 'upstreams:read'),
    ('role_reviewer', 'routes:read'), ('role_reviewer', 'plugins:read'),
    ('role_reviewer', 'etp:read'), ('role_reviewer', 'tls:read'),
    ('role_reviewer', 'config:export'), ('role_reviewer', 'config:validate'),
    ('role_reviewer', 'changes:read'), ('role_reviewer', 'changes:pr:comment'), ('role_reviewer', 'changes:pr:review'),
    ('role_reviewer', 'releases:read'),
    ('role_reviewer', 'observability:metrics:read'), ('role_reviewer', 'observability:logs:read'),
    ('role_reviewer', 'observability:traces:read'), ('role_reviewer', 'observability:connections:read'),
    ('role_reviewer', 'audit:read'),

    ('role_viewer', 'listeners:read'), ('role_viewer', 'upstreams:read'),
    ('role_viewer', 'routes:read'), ('role_viewer', 'plugins:read'),
    ('role_viewer', 'etp:read'), ('role_viewer', 'tls:read'),
    ('role_viewer', 'config:export'), ('role_viewer', 'changes:read'), ('role_viewer', 'releases:read'),
    ('role_viewer', 'observability:metrics:read'), ('role_viewer', 'observability:logs:read'),
    ('role_viewer', 'observability:traces:read'), ('role_viewer', 'observability:connections:read'),

    ('role_sync-agent', 'releases:read')
ON CONFLICT DO NOTHING;
