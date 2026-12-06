ALTER TABLE api_tokens ADD COLUMN IF NOT EXISTS role TEXT NOT NULL DEFAULT 'viewer';
UPDATE api_tokens SET role = CASE WHEN scope = 'sync' THEN 'sync-agent' ELSE 'admin' END;
