package commit

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"sort"
	"strings"

	"github.com/phucle/velda-edge/control-plane/internal/changeops"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
)

type Repository struct {
	store *db.Store
}

func NewRepository(store *db.Store) *Repository {
	return &Repository{store: store}
}

func (r *Repository) Insert(ctx context.Context, id, authorID, authorName string, baseRev uint64, mode, message, payloadJSON, payloadHash, summary string) (*changeops.Commit, error) {
	var c changeops.Commit
	err := r.store.QueryRow(ctx, `
		INSERT INTO change_commits (id, author_id, author_name, base_revision, mode, message, payload_json, payload_hash, summary)
		VALUES (?,?,?,?,?,?,?,?,?)
		RETURNING id, author_id, author_name, base_revision, mode, message, payload_json, payload_hash, summary, merged_pr_id, created_at
	`, id, authorID, authorName, baseRev, mode, message, payloadJSON, payloadHash, summary).Scan(
		&c.ID, &c.AuthorID, &c.AuthorName, &c.BaseRevision, &c.Mode, &c.Message,
		db.ScanJSON(&c.Payload), &c.PayloadHash, &c.Summary, &c.MergedPRID, db.ScanTime(&c.CreatedAt),
	)
	if err != nil {
		return nil, errx.Internal("create commit", err)
	}
	c.Payload = secretbox.RedactJSON(c.Payload, secretbox.AllConfigSecretKeys())
	return &c, nil
}

func (r *Repository) List(ctx context.Context, authorID string, unmergedOnly bool) ([]changeops.Commit, error) {
	unmergedFlag := 0
	if unmergedOnly {
		unmergedFlag = 1
	}
	rows, err := r.store.Query(ctx, `
		SELECT id, author_id, author_name, base_revision, mode, message, payload_json, payload_hash, summary, merged_pr_id, created_at
		FROM change_commits
		WHERE (? = '' OR author_id = ?)
		  AND (? = 0 OR merged_pr_id IS NULL)
		ORDER BY created_at DESC LIMIT 200
	`, authorID, authorID, unmergedFlag)
	if err != nil {
		return nil, errx.Internal("list commits", err)
	}
	defer func() { _ = rows.Close() }()
	var out []changeops.Commit
	for rows.Next() {
		var c changeops.Commit
		if err := rows.Scan(
			&c.ID, &c.AuthorID, &c.AuthorName, &c.BaseRevision, &c.Mode, &c.Message,
			db.ScanJSON(&c.Payload), &c.PayloadHash, &c.Summary, &c.MergedPRID, db.ScanTime(&c.CreatedAt),
		); err != nil {
			return nil, errx.Internal("scan commit", err)
		}
		c.Payload = secretbox.RedactJSON(c.Payload, secretbox.AllConfigSecretKeys())
		out = append(out, c)
	}
	if out == nil {
		out = []changeops.Commit{}
	}
	return out, nil
}

func (r *Repository) Get(ctx context.Context, id string) (*changeops.Commit, error) {
	var c changeops.Commit
	err := r.store.QueryRow(ctx, `
		SELECT id, author_id, author_name, base_revision, mode, message, payload_json, payload_hash, summary, merged_pr_id, created_at
		FROM change_commits WHERE id = ?
	`, id).Scan(
		&c.ID, &c.AuthorID, &c.AuthorName, &c.BaseRevision, &c.Mode, &c.Message,
		db.ScanJSON(&c.Payload), &c.PayloadHash, &c.Summary, &c.MergedPRID, db.ScanTime(&c.CreatedAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("commit_not_found", fmt.Sprintf("commit %q not found", id))
	}
	if err != nil {
		return nil, errx.Internal("get commit", err)
	}
	c.Payload = secretbox.RedactJSON(c.Payload, secretbox.AllConfigSecretKeys())
	return &c, nil
}

func (r *Repository) Delete(ctx context.Context, id string) error {
	res, err := r.store.Exec(ctx, `DELETE FROM change_commits WHERE id = ?`, id)
	if err != nil {
		return errx.Internal("delete commit", err)
	}
	if affected, _ := res.RowsAffected(); affected == 0 {
		return errx.NotFound("commit_not_found", fmt.Sprintf("commit %q not found", id))
	}
	return nil
}

func (r *Repository) LoadRawByIDs(ctx context.Context, commitIDs []string) ([]changeops.Commit, []changeops.CommitPayloadPart, error) {
	type loaded struct {
		commit changeops.Commit
		part   changeops.CommitPayloadPart
	}
	seen := make(map[string]bool, len(commitIDs))
	items := make([]loaded, 0, len(commitIDs))
	for _, cid := range commitIDs {
		cid = strings.TrimSpace(cid)
		if cid == "" || seen[cid] {
			continue
		}
		seen[cid] = true
		var c changeops.Commit
		var raw json.RawMessage
		err := r.store.QueryRow(ctx, `
			SELECT id, author_id, author_name, base_revision, mode, message, payload_json, payload_hash, summary, merged_pr_id, created_at
			FROM change_commits WHERE id = ?
		`, cid).Scan(
			&c.ID, &c.AuthorID, &c.AuthorName, &c.BaseRevision, &c.Mode, &c.Message,
			db.ScanJSON(&raw), &c.PayloadHash, &c.Summary, &c.MergedPRID, db.ScanTime(&c.CreatedAt),
		)
		if errors.Is(err, sql.ErrNoRows) {
			return nil, nil, errx.NotFound("commit_not_found", fmt.Sprintf("commit %q not found", cid))
		}
		if err != nil {
			return nil, nil, errx.Internal("load commit", err)
		}
		part := changeops.CommitPayloadPart{Mode: c.Mode, Payload: raw}
		c.Payload = secretbox.RedactJSON(raw, secretbox.AllConfigSecretKeys())
		items = append(items, loaded{commit: c, part: part})
	}
	sort.SliceStable(items, func(i, j int) bool {
		return items[i].commit.CreatedAt.Before(items[j].commit.CreatedAt)
	})
	commits := make([]changeops.Commit, len(items))
	parts := make([]changeops.CommitPayloadPart, len(items))
	for i, it := range items {
		commits[i] = it.commit
		parts[i] = it.part
	}
	return commits, parts, nil
}

func (r *Repository) ListUnmergedPartsByAuthor(ctx context.Context, authorID string) ([]changeops.CommitPayloadPart, error) {
	rows, err := r.store.Query(ctx, `
		SELECT mode, payload_json
		FROM change_commits
		WHERE author_id = ? AND merged_pr_id IS NULL
		ORDER BY created_at ASC, id ASC
	`, authorID)
	if err != nil {
		return nil, errx.Internal("load actor commits", err)
	}
	defer func() { _ = rows.Close() }()
	var parts []changeops.CommitPayloadPart
	for rows.Next() {
		var p changeops.CommitPayloadPart
		if err := rows.Scan(&p.Mode, db.ScanJSON(&p.Payload)); err != nil {
			return nil, errx.Internal("scan actor commit", err)
		}
		parts = append(parts, p)
	}
	return parts, nil
}

func (r *Repository) MarkMerged(ctx context.Context, prID string, commitIDs []string) {
	for _, cid := range commitIDs {
		_, _ = r.store.Exec(ctx, `UPDATE change_commits SET merged_pr_id = ? WHERE id = ? AND merged_pr_id IS NULL`, prID, cid)
	}
}
