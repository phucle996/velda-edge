CREATE TABLE IF NOT EXISTS change_commits (
    id            TEXT PRIMARY KEY,
    author_id     TEXT NOT NULL,
    author_name   TEXT NOT NULL,
    base_revision BIGINT NOT NULL DEFAULT 0,
    mode          TEXT NOT NULL DEFAULT 'merge',
    message       TEXT NOT NULL,
    payload_json  JSONB NOT NULL,
    payload_hash  TEXT NOT NULL,
    summary       TEXT NOT NULL DEFAULT '',
    merged_pr_id  TEXT,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_change_commits_author ON change_commits (author_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_change_commits_author_unmerged ON change_commits (author_id, merged_pr_id, created_at);

CREATE TABLE IF NOT EXISTS change_requests (
    id               TEXT PRIMARY KEY,
    kind             TEXT NOT NULL DEFAULT 'commit_bundle',
    title            TEXT NOT NULL,
    description      TEXT NOT NULL DEFAULT '',
    status           TEXT NOT NULL DEFAULT 'open',
    mode             TEXT NOT NULL DEFAULT 'merge',
    base_revision    BIGINT NOT NULL DEFAULT 0,
    commit_ids_json  JSONB NOT NULL DEFAULT '[]'::jsonb,
    payload_json     JSONB NOT NULL DEFAULT '{}'::jsonb,
    payload_hash     TEXT NOT NULL DEFAULT '',
    diff_json        JSONB NOT NULL DEFAULT '{}'::jsonb,
    summary          TEXT NOT NULL DEFAULT '',
    author_id        TEXT NOT NULL,
    author_name      TEXT NOT NULL,
    reviewer_id      TEXT,
    reviewer_name    TEXT,
    review_comment   TEXT NOT NULL DEFAULT '',
    applied_revision BIGINT,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    reviewed_at      TIMESTAMPTZ,
    merged_at        TIMESTAMPTZ
);
CREATE INDEX IF NOT EXISTS idx_change_requests_status ON change_requests (status, created_at DESC);

CREATE TABLE IF NOT EXISTS pr_comments (
    id          BIGSERIAL PRIMARY KEY,
    pr_id       TEXT NOT NULL REFERENCES change_requests(id) ON DELETE CASCADE,
    author_id   TEXT NOT NULL,
    author_name TEXT NOT NULL,
    body        TEXT NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_pr_comments_pr ON pr_comments (pr_id, id ASC);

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
