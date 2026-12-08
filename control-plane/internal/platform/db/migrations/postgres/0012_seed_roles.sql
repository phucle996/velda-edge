INSERT INTO roles (id, name, description, is_system) VALUES
    ('role_admin',      'admin',      'Full administrative access to all control plane resources', TRUE),
    ('role_operator',   'operator',   'Manage gateway config, PR lifecycle, releases, observability, and audit logs', FALSE),
    ('role_editor',     'editor',     'Edit gateway config, author commits/PRs, and read observability signals', FALSE),
    ('role_reviewer',   'reviewer',   'Review PRs, inspect gateway config, audit logs, and observability signals', FALSE),
    ('role_viewer',     'viewer',     'Read-only access to gateway config, releases, and observability signals', FALSE),
    ('role_sync-agent', 'sync-agent', 'Data Plane velda-sync snapshot pull (releases:read)', FALSE)
ON CONFLICT (id) DO NOTHING;

INSERT INTO role_permissions (role_id, permission) VALUES
    -- admin (protected system role)
    ('role_admin', '*'),

    -- operator (starter custom role — editable/deletable)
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

    -- editor (starter custom role — editable/deletable)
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

    -- reviewer (starter custom role — editable/deletable)
    ('role_reviewer', 'listeners:read'), ('role_reviewer', 'upstreams:read'),
    ('role_reviewer', 'routes:read'), ('role_reviewer', 'plugins:read'),
    ('role_reviewer', 'etp:read'), ('role_reviewer', 'tls:read'),
    ('role_reviewer', 'config:export'), ('role_reviewer', 'config:validate'),
    ('role_reviewer', 'changes:read'), ('role_reviewer', 'changes:pr:comment'), ('role_reviewer', 'changes:pr:review'),
    ('role_reviewer', 'releases:read'),
    ('role_reviewer', 'observability:metrics:read'), ('role_reviewer', 'observability:logs:read'),
    ('role_reviewer', 'observability:traces:read'), ('role_reviewer', 'observability:connections:read'),
    ('role_reviewer', 'audit:read'),

    -- viewer (starter custom role — editable/deletable)
    ('role_viewer', 'listeners:read'), ('role_viewer', 'upstreams:read'),
    ('role_viewer', 'routes:read'), ('role_viewer', 'plugins:read'),
    ('role_viewer', 'etp:read'), ('role_viewer', 'tls:read'),
    ('role_viewer', 'config:export'), ('role_viewer', 'changes:read'), ('role_viewer', 'releases:read'),
    ('role_viewer', 'observability:metrics:read'), ('role_viewer', 'observability:logs:read'),
    ('role_viewer', 'observability:traces:read'), ('role_viewer', 'observability:connections:read'),

    -- sync-agent (starter custom role — editable/deletable)
    ('role_sync-agent', 'releases:read')
ON CONFLICT DO NOTHING;
