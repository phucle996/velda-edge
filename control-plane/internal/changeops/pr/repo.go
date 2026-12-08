package pr

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"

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

func (r *Repository) Insert(ctx context.Context, id, kind, title, desc, mode string, baseRev uint64, commitIDsJSON, payloadJSON, payloadHash, diffJSON, summary, authorID, authorName string) (*changeops.ChangeRequest, error) {
	var pr changeops.ChangeRequest
	var cidsRaw json.RawMessage
	err := r.store.QueryRow(ctx, `
		INSERT INTO change_requests (
			id, kind, title, description, status, mode, base_revision,
			commit_ids_json, payload_json, payload_hash, diff_json, summary,
			author_id, author_name
		) VALUES (?,?,?,?,'open',?,?,?,?,?,?,?,?,?)
		RETURNING id, kind, title, description, status, mode, base_revision,
		          commit_ids_json, payload_json, payload_hash, diff_json, summary,
		          author_id, author_name, reviewer_id, reviewer_name, review_comment,
		          applied_revision, created_at, updated_at, reviewed_at, merged_at
	`, id, kind, title, desc, mode, baseRev,
		commitIDsJSON, payloadJSON, payloadHash, diffJSON, summary,
		authorID, authorName,
	).Scan(
		&pr.ID, &pr.Kind, &pr.Title, &pr.Description, &pr.Status, &pr.Mode, &pr.BaseRevision,
		db.ScanJSON(&cidsRaw), db.ScanJSON(&pr.Payload), &pr.PayloadHash, db.ScanJSON(&pr.Diff), &pr.Summary,
		&pr.AuthorID, &pr.AuthorName, &pr.ReviewerID, &pr.ReviewerName, &pr.ReviewComment,
		&pr.AppliedRevision, db.ScanTime(&pr.CreatedAt), db.ScanTime(&pr.UpdatedAt), db.ScanNullTime(&pr.ReviewedAt), db.ScanNullTime(&pr.MergedAt),
	)
	if err != nil {
		return nil, errx.Internal("create change request", err)
	}
	_ = json.Unmarshal(cidsRaw, &pr.CommitIDs)
	pr.Payload = secretbox.RedactJSON(pr.Payload, secretbox.AllConfigSecretKeys())
	pr.Diff = secretbox.RedactJSON(pr.Diff, secretbox.AllConfigSecretKeys())
	return &pr, nil
}

func (r *Repository) List(ctx context.Context, status string) ([]changeops.ChangeRequest, error) {
	rows, err := r.store.Query(ctx, `
		SELECT cr.id, cr.kind, cr.title, cr.description, cr.status, cr.mode, cr.base_revision,
		       cr.commit_ids_json, cr.payload_json, cr.payload_hash, cr.diff_json, cr.summary,
		       cr.author_id, cr.author_name, cr.reviewer_id, cr.reviewer_name, cr.review_comment,
		       cr.applied_revision,
		       (SELECT COUNT(*) FROM pr_comments pc WHERE pc.pr_id = cr.id) AS comment_count,
		       cr.created_at, cr.updated_at, cr.reviewed_at, cr.merged_at
		FROM change_requests cr
		WHERE (? = '' OR cr.status = ?)
		ORDER BY cr.created_at DESC LIMIT 100
	`, status, status)
	if err != nil {
		return nil, errx.Internal("list change requests", err)
	}
	defer func() { _ = rows.Close() }()
	var out []changeops.ChangeRequest
	for rows.Next() {
		var pr changeops.ChangeRequest
		var cidsRaw json.RawMessage
		if err := rows.Scan(
			&pr.ID, &pr.Kind, &pr.Title, &pr.Description, &pr.Status, &pr.Mode, &pr.BaseRevision,
			db.ScanJSON(&cidsRaw), db.ScanJSON(&pr.Payload), &pr.PayloadHash, db.ScanJSON(&pr.Diff), &pr.Summary,
			&pr.AuthorID, &pr.AuthorName, &pr.ReviewerID, &pr.ReviewerName, &pr.ReviewComment,
			&pr.AppliedRevision, &pr.CommentCount,
			db.ScanTime(&pr.CreatedAt), db.ScanTime(&pr.UpdatedAt), db.ScanNullTime(&pr.ReviewedAt), db.ScanNullTime(&pr.MergedAt),
		); err != nil {
			return nil, errx.Internal("scan change request", err)
		}
		_ = json.Unmarshal(cidsRaw, &pr.CommitIDs)
		pr.Payload = secretbox.RedactJSON(pr.Payload, secretbox.AllConfigSecretKeys())
		pr.Diff = secretbox.RedactJSON(pr.Diff, secretbox.AllConfigSecretKeys())
		out = append(out, pr)
	}
	if out == nil {
		out = []changeops.ChangeRequest{}
	}
	return out, nil
}

