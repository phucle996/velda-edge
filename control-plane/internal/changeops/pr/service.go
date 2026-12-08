package pr

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"strings"

	"github.com/phucle/velda-edge/control-plane/internal/changeops"
	"github.com/phucle/velda-edge/control-plane/internal/changeops/commit"
	"github.com/phucle/velda-edge/control-plane/internal/configops"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

type Service struct {
	repo       *Repository
	commitRepo *commit.Repository
	syncSvc    *syncbranch.Service
	cfgSvc     *configops.Service
	secrets    *secretbox.Box
}

func NewService(repo *Repository, commitRepo *commit.Repository, syncSvc *syncbranch.Service, cfgSvc *configops.Service, secrets *secretbox.Box) *Service {
	return &Service{
		repo:       repo,
		commitRepo: commitRepo,
		syncSvc:    syncSvc,
		cfgSvc:     cfgSvc,
		secrets:    secrets,
	}
}

func (s *Service) PreviewCommits(ctx context.Context, commitIDs []string) (*changeops.PRPreview, error) {
	liveRev := uint64(0)
	if active, err := s.syncSvc.GetActiveRelease(ctx); err == nil && active != nil {
		liveRev = active.Revision
	}
	commits, parts, err := s.commitRepo.LoadRawByIDs(ctx, commitIDs)
	if err != nil {
		return nil, err
	}
	checks := make([]changeops.PRCheck, 0, 4)
	if len(commits) == 0 {
		checks = append(checks, changeops.PRCheck{
			ID:     "commits",
			Name:   "Commits selected",
			Status: "fail",
			Detail: "Select at least one commit to compare and open a Pull Request.",
		})
		return &changeops.PRPreview{
			BaseRevision: liveRev,
			Diff:         &changeops.DiffSummary{BaseRevision: liveRev, Items: []changeops.DiffItem{}, Domains: map[string]changeops.DomainDiff{}},
			Commits:      []changeops.Commit{},
			Checks:       checks,
			CanCreate:    false,
		}, nil
	}

	mergedCount := 0
	staleCount := 0
	for _, c := range commits {
		if c.MergedPRID != nil && *c.MergedPRID != "" {
			mergedCount++
		}
		if c.BaseRevision < liveRev {
			staleCount++
		}
	}
	if mergedCount > 0 {
		checks = append(checks, changeops.PRCheck{
			ID:     "commits",
			Name:   "Commits selected",
			Status: "warn",
			Detail: fmt.Sprintf("%d commit(s) selected (%d already merged in an earlier PR)", len(commits), mergedCount),
		})
	} else {
		checks = append(checks, changeops.PRCheck{
			ID:     "commits",
			Name:   "Commits selected",
			Status: "pass",
			Detail: fmt.Sprintf("%d unmerged commit(s) ready to bundle", len(commits)),
		})
	}

	if staleCount > 0 {
		checks = append(checks, changeops.PRCheck{
			ID:     "base_sync",
			Name:   "Base revision sync",
			Status: "warn",
			Detail: fmt.Sprintf("%d commit(s) were created against an older revision than live rev #%d — review diff carefully for conflicts", staleCount, liveRev),
		})
	} else {
		checks = append(checks, changeops.PRCheck{
			ID:     "base_sync",
			Name:   "Base revision sync",
			Status: "pass",
			Detail: fmt.Sprintf("All commits align with live Release rev #%d", liveRev),
		})
	}

	merged := changeops.MergeCommitPayloads(parts)
	payloadBytes, _ := json.Marshal(merged)
	diff, err := changeops.ComputePayloadDiff(ctx, s.syncSvc, merged.Mode, payloadBytes)
	if err != nil {
		return nil, err
	}

	baseDraft, err := s.syncSvc.ReadWorkingDraft(ctx)
	if err != nil {
		return nil, err
	}
	canCreate := true
	summary := fmt.Sprintf("commits=%d listeners=%d upstreams=%d routes=%d plugins=%d",
		len(commits), len(merged.Listeners), len(merged.Upstreams), len(merged.Routes), len(merged.Plugins))
	contentHash := ""

	targetDraft, applyErr := changeops.ApplyImportToWorkingDraft(baseDraft, merged, s.secrets)
	if applyErr != nil {
		canCreate = false
		checks = append(checks, changeops.PRCheck{
			ID:     "compiler",
			Name:   "Schema & reference compiler",
			Status: "fail",
			Detail: applyErr.Error(),
		})
	} else {
		compiled, compErr := s.syncSvc.CompilePreview(ctx, targetDraft, liveRev+1)
		if compErr != nil {
			canCreate = false
			checks = append(checks, changeops.PRCheck{
				ID:     "compiler",
				Name:   "Schema & reference compiler",
				Status: "fail",
				Detail: compErr.Error(),
			})
		} else {
			summary = compiled.Summary
			contentHash = compiled.ContentHash
			checks = append(checks, changeops.PRCheck{
				ID:     "compiler",
				Name:   "Schema & reference compiler",
				Status: "pass",
				Detail: fmt.Sprintf("Compiled cleanly (%s) · hash %s", compiled.Summary, compiled.ContentHash[:12]),
			})
		}
	}

	if diff.HasChanges {
		checks = append(checks, changeops.PRCheck{
			ID:     "diff",
			Name:   "Effective config diff",
			Status: "pass",
			Detail: fmt.Sprintf("+%d added · ~%d modified · -%d removed vs live rev #%d", diff.Added, diff.Modified, diff.Removed, liveRev),
		})
	} else {
		checks = append(checks, changeops.PRCheck{
			ID:     "diff",
			Name:   "Effective config diff",
			Status: "warn",
			Detail: fmt.Sprintf("No net difference against live rev #%d", liveRev),
		})
	}

	return &changeops.PRPreview{
		BaseRevision: liveRev,
		Diff:         diff,
		Commits:      commits,
		Checks:       checks,
		CanCreate:    canCreate,
		Summary:      summary,
		ContentHash:  contentHash,
	}, nil
}

