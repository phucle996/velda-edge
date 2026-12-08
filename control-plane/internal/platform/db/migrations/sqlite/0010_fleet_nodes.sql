CREATE TABLE IF NOT EXISTS fleet_nodes (
    node_id          TEXT PRIMARY KEY,
    remote_ip        TEXT NOT NULL DEFAULT '',
    applied_revision INTEGER NOT NULL DEFAULT 0,
    config_hash      TEXT NOT NULL DEFAULT '',
    last_error       TEXT NOT NULL DEFAULT '',
    poll_count       INTEGER NOT NULL DEFAULT 1,
    last_seen_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX IF NOT EXISTS idx_fleet_nodes_seen ON fleet_nodes (last_seen_at);
