package changeops

import (
	"context"
	"crypto/sha256"
	"database/sql"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"strings"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/configops"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

func (s *Service) getPRRaw(ctx context.Context, id string) (*ChangeRequest, error) {
	var pr ChangeRequest
	var cidsRaw json.RawMessage
	err := s.store.QueryRow(ctx, `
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

func (s *Service) getPR(ctx context.Context, id string) (*ChangeRequest, error) {
	pr, err := s.getPRRaw(ctx, id)
	if err != nil {
		return nil, err
	}
	pr.Payload = secretbox.RedactJSON(pr.Payload, secretbox.AllConfigSecretKeys())
	pr.Diff = secretbox.RedactJSON(pr.Diff, secretbox.AllConfigSecretKeys())
	return pr, nil
}

func (s *Service) listPRComments(ctx context.Context, prID string) ([]PRComment, error) {
	rows, err := s.store.Query(ctx, `
		SELECT id, pr_id, author_id, author_name, body, created_at
		FROM pr_comments WHERE pr_id = ? ORDER BY id ASC
	`, prID)
	if err != nil {
		return nil, errx.Internal("list pr comments", err)
	}
	defer func() { _ = rows.Close() }()
	var out []PRComment
	for rows.Next() {
		var cm PRComment
		if err := rows.Scan(&cm.ID, &cm.PRID, &cm.AuthorID, &cm.AuthorName, &cm.Body, db.ScanTime(&cm.CreatedAt)); err != nil {
			return nil, errx.Internal("scan pr comment", err)
		}
		out = append(out, cm)
	}
	if out == nil {
		out = []PRComment{}
	}
	return out, nil
}

func (s *Service) getPRDetail(ctx context.Context, id string) (*ChangeRequestDetail, error) {
	rawPR, err := s.getPRRaw(ctx, id)
	if err != nil {
		return nil, err
	}
	comments, err := s.listPRComments(ctx, id)
	if err != nil {
		return nil, err
	}
	liveRev := uint64(0)
	if active, err := s.syncSvc.GetActiveRelease(ctx); err == nil && active != nil {
		liveRev = active.Revision
	}
	staleBase := (rawPR.Status == "open" || rawPR.Status == "approved") && liveRev > rawPR.BaseRevision

	commits := []Commit{}
	if len(rawPR.CommitIDs) > 0 {
		if loaded, _, err := s.loadCommitsRaw(ctx, rawPR.CommitIDs); err == nil {
			commits = loaded
		}
	}

	checks := make([]PRCheck, 0, 3)
	if staleBase {
		checks = append(checks, PRCheck{
			ID:     "base_sync",
			Name:   "Base revision sync",
			Status: "fail",
			Detail: fmt.Sprintf("Base rev #%d is behind live rev #%d — rebase and re-approve required", rawPR.BaseRevision, liveRev),
		})
	} else {
		checks = append(checks, PRCheck{
			ID:     "base_sync",
			Name:   "Base revision sync",
			Status: "pass",
			Detail: fmt.Sprintf("Up to date with live Release rev #%d", liveRev),
		})
	}

	if rawPR.Status == "open" || rawPR.Status == "approved" {
		if rawPR.Kind == "commit_bundle" {
			var importReq configops.ImportRequest
			if json.Unmarshal(rawPR.Payload, &importReq) == nil {
				if baseDraft, err := s.syncSvc.ReadWorkingDraft(ctx); err == nil {
					if targetDraft, err := applyImportToWorkingDraft(baseDraft, importReq, s.secrets); err != nil {
						checks = append(checks, PRCheck{ID: "compiler", Name: "Schema & reference compiler", Status: "fail", Detail: err.Error()})
					} else if compiled, err := s.syncSvc.CompilePreview(ctx, targetDraft, liveRev+1); err != nil {
						checks = append(checks, PRCheck{ID: "compiler", Name: "Schema & reference compiler", Status: "fail", Detail: err.Error()})
					} else {
						checks = append(checks, PRCheck{ID: "compiler", Name: "Schema & reference compiler", Status: "pass", Detail: fmt.Sprintf("Compiled cleanly (%s)", compiled.Summary)})
					}
				}
			}
		} else {
			checks = append(checks, PRCheck{ID: "compiler", Name: "Schema & reference compiler", Status: "pass", Detail: rawPR.Summary})
		}
	}

	switch rawPR.Status {
	case "approved", "merged":
		reviewer := "reviewer"
		if rawPR.ReviewerName != nil && *rawPR.ReviewerName != "" {
			reviewer = *rawPR.ReviewerName
		}
		checks = append(checks, PRCheck{ID: "review", Name: "Peer review approval", Status: "pass", Detail: fmt.Sprintf("Approved by %s", reviewer)})
	case "rejected":
		checks = append(checks, PRCheck{ID: "review", Name: "Peer review approval", Status: "fail", Detail: "Changes requested / rejected"})
	default:
		checks = append(checks, PRCheck{ID: "review", Name: "Peer review approval", Status: "warn", Detail: "Waiting for peer review approval before merge"})
	}

	var ds DiffSummary
	if len(rawPR.Diff) > 0 && json.Unmarshal(rawPR.Diff, &ds) == nil && ds.Items != nil {
	} else {
		ds.Items = []DiffItem{}
	}
	redacted := *rawPR
	redacted.Payload = secretbox.RedactJSON(redacted.Payload, secretbox.AllConfigSecretKeys())
	redacted.Diff = secretbox.RedactJSON(redacted.Diff, secretbox.AllConfigSecretKeys())
	return &ChangeRequestDetail{
		ChangeRequest: redacted,
		LiveRevision:  liveRev,
		StaleBase:     staleBase,
		DiffSummary:   &ds,
		Comments:      comments,
		Commits:       commits,
		Checks:        checks,
	}, nil
}

func (s *Service) handleListPRs(c *gin.Context) {
	status := strings.TrimSpace(c.Query("status"))
	rows, err := s.store.Query(c.Request.Context(), `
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
		errx.Write(c, errx.Internal("list change requests", err))
		return
	}
	defer func() { _ = rows.Close() }()
	var out []ChangeRequest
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
			errx.Write(c, errx.Internal("scan change request", err))
			return
		}
		_ = json.Unmarshal(cidsRaw, &pr.CommitIDs)
		pr.Payload = secretbox.RedactJSON(pr.Payload, secretbox.AllConfigSecretKeys())
		pr.Diff = secretbox.RedactJSON(pr.Diff, secretbox.AllConfigSecretKeys())
		out = append(out, pr)
	}
	if out == nil {
		out = []ChangeRequest{}
	}
	c.JSON(http.StatusOK, gin.H{"items": out, "total": len(out)})
}