func (s *Service) Create(ctx context.Context, actor user.Actor, title, desc, kind string, commitIDs []string) (*changeops.ChangeRequest, error) {
	title = strings.TrimSpace(title)
	if len(title) < 2 || len(title) > 200 {
		return nil, errx.Validation("invalid_title", "PR title must be 2..200 characters")
	}
	kind = strings.ToLower(strings.TrimSpace(kind))
	if kind == "" {
		if len(commitIDs) > 0 {
			kind = "commit_bundle"
		} else {
			kind = "draft_release"
		}
	}

	var baseRev uint64
	var payloadBytes, diffBytes []byte
	var payloadHash, summary, mode string

	if kind == "draft_release" {
		diff, compiled, err := changeops.ComputeDraftDiff(ctx, s.syncSvc)
		if err != nil {
			return nil, err
		}
		baseRev = diff.BaseRevision
		draft, err := s.syncSvc.ReadWorkingDraft(ctx)
		if err != nil {
			return nil, err
		}
		payloadBytes, _ = json.Marshal(draft)
		diffBytes, _ = json.Marshal(diff)
		payloadHash = compiled.ContentHash
		summary = compiled.Summary
		mode = "replace"
		commitIDs = []string{}
	} else if kind == "commit_bundle" {
		if len(commitIDs) == 0 {
			return nil, errx.Validation("missing_commits", "commit_bundle PR requires at least one commit_id")
		}
		commits, parts, err := s.commitRepo.LoadRawByIDs(ctx, commitIDs)
		if err != nil {
			return nil, err
		}
		commitIDs = make([]string, 0, len(commits))
		for _, c := range commits {
			commitIDs = append(commitIDs, c.ID)
		}
		merged := changeops.MergeCommitPayloads(parts)
		payloadBytes, _ = json.Marshal(merged)
		sum := sha256.Sum256(payloadBytes)
		payloadHash = hex.EncodeToString(sum[:])

		diff, err := changeops.ComputePayloadDiff(ctx, s.syncSvc, merged.Mode, payloadBytes)
		if err != nil {
			return nil, err
		}
		baseDraft, err := s.syncSvc.ReadWorkingDraft(ctx)
		if err != nil {
			return nil, err
		}
		targetDraft, err := changeops.ApplyImportToWorkingDraft(baseDraft, merged, s.secrets)
		if err != nil {
			return nil, err
		}
		compiled, err := s.syncSvc.CompilePreview(ctx, targetDraft, diff.BaseRevision+1)
		if err != nil {
			return nil, err
		}
		diffBytes, _ = json.Marshal(diff)
		baseRev = diff.BaseRevision
		mode = merged.Mode
		summary = compiled.Summary
	} else {
		return nil, errx.Validation("invalid_pr_kind", "kind must be 'draft_release' or 'commit_bundle'")
	}

	cidBytes, _ := json.Marshal(commitIDs)
	return s.repo.Insert(ctx, errx.NewID("pr"), kind, title, strings.TrimSpace(desc), mode, baseRev,
		string(cidBytes), string(payloadBytes), payloadHash, string(diffBytes), summary, actor.ID, actor.Username)
}

func (s *Service) List(ctx context.Context, status string) ([]changeops.ChangeRequest, error) {
	return s.repo.List(ctx, status)
}

