package changeops

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"sort"
	"strings"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/configops"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
)

type Repository struct {
	store    *db.Store
	secrets  *secretbox.Box
	dpSealer *secretbox.DPSealer
}

func NewRepository(store *db.Store, secrets *secretbox.Box, dpSealer *secretbox.DPSealer) *Repository {
	return &Repository{store: store, secrets: secrets, dpSealer: dpSealer}
}

func (r *Repository) ApplyImportToWorkingDraft(base syncbranch.WorkingDraft, req configops.ImportRequest, appliedAt ...time.Time) (syncbranch.WorkingDraft, error) {
	return applyImportToWorkingDraft(base, req, r.dpSealer, r.secrets, appliedAt...)
}

func (r *Repository) SealResourceImport(wsPrev syncbranch.WorkingDraft, req *configops.ImportRequest) error {
	for i := range req.Upstreams {
		var existingTLS json.RawMessage
		for _, it := range wsPrev.Upstreams {
			if it.ID == req.Upstreams[i].ID {
				existingTLS = it.TLS
				break
			}
		}
		var err error
		req.Upstreams[i].TLS, err = secretbox.SealDPJSON(r.dpSealer, r.secrets, req.Upstreams[i].TLS, existingTLS, secretbox.TLSSecretKeys, secretbox.AADUpstream(req.Upstreams[i].ID))
		if err != nil {
			return errx.Internal("seal upstream tls", err)
		}
	}
	for i := range req.Containers {
		var existingCfg json.RawMessage
		for _, it := range wsPrev.Containers {
			if it.ID == req.Containers[i].ID {
				existingCfg = it.Config
				break
			}
		}
		var err error
		req.Containers[i].Config, err = secretbox.SealDPJSON(r.dpSealer, r.secrets, req.Containers[i].Config, existingCfg, secretbox.ContainerSecretKeys, secretbox.AADContainer(req.Containers[i].ID))
		if err != nil {
			return errx.Internal("seal container config", err)
		}
	}
	for i := range req.Plugins {
		var existingCfg json.RawMessage
		for _, it := range wsPrev.Plugins {
			if it.ID == req.Plugins[i].ID {
				existingCfg = it.Config
				break
			}
		}
		var err error
		req.Plugins[i].Config, err = secretbox.SealDPJSON(r.dpSealer, r.secrets, req.Plugins[i].Config, existingCfg, secretbox.PluginSecretKeys(req.Plugins[i].Kind), secretbox.AADPlugin(req.Plugins[i].ID))
		if err != nil {
			return errx.Internal("seal plugin config", err)
		}
	}
	for i := range req.TLS {
		var existingKey string
		for _, it := range wsPrev.TLS {
			if it.ID == req.TLS[i].ID {
				existingKey = it.KeyPEM
				break
			}
		}
		var err error
		req.TLS[i].KeyPEM, err = secretbox.SealDPString(r.dpSealer, r.secrets, req.TLS[i].KeyPEM, existingKey, secretbox.AADTLS(req.TLS[i].ID))
		if err != nil {
			return errx.Internal("seal tls key", err)
		}
	}
	for i := range req.ETPs {
		var existingTLS, existingSettings json.RawMessage
		var existingConnKey, existingConnSecret string
		for _, it := range wsPrev.ETPs {
			if it.ID == req.ETPs[i].ID {
				existingTLS = it.TLS
				existingSettings = it.Settings
				existingConnKey = it.ConnectionKey
				existingConnSecret = it.ConnectionSecret
				break
			}
		}
		var err error
		aad := secretbox.AADETP(req.ETPs[i].ID)
		req.ETPs[i].TLS, err = secretbox.SealDPJSON(r.dpSealer, r.secrets, req.ETPs[i].TLS, existingTLS, secretbox.TLSSecretKeys, aad)
		if err != nil {
			return errx.Internal("seal etp tls", err)
		}
		req.ETPs[i].Settings, err = secretbox.SealDPJSON(r.dpSealer, r.secrets, req.ETPs[i].Settings, existingSettings, secretbox.ETPSecretKeys, aad)
		if err != nil {
			return errx.Internal("seal etp settings", err)
		}
		if strings.TrimSpace(req.ETPs[i].ConnectionKey) == "" {
			req.ETPs[i].ConnectionKey = existingConnKey
		}
		req.ETPs[i].ConnectionSecret, err = secretbox.SealDPString(r.dpSealer, r.secrets, req.ETPs[i].ConnectionSecret, existingConnSecret, aad)
		if err != nil {
			return errx.Internal("seal etp connection_secret", err)
		}
	}
	return nil
}

