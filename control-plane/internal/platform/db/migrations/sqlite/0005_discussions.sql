-- Velda Edge Control Plane — Discussions (SQLite)

CREATE TABLE IF NOT EXISTS discussions (
    id           TEXT PRIMARY KEY,
    title        TEXT NOT NULL,
    body         TEXT NOT NULL DEFAULT '',
    status       TEXT NOT NULL DEFAULT 'open',
    labels_json  TEXT NOT NULL DEFAULT '[]',
    linked_pr_id TEXT,
    author_id    TEXT NOT NULL,
    author_name  TEXT NOT NULL,
    created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    closed_at    TEXT
);
CREATE INDEX IF NOT EXISTS idx_discussions_status ON discussions (status, updated_at DESC);

CREATE TABLE IF NOT EXISTS discussion_comments (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    discussion_id TEXT NOT NULL REFERENCES discussions(id) ON DELETE CASCADE,
    author_id     TEXT NOT NULL,
    author_name   TEXT NOT NULL,
    body          TEXT NOT NULL,
    created_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX IF NOT EXISTS idx_discussion_comments_disc ON discussion_comments (discussion_id, id ASC);
