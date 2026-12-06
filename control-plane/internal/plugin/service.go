package plugin

import (
	"context"
	"strings"

	"github.com/phucle/velda-edge/control-plane/internal/platform/httpx"
)

type Service struct {
	repo *Repository
}

func NewService(repo *Repository) *Service {
	return &Service{repo: repo}
}

func (s *Service) List(ctx context.Context, q httpx.PageQuery) ([]Plugin, int64, error) {
	return s.repo.List(ctx, q)
}

func (s *Service) Get(ctx context.Context, id string) (*Plugin, error) {
	return s.repo.Get(ctx, id)
}

func (s *Service) Create(ctx context.Context, req UpsertRequest) (*Plugin, bool, error) {
	id := strings.TrimSpace(req.ID)
	if id == "" {
		id = httpx.NewID("plg")
	}
	phase, err := ValidateAndNormalize(id, &req)
	if err != nil {
		return nil, false, err
	}
	return s.repo.Upsert(ctx, id, phase, req, nil)
}

func (s *Service) Upsert(ctx context.Context, id string, req UpsertRequest, ifMatch *int64) (*Plugin, bool, error) {
	id = strings.TrimSpace(id)
	phase, err := ValidateAndNormalize(id, &req)
	if err != nil {
		return nil, false, err
	}
	return s.repo.Upsert(ctx, id, phase, req, ifMatch)
}

func (s *Service) Delete(ctx context.Context, id string) error {
	return s.repo.Delete(ctx, id)
}