func (s *Service) GetDetail(ctx context.Context, id string) (*changeops.ChangeRequestDetail, error) {
	rawPR, err := s.repo.GetRaw(ctx, id)
	if err != nil {
		return nil, err
	}
	comments, err := s.repo.ListComments(ctx, id)
	if err != nil {
		return nil, err
	}
	liveRev := uint64(0)
	if active, err := s.syncSvc.GetActiveRelease(ctx); err == nil && active != nil {
		liveRev = active.Revision
	}
	staleBase := (rawPR.Status == "open" || rawPR.Status == "approved") && liveRev > rawPR.BaseRevision

	commits := []changeops.Commit{}
	if len(rawPR.CommitIDs) > 0 {
		if loaded, _, err := s.commitRepo.LoadRawByIDs(ctx, rawPR.CommitIDs); err == nil {
			commits = loaded
		}
	}

	checks := make([]changeops.PRCheck, 0, 3)
	if staleBase {
		checks = append(checks, changeops.PRCheck{
			ID:     "base_sync",
			Name:   "Base revision sync",
			Status: "fail",
			Detail: fmt.Sprintf("Base rev #%d is behind live rev #%d — rebase and re-approve required", rawPR.BaseRevision, liveRev),
		})
	} else {
		checks = append(checks, changeops.PRCheck{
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
					if targetDraft, err := changeops.ApplyImportToWorkingDraft(baseDraft, importReq, s.secrets); err != nil {
						checks = append(checks, changeops.PRCheck{ID: "compiler", Name: "Schema & reference compiler", Status: "fail", Detail: err.Error()})
					} else if compiled, err := s.syncSvc.CompilePreview(ctx, targetDraft, liveRev+1); err != nil {
						checks = append(checks, changeops.PRCheck{ID: "compiler", Name: "Schema & reference compiler", Status: "fail", Detail: err.Error()})
					} else {
						checks = append(checks, changeops.PRCheck{ID: "compiler", Name: "Schema & reference compiler", Status: "pass", Detail: fmt.Sprintf("Compiled cleanly (%s)", compiled.Summary)})
					}
				}
			}
		} else {
			checks = append(checks, changeops.PRCheck{ID: "compiler", Name: "Schema & reference compiler", Status: "pass", Detail: rawPR.Summary})
		}
	}

	switch rawPR.Status {
	case "approved", "merged":
		reviewer := "reviewer"
		if rawPR.ReviewerName != nil && *rawPR.ReviewerName != "" {
			reviewer = *rawPR.ReviewerName
		}
		checks = append(checks, changeops.PRCheck{ID: "review", Name: "Peer review approval", Status: "pass", Detail: fmt.Sprintf("Approved by %s", reviewer)})
	case "rejected":
		checks = append(checks, changeops.PRCheck{ID: "review", Name: "Peer review approval", Status: "fail", Detail: "Changes requested / rejected"})
	default:
		checks = append(checks, changeops.PRCheck{ID: "review", Name: "Peer review approval", Status: "warn", Detail: "Waiting for peer review approval before merge"})
	}

	var ds changeops.DiffSummary
	if len(rawPR.Diff) > 0 && json.Unmarshal(rawPR.Diff, &ds) == nil && ds.Items != nil {
	} else {
		ds.Items = []changeops.DiffItem{}
	}
	redacted := *rawPR
	redacted.Payload = secretbox.RedactJSON(redacted.Payload, secretbox.AllConfigSecretKeys())
	redacted.Diff = secretbox.RedactJSON(redacted.Diff, secretbox.AllConfigSecretKeys())
	return &changeops.ChangeRequestDetail{
		ChangeRequest: redacted,
		LiveRevision:  liveRev,
		StaleBase:     staleBase,
		DiffSummary:   &ds,
		Comments:      comments,
		Commits:       commits,
		Checks:        checks,
	}, nil
}

