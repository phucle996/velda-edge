ALTER TABLE etps ADD COLUMN IF NOT EXISTS connection_key TEXT NOT NULL DEFAULT '';
ALTER TABLE etps ADD COLUMN IF NOT EXISTS connection_secret TEXT NOT NULL DEFAULT '';
CREATE INDEX IF NOT EXISTS idx_etps_connection_key ON etps (connection_key);