func (s *Service) handlePreviewPR(c *gin.Context) {
	var req struct {
		CommitIDs []string `json:"commit_ids"`
	}
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	ctx := c.Request.Context()
	liveRev := uint64(0)
	if active, err := s.syncSvc.GetActiveRelease(ctx); err == nil && active != nil {
		liveRev = active.Revision
	}
	commits, parts, err := s.loadCommitsRaw(ctx, req.CommitIDs)
	if err != nil {
		errx.Write(c, err)
		return
	}
	checks := make([]PRCheck, 0, 4)
	if len(commits) == 0 {
		checks = append(checks, PRCheck{
			ID:     "commits",
			Name:   "Commits selected",
			Status: "fail",
			Detail: "Select at least one commit to compare and open a Pull Request.",
		})
		c.JSON(http.StatusOK, &PRPreview{
			BaseRevision: liveRev,
			Diff:         &DiffSummary{BaseRevision: liveRev, Items: []DiffItem{}, Domains: map[string]DomainDiff{}},
			Commits:      []Commit{},
			Checks:       checks,
			CanCreate:    false,
		})
		return
	}

	mergedCount, staleCount := 0, 0
	for _, cm := range commits {
		if cm.MergedPRID != nil && *cm.MergedPRID != "" {
			mergedCount++
		}
		if cm.BaseRevision < liveRev {
			staleCount++
		}
	}
	if mergedCount > 0 {
		checks = append(checks, PRCheck{
			ID:     "commits",
			Name:   "Commits selected",
			Status: "warn",
			Detail: fmt.Sprintf("%d commit(s) selected (%d already merged in an earlier PR)", len(commits), mergedCount),
		})
	} else {
		checks = append(checks, PRCheck{
			ID:     "commits",
			Name:   "Commits selected",
			Status: "pass",
			Detail: fmt.Sprintf("%d unmerged commit(s) ready to bundle", len(commits)),
		})
	}
	if staleCount > 0 {
		checks = append(checks, PRCheck{
			ID:     "base_sync",
			Name:   "Base revision sync",
			Status: "warn",
			Detail: fmt.Sprintf("%d commit(s) were created against an older revision than live rev #%d — review diff carefully for conflicts", staleCount, liveRev),
		})
	} else {
		checks = append(checks, PRCheck{
			ID:     "base_sync",
			Name:   "Base revision sync",
			Status: "pass",
			Detail: fmt.Sprintf("All commits align with live Release rev #%d", liveRev),
		})
	}

	merged := mergeCommitPayloads(parts)
	payloadBytes, _ := json.Marshal(merged)
	diff, err := computePayloadDiff(ctx, s.syncSvc, merged.Mode, payloadBytes)
	if err != nil {
		errx.Write(c, err)
		return
	}
	baseDraft, err := s.syncSvc.ReadWorkingDraft(ctx)
	if err != nil {
		errx.Write(c, err)
		return
	}
	canCreate := true
	summary := fmt.Sprintf("commits=%d listeners=%d upstreams=%d routes=%d plugins=%d",
		len(commits), len(merged.Listeners), len(merged.Upstreams), len(merged.Routes), len(merged.Plugins))
	contentHash := ""

	targetDraft, applyErr := applyImportToWorkingDraft(baseDraft, merged, s.secrets)
	if applyErr != nil {
		canCreate = false
		checks = append(checks, PRCheck{ID: "compiler", Name: "Schema & reference compiler", Status: "fail", Detail: applyErr.Error()})
	} else if compiled, compErr := s.syncSvc.CompilePreview(ctx, targetDraft, liveRev+1); compErr != nil {
		canCreate = false
		checks = append(checks, PRCheck{ID: "compiler", Name: "Schema & reference compiler", Status: "fail", Detail: compErr.Error()})
	} else {
		summary = compiled.Summary
		contentHash = compiled.ContentHash
		checks = append(checks, PRCheck{
			ID:     "compiler",
			Name:   "Schema & reference compiler",
			Status: "pass",
			Detail: fmt.Sprintf("Compiled cleanly (%s) · hash %s", compiled.Summary, compiled.ContentHash[:12]),
		})
	}

	if diff.HasChanges {
		checks = append(checks, PRCheck{
			ID:     "diff",
			Name:   "Effective config diff",
			Status: "pass",
			Detail: fmt.Sprintf("+%d added · ~%d modified · -%d removed vs live rev #%d", diff.Added, diff.Modified, diff.Removed, liveRev),
		})
	} else {
		checks = append(checks, PRCheck{
			ID:     "diff",
			Name:   "Effective config diff",
			Status: "warn",
			Detail: fmt.Sprintf("No net difference against live rev #%d", liveRev),
		})
	}

	c.JSON(http.StatusOK, &PRPreview{
		BaseRevision: liveRev,
		Diff:         diff,
		Commits:      commits,
		Checks:       checks,
		CanCreate:    canCreate,
		Summary:      summary,
		ContentHash:  contentHash,
	})
}

