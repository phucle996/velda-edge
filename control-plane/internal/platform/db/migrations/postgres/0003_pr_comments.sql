-- Velda Edge Control Plane — PR Comments (PostgreSQL)

CREATE TABLE IF NOT EXISTS pr_comments (
    id          BIGSERIAL PRIMARY KEY,
    pr_id       TEXT NOT NULL REFERENCES change_requests(id) ON DELETE CASCADE,
    author_id   TEXT NOT NULL,
    author_name TEXT NOT NULL,
    body        TEXT NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_pr_comments_pr ON pr_comments (pr_id, id ASC);
