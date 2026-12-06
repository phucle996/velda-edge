-- Velda Edge Control Plane — PR Comments (SQLite)

CREATE TABLE IF NOT EXISTS pr_comments (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    pr_id       TEXT NOT NULL REFERENCES change_requests(id) ON DELETE CASCADE,
    author_id   TEXT NOT NULL,
    author_name TEXT NOT NULL,
    body        TEXT NOT NULL,
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX IF NOT EXISTS idx_pr_comments_pr ON pr_comments (pr_id, id ASC);