func (s *Service) handleGetPR(c *gin.Context) {
	item, err := s.getPRDetail(c.Request.Context(), c.Param("id"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, item)
}

func (s *Service) handleCreatePR(c *gin.Context) {
	var req struct {
		Title       string   `json:"title"`
		Description string   `json:"description"`
		Kind        string   `json:"kind"`
		CommitIDs   []string `json:"commit_ids"`
	}
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	ctx := c.Request.Context()
	actor := user.ActorFromContext(c)
	title := strings.TrimSpace(req.Title)
	if len(title) < 2 || len(title) > 200 {
		errx.Write(c, errx.Validation("invalid_title", "PR title must be 2..200 characters"))
		return
	}
	kind := strings.ToLower(strings.TrimSpace(req.Kind))
	if kind == "" {
		if len(req.CommitIDs) > 0 {
			kind = "commit_bundle"
		} else {
			kind = "draft_release"
		}
	}

	var baseRev uint64
	var payloadBytes, diffBytes []byte
	var payloadHash, summary, mode string
	commitIDs := req.CommitIDs

	switch kind {
	case "draft_release":
		diff, compiled, err := computeDraftDiff(ctx, s.syncSvc)
		if err != nil {
			errx.Write(c, err)
			return
		}
		draft, err := s.syncSvc.ReadWorkingDraft(ctx)
		if err != nil {
			errx.Write(c, err)
			return
		}
		baseRev = diff.BaseRevision
		payloadBytes, _ = json.Marshal(draft)
		diffBytes, _ = json.Marshal(diff)
		payloadHash = compiled.ContentHash
		summary = compiled.Summary
		mode = "replace"
		commitIDs = []string{}
	case "commit_bundle":
		if len(commitIDs) == 0 {
			errx.Write(c, errx.Validation("missing_commits", "commit_bundle PR requires at least one commit_id"))
			return
		}
		commits, parts, err := s.loadCommitsRaw(ctx, commitIDs)
		if err != nil {
			errx.Write(c, err)
			return
		}
		if len(commits) == 0 {
			errx.Write(c, errx.Validation("missing_commits", "commit_bundle PR requires at least one valid commit_id"))
			return
		}
		commitIDs = make([]string, len(commits))
		for i, cm := range commits {
			if cm.MergedPRID != nil && *cm.MergedPRID != "" {
				errx.Write(c, errx.Conflict("commit_already_merged", fmt.Sprintf("commit %q was already merged in PR %q", cm.ID, *cm.MergedPRID), nil))
				return
			}
			if cm.AuthorID != actor.ID && !actor.IsAdmin() {
				errx.Write(c, errx.Forbidden("commit_owner_required", fmt.Sprintf("cannot bundle commit %q authored by %q", cm.ID, cm.AuthorName)))
				return
			}
			commitIDs[i] = cm.ID
		}
		merged := mergeCommitPayloads(parts)
		payloadBytes, _ = json.Marshal(merged)
		sum := sha256.Sum256(payloadBytes)
		payloadHash = hex.EncodeToString(sum[:])

		diff, err := computePayloadDiff(ctx, s.syncSvc, merged.Mode, payloadBytes)
		if err != nil {
			errx.Write(c, err)
			return
		}
		baseDraft, err := s.syncSvc.ReadWorkingDraft(ctx)
		if err != nil {
			errx.Write(c, err)
			return
		}
		targetDraft, err := applyImportToWorkingDraft(baseDraft, merged, s.secrets)
		if err != nil {
			errx.Write(c, err)
			return
		}
		compiled, err := s.syncSvc.CompilePreview(ctx, targetDraft, diff.BaseRevision+1)
		if err != nil {
			errx.Write(c, err)
			return
		}
		diffBytes, _ = json.Marshal(diff)
		baseRev = diff.BaseRevision
		mode = merged.Mode
		summary = compiled.Summary
	default:
		errx.Write(c, errx.Validation("invalid_pr_kind", "kind must be 'draft_release' or 'commit_bundle'"))
		return
	}

	cidBytes, _ := json.Marshal(commitIDs)
	var pr ChangeRequest
	var cidsRaw json.RawMessage
	err := s.store.QueryRow(ctx, `
		INSERT INTO change_requests (
			id, kind, title, description, status, mode, base_revision,
			commit_ids_json, payload_json, payload_hash, diff_json, summary,
			author_id, author_name
		) VALUES (?,?,?,?,'open',?,?,?,?,?,?,?,?,?)
		RETURNING id, kind, title, description, status, mode, base_revision,
		          commit_ids_json, payload_json, payload_hash, diff_json, summary,
		          author_id, author_name, reviewer_id, reviewer_name, review_comment,
		          applied_revision, created_at, updated_at, reviewed_at, merged_at
	`, errx.NewID("pr"), kind, title, strings.TrimSpace(req.Description), mode, baseRev,
		string(cidBytes), string(payloadBytes), payloadHash, string(diffBytes), summary,
		actor.ID, actor.Username,
	).Scan(
		&pr.ID, &pr.Kind, &pr.Title, &pr.Description, &pr.Status, &pr.Mode, &pr.BaseRevision,
		db.ScanJSON(&cidsRaw), db.ScanJSON(&pr.Payload), &pr.PayloadHash, db.ScanJSON(&pr.Diff), &pr.Summary,
		&pr.AuthorID, &pr.AuthorName, &pr.ReviewerID, &pr.ReviewerName, &pr.ReviewComment,
		&pr.AppliedRevision, db.ScanTime(&pr.CreatedAt), db.ScanTime(&pr.UpdatedAt), db.ScanNullTime(&pr.ReviewedAt), db.ScanNullTime(&pr.MergedAt),
	)
	if err != nil {
		errx.Write(c, errx.Internal("create change request", err))
		return
	}
	_ = json.Unmarshal(cidsRaw, &pr.CommitIDs)
	pr.Payload = secretbox.RedactJSON(pr.Payload, secretbox.AllConfigSecretKeys())
	pr.Diff = secretbox.RedactJSON(pr.Diff, secretbox.AllConfigSecretKeys())
	c.JSON(http.StatusCreated, &pr)
}

func (s *Service) handleAddPRComment(c *gin.Context) {
	var req struct {
		Body string `json:"body"`
	}
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	body := strings.TrimSpace(req.Body)
	if body == "" || len(body) > 4000 {
		errx.Write(c, errx.Validation("invalid_comment", "comment body must be 1..4000 characters"))
		return
	}
	prID := c.Param("id")
	if _, err := s.getPR(c.Request.Context(), prID); err != nil {
		errx.Write(c, err)
		return
	}
	actor := user.ActorFromContext(c)
	var cm PRComment
	err := s.store.QueryRow(c.Request.Context(), `
		INSERT INTO pr_comments (pr_id, author_id, author_name, body)
		VALUES (?, ?, ?, ?)
		RETURNING id, pr_id, author_id, author_name, body, created_at
	`, prID, actor.ID, actor.Username, body).Scan(
		&cm.ID, &cm.PRID, &cm.AuthorID, &cm.AuthorName, &cm.Body, db.ScanTime(&cm.CreatedAt),
	)
	if err != nil {
		errx.Write(c, errx.Internal("add pr comment", err))
		return
	}
	c.JSON(http.StatusCreated, &cm)
}

func (s *Service) handleApprovePR(c *gin.Context) { s.reviewPR(c, true) }
func (s *Service) handleRejectPR(c *gin.Context)  { s.reviewPR(c, false) }

func (s *Service) reviewPR(c *gin.Context, approve bool) {
	var req struct {
		Comment string `json:"comment"`
	}
	_ = errx.DecodeJSON(c, &req)
	ctx := c.Request.Context()
	id := c.Param("id")
	actor := user.ActorFromContext(c)

	pr, err := s.getPR(ctx, id)
	if err != nil {
		errx.Write(c, err)
		return
	}
	if pr.Status != "open" {
		errx.Write(c, errx.Conflict("pr_not_open", fmt.Sprintf("change request is already %q", pr.Status), nil))
		return
	}
	if approve && !actor.IsAdmin() {
		if pr.AuthorID == actor.ID {
			errx.Write(c, errx.Forbidden("self_approval_forbidden", "non-admin authors cannot approve their own change request"))
			return
		}
		if len(pr.CommitIDs) > 0 {
			if commits, _, lerr := s.loadCommitsRaw(ctx, pr.CommitIDs); lerr == nil {
				for _, cm := range commits {
					if cm.AuthorID == actor.ID {
						errx.Write(c, errx.Forbidden("self_approval_forbidden", "non-admin authors cannot approve a change request containing their own commits"))
						return
					}
				}
			}
		}
	}

	nextStatus := "rejected"
	if approve {
		nextStatus = "approved"
	}
	now := s.store.NowArg()
	res, err := s.store.Exec(ctx, `
		UPDATE change_requests
		SET status = ?, reviewer_id = ?, reviewer_name = ?, review_comment = ?,
		    reviewed_at = ?, updated_at = ?
		WHERE id = ? AND status = 'open'
	`, nextStatus, actor.ID, actor.Username, strings.TrimSpace(req.Comment), now, now, id)
	if err != nil {
		errx.Write(c, errx.Internal("update PR review", err))
		return
	}
	if affected, _ := res.RowsAffected(); affected == 0 {
		errx.Write(c, errx.Conflict("pr_state_changed", "change request was already reviewed, rebased, or updated concurrently", nil))
		return
	}
	updated, err := s.getPR(ctx, id)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, updated)
}

