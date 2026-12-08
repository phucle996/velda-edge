ALTER TABLE change_commits ADD COLUMN IF NOT EXISTS merged_pr_id TEXT;
CREATE INDEX IF NOT EXISTS idx_change_commits_author_unmerged
    ON change_commits(author_id, merged_pr_id, created_at);
