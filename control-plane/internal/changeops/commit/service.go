package commit

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"strings"

	"github.com/phucle/velda-edge/control-plane/internal/changeops"
	"github.com/phucle/velda-edge/control-plane/internal/configops"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

type Service struct {
	repo    *Repository
	syncSvc *syncbranch.Service
}

func NewService(repo *Repository, syncSvc *syncbranch.Service) *Service {
	return &Service{repo: repo, syncSvc: syncSvc}
}

func (s *Service) Repo() *Repository {
	return s.repo
}

func (s *Service) Create(ctx context.Context, actor user.Actor, message, mode string, payload json.RawMessage) (*changeops.Commit, error) {
	message = strings.TrimSpace(message)
	if len(message) < 2 || len(message) > 200 {
		return nil, errx.Validation("invalid_message", "commit message must be 2..200 characters")
	}
	mode = strings.ToLower(strings.TrimSpace(mode))
	if mode == "" {
		mode = "merge"
	}
	if mode != "merge" && mode != "replace" {
		return nil, errx.Validation("invalid_mode", "mode must be 'merge' or 'replace'")
	}
	var parsed configops.ImportRequest
	if err := json.Unmarshal(payload, &parsed); err != nil {
		return nil, errx.Validation("invalid_payload", fmt.Sprintf("invalid declarative payload: %v", err))
	}
	parsed.Mode = mode
	canonical, _ := json.Marshal(parsed)
	sum := sha256.Sum256(canonical)
	delCount := 0
	if parsed.Deletes != nil {
		delCount = len(parsed.Deletes.Listeners) + len(parsed.Deletes.Upstreams) + len(parsed.Deletes.Routes) +
			len(parsed.Deletes.Plugins) + len(parsed.Deletes.TLS) + len(parsed.Deletes.ETPs)
	}
	summary := fmt.Sprintf("listeners=%d upstreams=%d routes=%d plugins=%d tls=%d etp=%d",
		len(parsed.Listeners), len(parsed.Upstreams), len(parsed.Routes),
		len(parsed.Plugins), len(parsed.TLS), len(parsed.ETPs))
	if delCount > 0 {
		summary += fmt.Sprintf(" deletes=%d", delCount)
	}

	baseRev := uint64(0)
	if active, err := s.syncSvc.GetActiveRelease(ctx); err == nil && active != nil {
		baseRev = active.Revision
	}
	return s.repo.Insert(ctx, errx.NewID("cmt"), actor.ID, actor.Username, baseRev, mode, message, string(canonical), hex.EncodeToString(sum[:]), summary)
}

func (s *Service) List(ctx context.Context, authorID string, unmergedOnly bool) ([]changeops.Commit, error) {
	return s.repo.List(ctx, authorID, unmergedOnly)
}

func (s *Service) Get(ctx context.Context, id string) (*changeops.Commit, error) {
	return s.repo.Get(ctx, id)
}

func (s *Service) Delete(ctx context.Context, id string) error {
	return s.repo.Delete(ctx, id)
}

func (s *Service) ComputeCommitDiff(ctx context.Context, id string) (*changeops.DiffSummary, error) {
	cmt, err := s.repo.Get(ctx, id)
	if err != nil {
		return nil, err
	}
	return changeops.ComputePayloadDiff(ctx, s.syncSvc, cmt.Mode, cmt.Payload)
}

func (s *Service) ComputePayloadDiff(ctx context.Context, mode string, payload json.RawMessage) (*changeops.DiffSummary, error) {
	return changeops.ComputePayloadDiff(ctx, s.syncSvc, mode, payload)
}

func (s *Service) ComputeDraftDiff(ctx context.Context) (*changeops.DiffSummary, *syncbranch.CompiledBundle, error) {
	return changeops.ComputeDraftDiff(ctx, s.syncSvc)
}

func (s *Service) StageImport(ctx context.Context, actor user.Actor, req configops.ImportRequest) (string, error) {
	mode := strings.ToLower(strings.TrimSpace(req.Mode))
	if mode == "" {
		mode = "merge"
	}
	raw, err := json.Marshal(req)
	if err != nil {
		return "", errx.Internal("marshal import commit payload", err)
	}
	cmt, err := s.Create(ctx, actor, fmt.Sprintf("import config bundle (mode=%s)", mode), mode, raw)
	if err != nil {
		return "", err
	}
	return cmt.ID, nil
}