func (r *Repository) InsertCommit(ctx context.Context, id, authorID, authorName string, baseRev uint64, mode, message string, canonical []byte, payloadHash, summary string) (*Commit, error) {
	var c Commit
	err := r.store.QueryRow(ctx, `
		INSERT INTO change_commits (id, author_id, author_name, base_revision, mode, message, payload_json, payload_hash, summary)
		VALUES (?,?,?,?,?,?,?,?,?)
		RETURNING id, author_id, author_name, base_revision, mode, message, payload_json, payload_hash, summary, merged_pr_id, created_at
	`, id, authorID, authorName, baseRev, mode, message, string(canonical), payloadHash, summary).Scan(
		&c.ID, &c.AuthorID, &c.AuthorName, &c.BaseRevision, &c.Mode, &c.Message,
		db.ScanJSON(&c.Payload), &c.PayloadHash, &c.Summary, &c.MergedPRID, db.ScanTime(&c.CreatedAt),
	)
	if err != nil {
		return nil, errx.Internal("create commit", err)
	}
	c.Payload = secretbox.RedactJSON(c.Payload, secretbox.AllConfigSecretKeys())
	return &c, nil
}

func (r *Repository) ListCommits(ctx context.Context, authorID string, unmergedOnly bool) ([]Commit, error) {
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
	out := []Commit{}
	for rows.Next() {
		var c Commit
		if err := rows.Scan(
			&c.ID, &c.AuthorID, &c.AuthorName, &c.BaseRevision, &c.Mode, &c.Message,
			db.ScanJSON(&c.Payload), &c.PayloadHash, &c.Summary, &c.MergedPRID, db.ScanTime(&c.CreatedAt),
		); err != nil {
			return nil, errx.Internal("scan commit", err)
		}
		c.Payload = secretbox.RedactJSON(c.Payload, secretbox.AllConfigSecretKeys())
		out = append(out, c)
	}
	if err := rows.Err(); err != nil {
		return nil, errx.Internal("iterate commits", err)
	}
	return out, nil
}

