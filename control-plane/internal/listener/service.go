package listener

import (
	"context"
	"strings"

	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
)

type Service struct {
	repo *Repository
}

func NewService(repo *Repository) *Service {
	return &Service{repo: repo}
}

func (s *Service) List(ctx context.Context, limit, offset int, enabled *bool) ([]Listener, int64, error) {
	return s.repo.List(ctx, limit, offset, enabled)
}

func (s *Service) Get(ctx context.Context, id string) (*Listener, error) {
	return s.repo.Get(ctx, id)
}

func (s *Service) Create(ctx context.Context, req UpsertRequest) (*Listener, bool, error) {
	id := strings.TrimSpace(req.ID)
	if id == "" {
		id = errx.NewID("lsn")
	}
	if err := ValidateAndNormalize(id, &req); err != nil {
		return nil, false, err
	}
	return s.repo.Upsert(ctx, id, req, nil)
}

func (s *Service) Upsert(ctx context.Context, id string, req UpsertRequest, ifMatch *int64) (*Listener, bool, error) {
	id = strings.TrimSpace(id)
	if err := ValidateAndNormalize(id, &req); err != nil {
		return nil, false, err
	}
	return s.repo.Upsert(ctx, id, req, ifMatch)
}

func (s *Service) Delete(ctx context.Context, id string) error {
	return s.repo.Delete(ctx, id)
}