func (s *Service) handleRebasePR(c *gin.Context) {
	ctx := c.Request.Context()
	id := c.Param("id")
	actor := user.ActorFromContext(c)
	pr, err := s.getPRRaw(ctx, id)
	if err != nil {
		errx.Write(c, err)
		return
	}
	if pr.AuthorID != actor.ID && !actor.HasPermission("changes:pr:merge") && !actor.IsAdmin() {
		errx.Write(c, errx.Forbidden("pr_owner_required", "only the PR author, a release merger, or an admin can rebase this change request"))
		return
	}
	if pr.Status != "open" && pr.Status != "approved" {
		errx.Write(c, errx.Conflict("pr_not_rebaseable", fmt.Sprintf("cannot rebase change request in status %q", pr.Status), nil))
		return
	}

	var baseRev uint64
	var payloadBytes, diffBytes []byte
	var payloadHash, summary string

	if pr.Kind == "draft_release" {
		diff, compiled, err := computeDraftDiff(ctx, s.syncSvc)
		if err != nil {
			errx.Write(c, err)
			return
		}
		draft, err := s.syncSvc.ReadWorkingDraft(ctx)
		if err != nil {
			errx.Write(c, err)
			return
		}
		baseRev = diff.BaseRevision
		payloadBytes, _ = json.Marshal(draft)
		diffBytes, _ = json.Marshal(diff)
		payloadHash = compiled.ContentHash
		summary = compiled.Summary
	} else {
		diff, err := computePayloadDiff(ctx, s.syncSvc, pr.Mode, pr.Payload)
		if err != nil {
			errx.Write(c, err)
			return
		}
		baseRev = diff.BaseRevision
		payloadBytes = pr.Payload
		diffBytes, _ = json.Marshal(diff)
		payloadHash = pr.PayloadHash
		summary = pr.Summary
	}

	now := s.store.NowArg()
	res, err := s.store.Exec(ctx, `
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
	`, baseRev, string(payloadBytes), payloadHash, string(diffBytes), summary, now, id, pr.Status, pr.BaseRevision)
	if err != nil {
		errx.Write(c, errx.Internal("rebase change request", err))
		return
	}
	if affected, _ := res.RowsAffected(); affected == 0 {
		errx.Write(c, errx.Conflict("pr_state_changed", "change request was updated concurrently by another user; refresh and try again", nil))
		return
	}
	detail, err := s.getPRDetail(ctx, id)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, detail)
}