func (r *Repository) GetRaw(ctx context.Context, id string) (*changeops.ChangeRequest, error) {
	var pr changeops.ChangeRequest
	var cidsRaw json.RawMessage
	err := r.store.QueryRow(ctx, `
		SELECT cr.id, cr.kind, cr.title, cr.description, cr.status, cr.mode, cr.base_revision,
		       cr.commit_ids_json, cr.payload_json, cr.payload_hash, cr.diff_json, cr.summary,
		       cr.author_id, cr.author_name, cr.reviewer_id, cr.reviewer_name, cr.review_comment,
		       cr.applied_revision,
		       (SELECT COUNT(*) FROM pr_comments pc WHERE pc.pr_id = cr.id) AS comment_count,
		       cr.created_at, cr.updated_at, cr.reviewed_at, cr.merged_at
		FROM change_requests cr WHERE cr.id = ?
	`, id).Scan(
		&pr.ID, &pr.Kind, &pr.Title, &pr.Description, &pr.Status, &pr.Mode, &pr.BaseRevision,
		db.ScanJSON(&cidsRaw), db.ScanJSON(&pr.Payload), &pr.PayloadHash, db.ScanJSON(&pr.Diff), &pr.Summary,
		&pr.AuthorID, &pr.AuthorName, &pr.ReviewerID, &pr.ReviewerName, &pr.ReviewComment,
		&pr.AppliedRevision, &pr.CommentCount,
		db.ScanTime(&pr.CreatedAt), db.ScanTime(&pr.UpdatedAt), db.ScanNullTime(&pr.ReviewedAt), db.ScanNullTime(&pr.MergedAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("pr_not_found", fmt.Sprintf("change request %q not found", id))
	}
	if err != nil {
		return nil, errx.Internal("get change request", err)
	}
	_ = json.Unmarshal(cidsRaw, &pr.CommitIDs)
	return &pr, nil
}

func (r *Repository) Get(ctx context.Context, id string) (*changeops.ChangeRequest, error) {
	pr, err := r.GetRaw(ctx, id)
	if err != nil {
		return nil, err
	}
	pr.Payload = secretbox.RedactJSON(pr.Payload, secretbox.AllConfigSecretKeys())
	pr.Diff = secretbox.RedactJSON(pr.Diff, secretbox.AllConfigSecretKeys())
	return pr, nil
}

func (r *Repository) ListComments(ctx context.Context, prID string) ([]changeops.PRComment, error) {
	rows, err := r.store.Query(ctx, `
		SELECT id, pr_id, author_id, author_name, body, created_at
		FROM pr_comments WHERE pr_id = ? ORDER BY id ASC
	`, prID)
	if err != nil {
		return nil, errx.Internal("list pr comments", err)
	}
	defer func() { _ = rows.Close() }()
	var out []changeops.PRComment
	for rows.Next() {
		var cm changeops.PRComment
		if err := rows.Scan(&cm.ID, &cm.PRID, &cm.AuthorID, &cm.AuthorName, &cm.Body, db.ScanTime(&cm.CreatedAt)); err != nil {
			return nil, errx.Internal("scan pr comment", err)
		}
		out = append(out, cm)
	}
	if out == nil {
		out = []changeops.PRComment{}
	}
	return out, nil
}

func (r *Repository) InsertComment(ctx context.Context, prID, authorID, authorName, body string) (*changeops.PRComment, error) {
	var cm changeops.PRComment
	err := r.store.QueryRow(ctx, `
		INSERT INTO pr_comments (pr_id, author_id, author_name, body)
		VALUES (?, ?, ?, ?)
		RETURNING id, pr_id, author_id, author_name, body, created_at
	`, prID, authorID, authorName, body).Scan(
		&cm.ID, &cm.PRID, &cm.AuthorID, &cm.AuthorName, &cm.Body, db.ScanTime(&cm.CreatedAt),
	)
	if err != nil {
		return nil, errx.Internal("add pr comment", err)
	}
	return &cm, nil
}

func (r *Repository) UpdateRebaseCAS(ctx context.Context, id, expectStatus string, expectBaseRev, newBaseRev uint64, payloadJSON, payloadHash, diffJSON, summary string) error {
	now := r.store.NowArg()
	res, err := r.store.Exec(ctx, `
		UPDATE change_requests
		SET status = 'open',
		    base_revision = ?,
		    payload_json = ?,
		    payload_hash = ?,
		    diff_json = ?,
		    summary = ?,
		    reviewer_id = NULL,
		    reviewer_name = NULL,
		    review_comment = '',
		    reviewed_at = NULL,
		    updated_at = ?
		WHERE id = ? AND status = ? AND base_revision = ?
	`, newBaseRev, payloadJSON, payloadHash, diffJSON, summary, now, id, expectStatus, expectBaseRev)
	if err != nil {
		return errx.Internal("rebase change request", err)
	}
	if affected, _ := res.RowsAffected(); affected == 0 {
		return errx.Conflict("pr_state_changed", "change request was updated concurrently by another user; refresh and try again", nil)
	}
	return nil
}

func (r *Repository) UpdateReviewCAS(ctx context.Context, id, nextStatus, reviewerID, reviewerName, comment string) error {
	now := r.store.NowArg()
	res, err := r.store.Exec(ctx, `
		UPDATE change_requests
		SET status = ?, reviewer_id = ?, reviewer_name = ?, review_comment = ?,
		    reviewed_at = ?, updated_at = ?
		WHERE id = ? AND status = 'open'
	`, nextStatus, reviewerID, reviewerName, comment, now, now, id)
	if err != nil {
		return errx.Internal("update PR review", err)
	}
	if affected, _ := res.RowsAffected(); affected == 0 {
		return errx.Conflict("pr_state_changed", "change request was already reviewed, rebased, or updated concurrently", nil)
	}
	return nil
}

func (r *Repository) ClaimMergeLocked(ctx context.Context, id string, baseRev uint64) error {
	return r.store.WithReleaseLock(ctx, func(tx *db.Tx) error {
		var maxRev uint64
		if err := tx.QueryRow(ctx, `SELECT COALESCE(MAX(revision), 0) FROM releases`).Scan(&maxRev); err != nil {
			return errx.Internal("read live revision", err)
		}
		if maxRev > baseRev {
			return errx.Conflict(
				"stale_pr_base",
				fmt.Sprintf("change request base revision (%d) is behind live revision (%d); rebase and re-approve before merging", baseRev, maxRev),
				nil,
			)
		}
		var mergingCount int
		if err := tx.QueryRow(ctx, `SELECT COUNT(*) FROM change_requests WHERE status = 'merging'`).Scan(&mergingCount); err != nil {
			return errx.Internal("check active merge", err)
		}
		if mergingCount > 0 {
			return errx.Conflict("merge_in_progress", "another change request is currently merging; refresh and retry", nil)
		}
		now := r.store.NowArg()
		claimRes, err := tx.Exec(ctx, `
			UPDATE change_requests SET status = 'merging', updated_at = ?
			WHERE id = ? AND status = 'approved'
		`, now, id)
		if err != nil {
			return errx.Internal("claim PR merge", err)
		}
		if affected, _ := claimRes.RowsAffected(); affected == 0 {
			return errx.Conflict("pr_not_approved", "change request is no longer in 'approved' state (already merging or merged)", nil)
		}
		return nil
	})
}

func (r *Repository) RevertMergeClaim(ctx context.Context, id string) {
	_, _ = r.store.Exec(ctx, `UPDATE change_requests SET status = 'approved', updated_at = ? WHERE id = ? AND status = 'merging'`, r.store.NowArg(), id)
}

func (r *Repository) MarkMerged(ctx context.Context, id string, appliedRev uint64) error {
	mergedAt := r.store.NowArg()
	_, err := r.store.Exec(ctx, `
		UPDATE change_requests
		SET status = 'merged', applied_revision = ?, merged_at = ?, updated_at = ?
		WHERE id = ?
	`, appliedRev, mergedAt, mergedAt, id)
	if err != nil {
		return errx.Internal("mark PR merged", err)
	}
	return nil
}