func (r *Repository) GetCommit(ctx context.Context, id string) (*Commit, error) {
	var c Commit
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

func (r *Repository) LoadCommitsRaw(ctx context.Context, commitIDs []string) ([]Commit, []commitPayloadPart, error) {
	seen := make(map[string]struct{}, len(commitIDs))
	unique := make([]string, 0, len(commitIDs))
	for _, cid := range commitIDs {
		cid = strings.TrimSpace(cid)
		if cid == "" {
			continue
		}
		if _, dup := seen[cid]; dup {
			continue
		}
		seen[cid] = struct{}{}
		unique = append(unique, cid)
	}
	if len(unique) == 0 {
		return []Commit{}, []commitPayloadPart{}, nil
	}

	cond, args := db.MatchIn("id", unique)
	rows, err := r.store.Query(ctx, `
		SELECT id, author_id, author_name, base_revision, mode, message, payload_json, payload_hash, summary, merged_pr_id, created_at
		FROM change_commits WHERE `+cond+` ORDER BY created_at ASC, id ASC
	`, args...)
	if err != nil {
		return nil, nil, errx.Internal("load commits", err)
	}
	defer func() { _ = rows.Close() }()

	type loaded struct {
		commit Commit
		part   commitPayloadPart
	}
	byID := make(map[string]loaded, len(unique))
	for rows.Next() {
		var c Commit
		var raw json.RawMessage
		if err := rows.Scan(
			&c.ID, &c.AuthorID, &c.AuthorName, &c.BaseRevision, &c.Mode, &c.Message,
			db.ScanJSON(&raw), &c.PayloadHash, &c.Summary, &c.MergedPRID, db.ScanTime(&c.CreatedAt),
		); err != nil {
			return nil, nil, errx.Internal("scan commit", err)
		}
		part := commitPayloadPart{Mode: c.Mode, Payload: raw}
		c.Payload = secretbox.RedactJSON(raw, secretbox.AllConfigSecretKeys())
		byID[c.ID] = loaded{commit: c, part: part}
	}
	if err := rows.Err(); err != nil {
		return nil, nil, errx.Internal("iterate commits", err)
	}
	items := make([]loaded, 0, len(unique))
	for _, cid := range unique {
		it, ok := byID[cid]
		if !ok {
			return nil, nil, errx.NotFound("commit_not_found", fmt.Sprintf("commit %q not found", cid))
		}
		items = append(items, it)
	}
	sort.SliceStable(items, func(i, j int) bool {
		return items[i].commit.CreatedAt.Before(items[j].commit.CreatedAt)
	})
	commits := make([]Commit, len(items))
	parts := make([]commitPayloadPart, len(items))
	for i, it := range items {
		commits[i] = it.commit
		parts[i] = it.part
	}
	return commits, parts, nil
}

func (r *Repository) LoadActorCommitParts(ctx context.Context, authorID string) ([]commitPayloadPart, error) {
	rows, err := r.store.Query(ctx, `
		SELECT mode, payload_json, created_at
		FROM change_commits
		WHERE author_id = ? AND merged_pr_id IS NULL
		ORDER BY created_at ASC, id ASC
	`, authorID)
	if err != nil {
		return nil, errx.Internal("load actor commits", err)
	}
	defer func() { _ = rows.Close() }()

	var parts []commitPayloadPart
	for rows.Next() {
		var p commitPayloadPart
		if err := rows.Scan(&p.Mode, db.ScanJSON(&p.Payload), db.ScanTime(&p.CreatedAt)); err != nil {
			return nil, errx.Internal("scan actor commit", err)
		}
		parts = append(parts, p)
	}
	if err := rows.Err(); err != nil {
		return nil, errx.Internal("iterate actor commits", err)
	}
	return parts, nil
}

func (r *Repository) DeleteUnmergedCommit(ctx context.Context, id string) error {
	res, err := r.store.Exec(ctx, `DELETE FROM change_commits WHERE id = ? AND merged_pr_id IS NULL`, id)
	if err != nil {
		return errx.Internal("delete commit", err)
	}
	if affected, _ := res.RowsAffected(); affected == 0 {
		return errx.Conflict("commit_already_merged", "commit was merged concurrently and can no longer be deleted", nil)
	}
	return nil
}

func (r *Repository) GetPRRaw(ctx context.Context, id string) (*ChangeRequest, error) {
	var pr ChangeRequest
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

func (r *Repository) ListPRs(ctx context.Context, status string) ([]ChangeRequest, error) {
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
	out := []ChangeRequest{}
	for rows.Next() {
		var pr ChangeRequest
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
	if err := rows.Err(); err != nil {
		return nil, errx.Internal("iterate change requests", err)
	}
	return out, nil
}

func (r *Repository) ListPRComments(ctx context.Context, prID string) ([]PRComment, error) {
	rows, err := r.store.Query(ctx, `
		SELECT id, pr_id, author_id, author_name, body, created_at
		FROM pr_comments WHERE pr_id = ? ORDER BY id ASC
	`, prID)
	if err != nil {
		return nil, errx.Internal("list pr comments", err)
	}
	defer func() { _ = rows.Close() }()
	out := []PRComment{}
	for rows.Next() {
		var cm PRComment
		if err := rows.Scan(&cm.ID, &cm.PRID, &cm.AuthorID, &cm.AuthorName, &cm.Body, db.ScanTime(&cm.CreatedAt)); err != nil {
			return nil, errx.Internal("scan pr comment", err)
		}
		out = append(out, cm)
	}
	if err := rows.Err(); err != nil {
		return nil, errx.Internal("iterate pr comments", err)
	}
	return out, nil
}

func (r *Repository) InsertPR(ctx context.Context, id, kind, title, description, mode string, baseRev uint64, commitIDs []string, payloadBytes []byte, payloadHash string, diffBytes []byte, summary, authorID, authorName string) (*ChangeRequest, error) {
	cidBytes, _ := json.Marshal(commitIDs)
	var pr ChangeRequest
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
	`, id, kind, title, description, mode, baseRev,
		string(cidBytes), string(payloadBytes), payloadHash, string(diffBytes), summary,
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

func (r *Repository) AddPRComment(ctx context.Context, prID, authorID, authorName, body string) (*PRComment, error) {
	var cm PRComment
	err := r.store.QueryRow(ctx, `
		INSERT INTO pr_comments (pr_id, author_id, author_name, body)
		SELECT id, ?, ?, ? FROM change_requests WHERE id = ?
		RETURNING id, pr_id, author_id, author_name, body, created_at
	`, authorID, authorName, body, prID).Scan(
		&cm.ID, &cm.PRID, &cm.AuthorID, &cm.AuthorName, &cm.Body, db.ScanTime(&cm.CreatedAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("pr_not_found", fmt.Sprintf("change request %q not found", prID))
	}
	if err != nil {
		return nil, errx.Internal("add pr comment", err)
	}
	return &cm, nil
}

func (r *Repository) ReviewPR(ctx context.Context, id, nextStatus, reviewerID, reviewerName, comment string) (*ChangeRequest, error) {
	now := r.store.NowArg()
	var pr ChangeRequest
	var cidsRaw json.RawMessage
	err := r.store.QueryRow(ctx, `
		UPDATE change_requests
		SET status = ?, reviewer_id = ?, reviewer_name = ?, review_comment = ?,
		    reviewed_at = ?, updated_at = ?
		WHERE id = ? AND status = 'open'
		RETURNING id, kind, title, description, status, mode, base_revision,
		          commit_ids_json, payload_json, payload_hash, diff_json, summary,
		          author_id, author_name, reviewer_id, reviewer_name, review_comment,
		          applied_revision,
		          (SELECT COUNT(*) FROM pr_comments pc WHERE pc.pr_id = change_requests.id) AS comment_count,
		          created_at, updated_at, reviewed_at, merged_at
	`, nextStatus, reviewerID, reviewerName, comment, now, now, id).Scan(
		&pr.ID, &pr.Kind, &pr.Title, &pr.Description, &pr.Status, &pr.Mode, &pr.BaseRevision,
		db.ScanJSON(&cidsRaw), db.ScanJSON(&pr.Payload), &pr.PayloadHash, db.ScanJSON(&pr.Diff), &pr.Summary,
		&pr.AuthorID, &pr.AuthorName, &pr.ReviewerID, &pr.ReviewerName, &pr.ReviewComment,
		&pr.AppliedRevision, &pr.CommentCount,
		db.ScanTime(&pr.CreatedAt), db.ScanTime(&pr.UpdatedAt), db.ScanNullTime(&pr.ReviewedAt), db.ScanNullTime(&pr.MergedAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.Conflict("pr_state_changed", "change request was already reviewed, rebased, or updated concurrently", nil)
	}
	if err != nil {
		return nil, errx.Internal("update PR review", err)
	}
	_ = json.Unmarshal(cidsRaw, &pr.CommitIDs)
	pr.Payload = secretbox.RedactJSON(pr.Payload, secretbox.AllConfigSecretKeys())
	pr.Diff = secretbox.RedactJSON(pr.Diff, secretbox.AllConfigSecretKeys())
	return &pr, nil
}

func (r *Repository) RebasePR(ctx context.Context, id, prevStatus string, prevBaseRev, newBaseRev uint64, payloadBytes []byte, payloadHash string, diffBytes []byte, summary string) error {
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
	`, newBaseRev, string(payloadBytes), payloadHash, string(diffBytes), summary, r.store.NowArg(), id, prevStatus, prevBaseRev)
	if err != nil {
		return errx.Internal("rebase change request", err)
	}
	if affected, _ := res.RowsAffected(); affected == 0 {
		return errx.Conflict("pr_state_changed", "change request was updated concurrently by another user; refresh and try again", nil)
	}
	return nil
}

func (r *Repository) ClaimPRMerge(ctx context.Context, id string, expectedBaseRev uint64) error {
	return r.store.WithReleaseLock(ctx, func(tx *db.Tx) error {
		var maxRev uint64
		var mergingCount int
		if err := tx.QueryRow(ctx, `
			SELECT
				(SELECT COALESCE(MAX(revision), 0) FROM releases),
				(SELECT COUNT(*) FROM change_requests WHERE status = 'merging')
		`).Scan(&maxRev, &mergingCount); err != nil {
			return errx.Internal("read merge preconditions", err)
		}
		if maxRev > expectedBaseRev {
			return errx.Conflict(
				"stale_pr_base",
				fmt.Sprintf("change request base revision (%d) is behind live revision (%d); rebase and re-approve before merging", expectedBaseRev, maxRev),
				nil,
			)
		}
		if mergingCount > 0 {
			return errx.Conflict("merge_in_progress", "another change request is currently merging; refresh and retry", nil)
		}
		claimRes, err := tx.Exec(ctx, `
			UPDATE change_requests SET status = 'merging', updated_at = ?
			WHERE id = ? AND status = 'approved'
		`, r.store.NowArg(), id)
		if err != nil {
			return errx.Internal("claim PR merge", err)
		}
		if affected, _ := claimRes.RowsAffected(); affected == 0 {
			return errx.Conflict("pr_not_approved", "change request is no longer in 'approved' state (already merging or merged)", nil)
		}
		return nil
	})
}

func (r *Repository) RevertPRMergeClaim(ctx context.Context, id string) {
	_, _ = r.store.Exec(ctx, `UPDATE change_requests SET status = 'approved', updated_at = ? WHERE id = ? AND status = 'merging'`, r.store.NowArg(), id)
}

func (r *Repository) CompletePRMerge(ctx context.Context, id string, appliedRev uint64, commitIDs []string) (*ChangeRequest, error) {
	tx, err := r.store.Begin(ctx)
	if err != nil {
		return nil, errx.Internal("begin complete PR merge", err)
	}
	defer func() { _ = tx.Rollback() }()

	mergedAt := r.store.NowArg()
	var pr ChangeRequest
	var cidsRaw json.RawMessage
	err = tx.QueryRow(ctx, `
		UPDATE change_requests
		SET status = 'merged', applied_revision = ?, merged_at = ?, updated_at = ?
		WHERE id = ?
		RETURNING id, kind, title, description, status, mode, base_revision,
		          commit_ids_json, payload_json, payload_hash, diff_json, summary,
		          author_id, author_name, reviewer_id, reviewer_name, review_comment,
		          applied_revision,
		          (SELECT COUNT(*) FROM pr_comments pc WHERE pc.pr_id = change_requests.id) AS comment_count,
		          created_at, updated_at, reviewed_at, merged_at
	`, appliedRev, mergedAt, mergedAt, id).Scan(
		&pr.ID, &pr.Kind, &pr.Title, &pr.Description, &pr.Status, &pr.Mode, &pr.BaseRevision,
		db.ScanJSON(&cidsRaw), db.ScanJSON(&pr.Payload), &pr.PayloadHash, db.ScanJSON(&pr.Diff), &pr.Summary,
		&pr.AuthorID, &pr.AuthorName, &pr.ReviewerID, &pr.ReviewerName, &pr.ReviewComment,
		&pr.AppliedRevision, &pr.CommentCount,
		db.ScanTime(&pr.CreatedAt), db.ScanTime(&pr.UpdatedAt), db.ScanNullTime(&pr.ReviewedAt), db.ScanNullTime(&pr.MergedAt),
	)
	if err != nil {
		return nil, errx.Internal("mark PR merged", err)
	}
	if len(commitIDs) > 0 {
		cond, args := db.MatchIn("id", commitIDs)
		qArgs := append([]any{id}, args...)
		_, _ = tx.Exec(ctx, `UPDATE change_commits SET merged_pr_id = ? WHERE merged_pr_id IS NULL AND `+cond, qArgs...)
	}
	if err := tx.Commit(); err != nil {
		return nil, errx.Internal("commit PR merge", err)
	}
	_ = json.Unmarshal(cidsRaw, &pr.CommitIDs)
	pr.Payload = secretbox.RedactJSON(pr.Payload, secretbox.AllConfigSecretKeys())
	pr.Diff = secretbox.RedactJSON(pr.Diff, secretbox.AllConfigSecretKeys())
	return &pr, nil
}

func (r *Repository) GetDiscussion(ctx context.Context, id string) (*Discussion, error) {
	var d Discussion
	var labelsRaw json.RawMessage
	err := r.store.QueryRow(ctx, `
		SELECT d.id, d.title, d.body, d.status, d.labels_json, d.linked_pr_id,
		       d.author_id, d.author_name,
		       (SELECT COUNT(*) FROM discussion_comments dc WHERE dc.discussion_id = d.id) AS comment_count,
		       d.created_at, d.updated_at, d.closed_at
		FROM discussions d WHERE d.id = ?
	`, id).Scan(
		&d.ID, &d.Title, &d.Body, &d.Status, db.ScanJSON(&labelsRaw), &d.LinkedPRID,
		&d.AuthorID, &d.AuthorName, &d.CommentCount,
		db.ScanTime(&d.CreatedAt), db.ScanTime(&d.UpdatedAt), db.ScanNullTime(&d.ClosedAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("discussion_not_found", fmt.Sprintf("discussion %q not found", id))
	}
	if err != nil {
		return nil, errx.Internal("get discussion", err)
	}
	_ = json.Unmarshal(labelsRaw, &d.Labels)
	if d.Labels == nil {
		d.Labels = []string{}
	}
	return &d, nil
}

func (r *Repository) ListDiscussions(ctx context.Context, status string) ([]Discussion, error) {
	rows, err := r.store.Query(ctx, `
		SELECT d.id, d.title, d.body, d.status, d.labels_json, d.linked_pr_id,
		       d.author_id, d.author_name,
		       (SELECT COUNT(*) FROM discussion_comments dc WHERE dc.discussion_id = d.id) AS comment_count,
		       d.created_at, d.updated_at, d.closed_at
		FROM discussions d
		WHERE (? = '' OR d.status = ?)
		ORDER BY d.updated_at DESC LIMIT 200
	`, status, status)
	if err != nil {
		return nil, errx.Internal("list discussions", err)
	}
	defer func() { _ = rows.Close() }()
	out := []Discussion{}
	for rows.Next() {
		var d Discussion
		var labelsRaw json.RawMessage
		if err := rows.Scan(
			&d.ID, &d.Title, &d.Body, &d.Status, db.ScanJSON(&labelsRaw), &d.LinkedPRID,
			&d.AuthorID, &d.AuthorName, &d.CommentCount,
			db.ScanTime(&d.CreatedAt), db.ScanTime(&d.UpdatedAt), db.ScanNullTime(&d.ClosedAt),
		); err != nil {
			return nil, errx.Internal("scan discussion", err)
		}
		_ = json.Unmarshal(labelsRaw, &d.Labels)
		if d.Labels == nil {
			d.Labels = []string{}
		}
		out = append(out, d)
	}
	if err := rows.Err(); err != nil {
		return nil, errx.Internal("iterate discussions", err)
	}
	return out, nil
}

func (r *Repository) ListDiscussionComments(ctx context.Context, discussionID string) ([]DiscussionComment, error) {
	rows, err := r.store.Query(ctx, `
		SELECT id, discussion_id, author_id, author_name, body, created_at
		FROM discussion_comments WHERE discussion_id = ? ORDER BY id ASC
	`, discussionID)
	if err != nil {
		return nil, errx.Internal("list discussion comments", err)
	}
	defer func() { _ = rows.Close() }()
	out := []DiscussionComment{}
	for rows.Next() {
		var cm DiscussionComment
		if err := rows.Scan(&cm.ID, &cm.DiscussionID, &cm.AuthorID, &cm.AuthorName, &cm.Body, db.ScanTime(&cm.CreatedAt)); err != nil {
			return nil, errx.Internal("scan discussion comment", err)
		}
		out = append(out, cm)
	}
	if err := rows.Err(); err != nil {
		return nil, errx.Internal("iterate discussion comments", err)
	}
	return out, nil
}

func (r *Repository) InsertDiscussion(ctx context.Context, id, title, body string, labelsBytes []byte, linkedPR *string, authorID, authorName string) (*Discussion, error) {
	var d Discussion
	var labelsRaw json.RawMessage
	err := r.store.QueryRow(ctx, `
		INSERT INTO discussions (id, title, body, status, labels_json, linked_pr_id, author_id, author_name)
		VALUES (?, ?, ?, 'open', ?, ?, ?, ?)
		RETURNING id, title, body, status, labels_json, linked_pr_id, author_id, author_name, created_at, updated_at, closed_at
	`, id, title, body, string(labelsBytes), linkedPR, authorID, authorName).Scan(
		&d.ID, &d.Title, &d.Body, &d.Status, db.ScanJSON(&labelsRaw), &d.LinkedPRID,
		&d.AuthorID, &d.AuthorName, db.ScanTime(&d.CreatedAt), db.ScanTime(&d.UpdatedAt), db.ScanNullTime(&d.ClosedAt),
	)
	if err != nil {
		return nil, errx.Internal("create discussion", err)
	}
	_ = json.Unmarshal(labelsRaw, &d.Labels)
	if d.Labels == nil {
		d.Labels = []string{}
	}
	return &d, nil
}

func (r *Repository) AddDiscussionComment(ctx context.Context, discussionID, authorID, authorName, body string) (*DiscussionComment, error) {
	tx, err := r.store.Begin(ctx)
	if err != nil {
		return nil, errx.Internal("begin add discussion comment", err)
	}
	defer func() { _ = tx.Rollback() }()

	var cm DiscussionComment
	err = tx.QueryRow(ctx, `
		INSERT INTO discussion_comments (discussion_id, author_id, author_name, body)
		SELECT id, ?, ?, ? FROM discussions WHERE id = ?
		RETURNING id, discussion_id, author_id, author_name, body, created_at
	`, authorID, authorName, body, discussionID).Scan(
		&cm.ID, &cm.DiscussionID, &cm.AuthorID, &cm.AuthorName, &cm.Body, db.ScanTime(&cm.CreatedAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("discussion_not_found", fmt.Sprintf("discussion %q not found", discussionID))
	}
	if err != nil {
		return nil, errx.Internal("add discussion comment", err)
	}
	_, _ = tx.Exec(ctx, `UPDATE discussions SET updated_at = ? WHERE id = ?`, r.store.NowArg(), discussionID)
	if err := tx.Commit(); err != nil {
		return nil, errx.Internal("commit discussion comment", err)
	}
	return &cm, nil
}

func (r *Repository) SetDiscussionStatus(ctx context.Context, id, status string) (*Discussion, error) {
	now := r.store.NowArg()
	var closedAt any
	if status == "closed" {
		closedAt = now
	}
	var d Discussion
	var labelsRaw json.RawMessage
	err := r.store.QueryRow(ctx, `
		UPDATE discussions SET status = ?, closed_at = ?, updated_at = ?
		WHERE id = ?
		RETURNING id, title, body, status, labels_json, linked_pr_id,
		          author_id, author_name,
		          (SELECT COUNT(*) FROM discussion_comments dc WHERE dc.discussion_id = discussions.id) AS comment_count,
		          created_at, updated_at, closed_at
	`, status, closedAt, now, id).Scan(
		&d.ID, &d.Title, &d.Body, &d.Status, db.ScanJSON(&labelsRaw), &d.LinkedPRID,
		&d.AuthorID, &d.AuthorName, &d.CommentCount,
		db.ScanTime(&d.CreatedAt), db.ScanTime(&d.UpdatedAt), db.ScanNullTime(&d.ClosedAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("discussion_not_found", fmt.Sprintf("discussion %q not found", id))
	}
	if err != nil {
		return nil, errx.Internal("update discussion status", err)
	}
	_ = json.Unmarshal(labelsRaw, &d.Labels)
	if d.Labels == nil {
		d.Labels = []string{}
	}
	return &d, nil
}
