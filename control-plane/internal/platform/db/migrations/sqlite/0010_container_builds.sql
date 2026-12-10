CREATE TABLE IF NOT EXISTS container_builds (
    id              TEXT PRIMARY KEY,
    source_type     TEXT NOT NULL,
    language        TEXT NOT NULL,
    git_repo        TEXT NOT NULL DEFAULT '',
    git_ref         TEXT NOT NULL DEFAULT '',
    git_commit_sha  TEXT NOT NULL DEFAULT '',
    root_dir        TEXT NOT NULL DEFAULT '',
    build_cmd       TEXT NOT NULL DEFAULT '',
    status          TEXT NOT NULL,
    artifact_sha256 TEXT NOT NULL DEFAULT '',
    build_log       TEXT NOT NULL DEFAULT '',
    error           TEXT NOT NULL DEFAULT '',
    created_by      TEXT NOT NULL DEFAULT '',
    created_at      DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    finished_at     DATETIME
);

CREATE INDEX IF NOT EXISTS idx_container_builds_created_at ON container_builds (created_at DESC);
