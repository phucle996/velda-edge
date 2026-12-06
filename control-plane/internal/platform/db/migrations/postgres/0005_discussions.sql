-- Velda Edge Control Plane — Discussions (PostgreSQL)

CREATE TABLE IF NOT EXISTS discussions (
    id           TEXT PRIMARY KEY,
    title        TEXT NOT NULL,
    body         TEXT NOT NULL DEFAULT '',
    status       TEXT NOT NULL DEFAULT 'open',
    labels_json  JSONB NOT NULL DEFAULT '[]'::jsonb,
    linked_pr_id TEXT,
    author_id    TEXT NOT NULL,
    author_name  TEXT NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at   TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    closed_at    TIMESTAMPTZ
);
CREATE INDEX IF NOT EXISTS idx_discussions_status ON discussions (status, updated_at DESC);

CREATE TABLE IF NOT EXISTS discussion_comments (
    id            BIGSERIAL PRIMARY KEY,
    discussion_id TEXT NOT NULL REFERENCES discussions(id) ON DELETE CASCADE,
    author_id     TEXT NOT NULL,
    author_name   TEXT NOT NULL,
    body          TEXT NOT NULL,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_discussion_comments_disc ON discussion_comments (discussion_id, id ASC);
