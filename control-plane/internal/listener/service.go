package listener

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

func (s *Service) List(ctx context.Context, q httpx.PageQuery) ([]Listener, int64, error) {
	return s.repo.List(ctx, q)
}

func (s *Service) Get(ctx context.Context, id string) (*Listener, error) {
	return s.repo.Get(ctx, id)
}

func (s *Service) Create(ctx context.Context, req UpsertRequest) (*Listener, bool, error) {
	id := strings.TrimSpace(req.ID)
	if id == "" {
		id = httpx.NewID("lsn")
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
