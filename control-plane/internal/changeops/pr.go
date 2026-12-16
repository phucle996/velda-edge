package changeops

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"net/http"
	"strings"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/configops"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

func (s *Service) getPRDetail(ctx context.Context, actor user.Actor, id string) (*ChangeRequestDetail, error) {
	rawPR, err := s.repo.GetPRRaw(ctx, id)
	if err != nil {
		return nil, err
	}
	owners := s.loadETPOwnerMap(ctx)
	redacted := *rawPR
	redacted.Payload = secretbox.RedactJSON(redacted.Payload, secretbox.AllConfigSecretKeys())
	redacted.Diff = secretbox.RedactJSON(redacted.Diff, secretbox.AllConfigSecretKeys())
	filteredPR, visible := filterPRForActor(actor, redacted, owners)
	if !visible {
		return nil, errx.NotFound("pr_not_found", fmt.Sprintf("change request %q not found", id))
	}
	redacted = filteredPR

	comments, err := s.repo.ListPRComments(ctx, id)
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
		if loaded, _, err := s.repo.LoadCommitsRaw(ctx, rawPR.CommitIDs); err == nil {
			for _, cm := range loaded {
				if fcm, ok := filterCommitForActor(actor, cm, owners); ok {
					commits = append(commits, fcm)
				}
			}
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
					if targetDraft, err := s.repo.ApplyImportToWorkingDraft(baseDraft, importReq); err != nil {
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
	if len(redacted.Diff) > 0 && json.Unmarshal(redacted.Diff, &ds) == nil && ds.Items != nil {
	} else {
		ds.Items = []DiffItem{}
	}
	filterDiffSummaryForActor(actor, &ds, owners)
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
	ctx := c.Request.Context()
	actor := user.ActorFromContext(c)
	status := strings.TrimSpace(c.Query("status"))
	rawList, err := s.repo.ListPRs(ctx, status)
	if err != nil {
		errx.Write(c, err)
		return
	}
	owners := s.loadETPOwnerMap(ctx)
	out := make([]ChangeRequest, 0, len(rawList))
	for _, pr := range rawList {
		if filtered, ok := filterPRForActor(actor, pr, owners); ok {
			out = append(out, filtered)
		}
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
	actor := user.ActorFromContext(c)
	liveRev := uint64(0)
	if active, err := s.syncSvc.GetActiveRelease(ctx); err == nil && active != nil {
		liveRev = active.Revision
	}
	commits, parts, err := s.repo.LoadCommitsRaw(ctx, req.CommitIDs)
	if err != nil {
		errx.Write(c, err)
		return
	}
	checks := make([]PRCheck, 0, 5)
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

	canCreate := true
	mergedCount, staleCount, foreignCount := 0, 0, 0
	for _, cm := range commits {
		if cm.MergedPRID != nil && *cm.MergedPRID != "" {
			mergedCount++
		}
		if cm.BaseRevision < liveRev {
			staleCount++
		}
		if cm.AuthorID != actor.ID && !actor.IsAdmin() {
			foreignCount++
		}
	}
	if mergedCount > 0 {
		canCreate = false
		checks = append(checks, PRCheck{
			ID:     "commits",
			Name:   "Commits selected",
			Status: "fail",
			Detail: fmt.Sprintf("%d selected commit(s) were already merged in an earlier PR", mergedCount),
		})
	} else if foreignCount > 0 {
		canCreate = false
		checks = append(checks, PRCheck{
			ID:     "commits",
			Name:   "Commit ownership",
			Status: "fail",
			Detail: fmt.Sprintf("%d selected commit(s) belong to teammates — non-admins can only bundle their own commits", foreignCount),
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
	owners := s.loadETPOwnerMap(ctx)
	filterDiffSummaryForActor(actor, diff, owners)
	visibleCommits := make([]Commit, 0, len(commits))
	for _, cm := range commits {
		if fcm, ok := filterCommitForActor(actor, cm, owners); ok {
			visibleCommits = append(visibleCommits, fcm)
		}
	}
	baseDraft, err := s.syncSvc.ReadWorkingDraft(ctx)
	if err != nil {
		errx.Write(c, err)
		return
	}
	summary := fmt.Sprintf("commits=%d listeners=%d upstreams=%d routes=%d plugins=%d",
		len(commits), len(merged.Listeners), len(merged.Upstreams), len(merged.Routes), len(merged.Plugins))
	contentHash := ""

	targetDraft, applyErr := s.repo.ApplyImportToWorkingDraft(baseDraft, merged)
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
		Commits:      visibleCommits,
		Checks:       checks,
		CanCreate:    canCreate,
		Summary:      summary,
		ContentHash:  contentHash,
	})
}

func (s *Service) handleGetPR(c *gin.Context) {
	item, err := s.getPRDetail(c.Request.Context(), user.ActorFromContext(c), c.Param("id"))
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
		commits, parts, err := s.repo.LoadCommitsRaw(ctx, commitIDs)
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
		targetDraft, err := s.repo.ApplyImportToWorkingDraft(baseDraft, merged)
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

	pr, err := s.repo.InsertPR(ctx, errx.NewUUIDv7(), kind, title, strings.TrimSpace(req.Description), mode, baseRev, commitIDs, payloadBytes, payloadHash, diffBytes, summary, actor.ID, actor.Username)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusCreated, pr)
}

func (s *Service) ensurePRVisible(ctx context.Context, actor user.Actor, pr *ChangeRequest) (ChangeRequest, error) {
	owners := s.loadETPOwnerMap(ctx)
	redacted := *pr
	redacted.Payload = secretbox.RedactJSON(redacted.Payload, secretbox.AllConfigSecretKeys())
	redacted.Diff = secretbox.RedactJSON(redacted.Diff, secretbox.AllConfigSecretKeys())
	filtered, visible := filterPRForActor(actor, redacted, owners)
	if !visible {
		return ChangeRequest{}, errx.NotFound("pr_not_found", fmt.Sprintf("change request %q not found", pr.ID))
	}
	return filtered, nil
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
	ctx := c.Request.Context()
	actor := user.ActorFromContext(c)
	pr, err := s.repo.GetPRRaw(ctx, c.Param("id"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	if _, err := s.ensurePRVisible(ctx, actor, pr); err != nil {
		errx.Write(c, err)
		return
	}
	cm, err := s.repo.AddPRComment(ctx, pr.ID, actor.ID, actor.Username, body)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusCreated, cm)
}

func (s *Service) handleApprovePR(c *gin.Context) {
	var req struct {
		Comment string `json:"comment"`
	}
	_ = errx.DecodeJSON(c, &req)
	ctx := c.Request.Context()
	id := c.Param("id")
	actor := user.ActorFromContext(c)

	pr, err := s.repo.GetPRRaw(ctx, id)
	if err != nil {
		errx.Write(c, err)
		return
	}
	if _, err := s.ensurePRVisible(ctx, actor, pr); err != nil {
		errx.Write(c, err)
		return
	}
	if pr.Status != "open" {
		errx.Write(c, errx.Conflict("pr_not_open", fmt.Sprintf("change request is already %q", pr.Status), nil))
		return
	}
	if !actor.IsAdmin() {
		if pr.AuthorID == actor.ID {
			errx.Write(c, errx.Forbidden("self_approval_forbidden", "non-admin authors cannot approve their own change request"))
			return
		}
		if len(pr.CommitIDs) > 0 {
			if commits, _, lerr := s.repo.LoadCommitsRaw(ctx, pr.CommitIDs); lerr == nil {
				for _, cm := range commits {
					if cm.AuthorID == actor.ID {
						errx.Write(c, errx.Forbidden("self_approval_forbidden", "non-admin authors cannot approve a change request containing their own commits"))
						return
					}
				}
			}
		}
	}
	updated, err := s.repo.ReviewPR(ctx, id, "approved", actor.ID, actor.Username, strings.TrimSpace(req.Comment))
	if err != nil {
		errx.Write(c, err)
		return
	}
	filtered, _ := s.ensurePRVisible(ctx, actor, updated)
	c.JSON(http.StatusOK, filtered)
}

func (s *Service) handleRejectPR(c *gin.Context) {
	var req struct {
		Comment string `json:"comment"`
	}
	_ = errx.DecodeJSON(c, &req)
	ctx := c.Request.Context()
	id := c.Param("id")
	actor := user.ActorFromContext(c)

	pr, err := s.repo.GetPRRaw(ctx, id)
	if err != nil {
		errx.Write(c, err)
		return
	}
	if _, err := s.ensurePRVisible(ctx, actor, pr); err != nil {
		errx.Write(c, err)
		return
	}
	if pr.Status != "open" {
		errx.Write(c, errx.Conflict("pr_not_open", fmt.Sprintf("change request is already %q", pr.Status), nil))
		return
	}
	updated, err := s.repo.ReviewPR(ctx, id, "rejected", actor.ID, actor.Username, strings.TrimSpace(req.Comment))
	if err != nil {
		errx.Write(c, err)
		return
	}
	filtered, _ := s.ensurePRVisible(ctx, actor, updated)
	c.JSON(http.StatusOK, filtered)
}

func (s *Service) handleRebasePR(c *gin.Context) {
	ctx := c.Request.Context()
	id := c.Param("id")
	actor := user.ActorFromContext(c)
	if !actor.HasPermission("changes:pr:create") && !actor.HasPermission("changes:pr:merge") {
		errx.Write(c, errx.Forbidden("forbidden", "missing required permission: changes:pr:create or changes:pr:merge"))
		return
	}
	pr, err := s.repo.GetPRRaw(ctx, id)
	if err != nil {
		errx.Write(c, err)
		return
	}
	if _, err := s.ensurePRVisible(ctx, actor, pr); err != nil {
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

	if err := s.repo.RebasePR(ctx, id, pr.Status, pr.BaseRevision, baseRev, payloadBytes, payloadHash, diffBytes, summary); err != nil {
		errx.Write(c, err)
		return
	}
	detail, err := s.getPRDetail(ctx, actor, id)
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

	pr, err := s.repo.GetPRRaw(ctx, id)
	if err != nil {
		errx.Write(c, err)
		return
	}
	if _, err := s.ensurePRVisible(ctx, actor, pr); err != nil {
		errx.Write(c, err)
		return
	}
	if pr.Status != "approved" {
		errx.Write(c, errx.Conflict("pr_not_approved", fmt.Sprintf("change request must be 'approved' before merge (current: %q)", pr.Status), nil))
		return
	}
	if err := s.repo.ClaimPRMerge(ctx, id, pr.BaseRevision); err != nil {
		errx.Write(c, err)
		return
	}

	var rel *syncbranch.Release
	prID := pr.ID
	expectedBase := pr.BaseRevision
	if pr.Kind == "commit_bundle" {
		var importReq configops.ImportRequest
		if err := json.Unmarshal(pr.Payload, &importReq); err != nil {
			s.repo.RevertPRMergeClaim(ctx, id)
			errx.Write(c, errx.Internal("decode PR commit payload", err))
			return
		}
		if _, err := s.cfgSvc.ApplyToDraft(ctx, importReq); err != nil {
			s.repo.RevertPRMergeClaim(ctx, id)
			errx.Write(c, err)
			return
		}
		rel, err = s.syncSvc.PublishWorkingDraftAtBase(ctx, &expectedBase, pr.Title, &prID, actor.Username)
		if err != nil {
			s.repo.RevertPRMergeClaim(ctx, id)
			errx.Write(c, err)
			return
		}
	} else {
		var draft syncbranch.WorkingDraft
		if err := json.Unmarshal(pr.Payload, &draft); err != nil {
			s.repo.RevertPRMergeClaim(ctx, id)
			errx.Write(c, errx.Internal("decode PR draft snapshot", err))
			return
		}
		rel, err = s.syncSvc.PublishDraftAtBase(ctx, draft, &expectedBase, pr.Title, &prID, actor.Username)
		if err != nil {
			s.repo.RevertPRMergeClaim(ctx, id)
			errx.Write(c, err)
			return
		}
	}

	updated, err := s.repo.CompletePRMerge(ctx, id, rel.Revision, pr.CommitIDs)
	if err != nil {
		errx.Write(c, err)
		return
	}
	s.syncSvc.FilterReleaseForActor(ctx, actor, rel)
	filtered, _ := s.ensurePRVisible(ctx, actor, updated)
	c.JSON(http.StatusOK, gin.H{"pr": filtered, "release": rel})
}