func (s *Service) Rebase(ctx context.Context, id string) (*changeops.ChangeRequestDetail, error) {
	pr, err := s.repo.GetRaw(ctx, id)
	if err != nil {
		return nil, err
	}
	if pr.Status != "open" && pr.Status != "approved" {
		return nil, errx.Conflict("pr_not_rebaseable", fmt.Sprintf("cannot rebase change request in status %q", pr.Status), nil)
	}

	var baseRev uint64
	var payloadBytes, diffBytes []byte
	var payloadHash, summary string

	if pr.Kind == "draft_release" {
		diff, compiled, err := changeops.ComputeDraftDiff(ctx, s.syncSvc)
		if err != nil {
			return nil, err
		}
		draft, err := s.syncSvc.ReadWorkingDraft(ctx)
		if err != nil {
			return nil, err
		}
		baseRev = diff.BaseRevision
		payloadBytes, _ = json.Marshal(draft)
		diffBytes, _ = json.Marshal(diff)
		payloadHash = compiled.ContentHash
		summary = compiled.Summary
	} else {
		diff, err := changeops.ComputePayloadDiff(ctx, s.syncSvc, pr.Mode, pr.Payload)
		if err != nil {
			return nil, err
		}
		baseRev = diff.BaseRevision
		payloadBytes = pr.Payload
		diffBytes, _ = json.Marshal(diff)
		payloadHash = pr.PayloadHash
		summary = pr.Summary
	}

	if err := s.repo.UpdateRebaseCAS(ctx, id, pr.Status, pr.BaseRevision, baseRev, string(payloadBytes), payloadHash, string(diffBytes), summary); err != nil {
		return nil, err
	}
	return s.GetDetail(ctx, id)
}

func (s *Service) AddComment(ctx context.Context, prID string, actor user.Actor, body string) (*changeops.PRComment, error) {
	body = strings.TrimSpace(body)
	if body == "" || len(body) > 4000 {
		return nil, errx.Validation("invalid_comment", "comment body must be 1..4000 characters")
	}
	if _, err := s.repo.Get(ctx, prID); err != nil {
		return nil, err
	}
	return s.repo.InsertComment(ctx, prID, actor.ID, actor.Username, body)
}

func (s *Service) Review(ctx context.Context, id string, actor user.Actor, approve bool, comment string) (*changeops.ChangeRequest, error) {
	pr, err := s.repo.Get(ctx, id)
	if err != nil {
		return nil, err
	}
	if pr.Status != "open" {
		return nil, errx.Conflict("pr_not_open", fmt.Sprintf("change request is already %q", pr.Status), nil)
	}
	if approve && pr.AuthorID == actor.ID && actor.Role != "admin" {
		return nil, errx.Forbidden("self_approval_forbidden", "non-admin authors cannot approve their own change request")
	}
	nextStatus := "rejected"
	if approve {
		nextStatus = "approved"
	}
	if err := s.repo.UpdateReviewCAS(ctx, id, nextStatus, actor.ID, actor.Username, strings.TrimSpace(comment)); err != nil {
		return nil, err
	}
	return s.repo.Get(ctx, id)
}

func (s *Service) Merge(ctx context.Context, id string, actor user.Actor) (*changeops.ChangeRequest, *syncbranch.Release, error) {
	pr, err := s.repo.GetRaw(ctx, id)
	if err != nil {
		return nil, nil, err
	}
	if pr.Status != "approved" {
		return nil, nil, errx.Conflict("pr_not_approved", fmt.Sprintf("change request must be 'approved' before merge (current: %q)", pr.Status), nil)
	}

	if err := s.repo.ClaimMergeLocked(ctx, id, pr.BaseRevision); err != nil {
		return nil, nil, err
	}

	var rel *syncbranch.Release
	prID := pr.ID
	expectedBase := pr.BaseRevision
	if pr.Kind == "commit_bundle" {
		var importReq configops.ImportRequest
		if err := json.Unmarshal(pr.Payload, &importReq); err != nil {
			s.repo.RevertMergeClaim(ctx, id)
			return nil, nil, errx.Internal("decode PR commit payload", err)
		}
		if _, err := s.cfgSvc.ApplyToDraft(ctx, importReq); err != nil {
			s.repo.RevertMergeClaim(ctx, id)
			return nil, nil, err
		}
		rel, err = s.syncSvc.PublishWorkingDraftAtBase(ctx, &expectedBase, pr.Title, &prID, actor.Username)
		if err != nil {
			s.repo.RevertMergeClaim(ctx, id)
			return nil, nil, err
		}
	} else {
		var draft syncbranch.WorkingDraft
		if err := json.Unmarshal(pr.Payload, &draft); err != nil {
			s.repo.RevertMergeClaim(ctx, id)
			return nil, nil, errx.Internal("decode PR draft snapshot", err)
		}
		rel, err = s.syncSvc.PublishDraftAtBase(ctx, draft, &expectedBase, pr.Title, &prID, actor.Username)
		if err != nil {
			s.repo.RevertMergeClaim(ctx, id)
			return nil, nil, err
		}
	}

	if err := s.repo.MarkMerged(ctx, id, rel.Revision); err != nil {
		return nil, rel, err
	}
	s.commitRepo.MarkMerged(ctx, id, pr.CommitIDs)
	updated, err := s.repo.Get(ctx, id)
	return updated, rel, err
}
