package workspace

import (
	"context"
	"encoding/json"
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
	commitSvc *commit.Service
	syncSvc   *syncbranch.Service
	secrets   *secretbox.Box
}

func NewService(commitSvc *commit.Service, syncSvc *syncbranch.Service, secrets *secretbox.Box) *Service {
	return &Service{
		commitSvc: commitSvc,
		syncSvc:   syncSvc,
		secrets:   secrets,
	}
}

func (s *Service) LoadActorWorkspace(ctx context.Context, actorID string) (syncbranch.WorkingDraft, error) {
	base, err := s.syncSvc.ReadWorkingDraft(ctx)
	if err != nil {
		return syncbranch.WorkingDraft{}, err
	}
	if strings.TrimSpace(actorID) == "" {
		return base, nil
	}
	parts, err := s.commitSvc.Repo().ListUnmergedPartsByAuthor(ctx, actorID)
	if err != nil {
		return syncbranch.WorkingDraft{}, err
	}
	if len(parts) == 0 {
		return base, nil
	}
	merged := changeops.MergeCommitPayloads(parts)
	return changeops.ApplyImportToWorkingDraft(base, merged, s.secrets)
}

func (s *Service) StageCommit(ctx context.Context, actor user.Actor, message string, req configops.ImportRequest) (*changeops.Commit, error) {
	req.Mode = "merge"
	raw, err := json.Marshal(req)
	if err != nil {
		return nil, errx.Internal("marshal commit payload", err)
	}
	return s.commitSvc.Create(ctx, actor, message, "merge", raw)
}