func (s *Service) handleMergePR(c *gin.Context) {
	ctx := c.Request.Context()
	id := c.Param("id")
	actor := user.ActorFromContext(c)

	pr, err := s.getPRRaw(ctx, id)
	if err != nil {
		errx.Write(c, err)
		return
	}
	if pr.Status != "approved" {
		errx.Write(c, errx.Conflict("pr_not_approved", fmt.Sprintf("change request must be 'approved' before merge (current: %q)", pr.Status), nil))
		return
	}

	if err := s.store.WithReleaseLock(ctx, func(tx *db.Tx) error {
		var maxRev uint64
		if err := tx.QueryRow(ctx, `SELECT COALESCE(MAX(revision), 0) FROM releases`).Scan(&maxRev); err != nil {
			return errx.Internal("read live revision", err)
		}
		if maxRev > pr.BaseRevision {
			return errx.Conflict(
				"stale_pr_base",
				fmt.Sprintf("change request base revision (%d) is behind live revision (%d); rebase and re-approve before merging", pr.BaseRevision, maxRev),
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
		now := s.store.NowArg()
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
	}); err != nil {
		errx.Write(c, err)
		return
	}

	revertClaim := func() {
		_, _ = s.store.Exec(ctx, `UPDATE change_requests SET status = 'approved', updated_at = ? WHERE id = ? AND status = 'merging'`, s.store.NowArg(), id)
	}

	var rel *syncbranch.Release
	prID := pr.ID
	expectedBase := pr.BaseRevision
	if pr.Kind == "commit_bundle" {
		var importReq configops.ImportRequest
		if err := json.Unmarshal(pr.Payload, &importReq); err != nil {
			revertClaim()
			errx.Write(c, errx.Internal("decode PR commit payload", err))
			return
		}
		if _, err := s.cfgSvc.ApplyToDraft(ctx, importReq); err != nil {
			revertClaim()
			errx.Write(c, err)
			return
		}
		rel, err = s.syncSvc.PublishWorkingDraftAtBase(ctx, &expectedBase, pr.Title, &prID, actor.Username)
		if err != nil {
			revertClaim()
			errx.Write(c, err)
			return
		}
	} else {
		var draft syncbranch.WorkingDraft
		if err := json.Unmarshal(pr.Payload, &draft); err != nil {
			revertClaim()
			errx.Write(c, errx.Internal("decode PR draft snapshot", err))
			return
		}
		rel, err = s.syncSvc.PublishDraftAtBase(ctx, draft, &expectedBase, pr.Title, &prID, actor.Username)
		if err != nil {
			revertClaim()
			errx.Write(c, err)
			return
		}
	}

	mergedAt := s.store.NowArg()
	if _, err := s.store.Exec(ctx, `
		UPDATE change_requests
		SET status = 'merged', applied_revision = ?, merged_at = ?, updated_at = ?
		WHERE id = ?
	`, rel.Revision, mergedAt, mergedAt, id); err != nil {
		errx.Write(c, errx.Internal("mark PR merged", err))
		return
	}
	for _, cid := range pr.CommitIDs {
		_, _ = s.store.Exec(ctx, `UPDATE change_commits SET merged_pr_id = ? WHERE id = ? AND merged_pr_id IS NULL`, id, cid)
	}
	updated, err := s.getPR(ctx, id)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"pr": updated, "release": rel})
}
