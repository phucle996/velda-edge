ALTER TABLE routes ADD COLUMN etp_id TEXT NOT NULL DEFAULT '';
CREATE INDEX IF NOT EXISTS idx_routes_etp ON routes (etp_id);
