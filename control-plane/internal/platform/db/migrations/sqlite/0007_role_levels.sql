ALTER TABLE roles ADD COLUMN level INTEGER NOT NULL DEFAULT 10;

UPDATE roles SET level = 0 WHERE id = 'role_admin' OR name = 'admin';
UPDATE roles SET level = 2 WHERE id = 'role_operator' OR name = 'operator';
UPDATE roles SET level = 3 WHERE id = 'role_editor' OR name = 'editor';
UPDATE roles SET level = 3 WHERE id = 'role_reviewer' OR name = 'reviewer';
UPDATE roles SET level = 4 WHERE id = 'role_viewer' OR name = 'viewer';
UPDATE roles SET level = 5 WHERE id = 'role_sync-agent' OR name = 'sync-agent';

ALTER TABLE api_tokens ADD COLUMN level INTEGER NOT NULL DEFAULT 1 CHECK (level >= 1);

UPDATE api_tokens
SET level = COALESCE(
    (SELECT MIN(ro.level) + 1
     FROM users u
     JOIN roles ro ON ro.name = u.role
     WHERE u.username = api_tokens.created_by),
    1
);
