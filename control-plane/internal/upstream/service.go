package upstream

import (
	"context"
	"encoding/json"
	"strings"

	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
)

type Service struct {
	repo    *Repository
	secrets *secretbox.Box
}

func NewService(repo *Repository, secrets *secretbox.Box) *Service {
	return &Service{repo: repo, secrets: secrets}
}

func Redact(item Upstream) Upstream {
	item.TLS = secretbox.RedactJSON(item.TLS, secretbox.TLSSecretKeys)
	return item
}

func (s *Service) List(ctx context.Context, limit, offset int, enabled *bool) ([]Upstream, int64, error) {
	items, total, err := s.repo.List(ctx, limit, offset, enabled)
	if err != nil {
		return nil, 0, err
	}
	for i := range items {
		items[i] = Redact(items[i])
	}
	return items, total, nil
}

func (s *Service) Get(ctx context.Context, id string) (*Upstream, error) {
	item, err := s.repo.Get(ctx, id)
	if err != nil {
		return nil, err
	}
	redacted := Redact(*item)
	return &redacted, nil
}

func (s *Service) Create(ctx context.Context, req UpsertRequest) (*Upstream, bool, error) {
	id := strings.TrimSpace(req.ID)
	if id == "" {
		id = errx.NewID("ups")
	}
	return s.save(ctx, id, req, nil)
}

func (s *Service) Upsert(ctx context.Context, id string, req UpsertRequest, ifMatch *int64) (*Upstream, bool, error) {
	return s.save(ctx, strings.TrimSpace(id), req, ifMatch)
}

func (s *Service) save(ctx context.Context, id string, req UpsertRequest, ifMatch *int64) (*Upstream, bool, error) {
	if err := ValidateAndNormalize(id, &req); err != nil {
		return nil, false, err
	}
	var existingTLS json.RawMessage
	if prev, err := s.repo.Get(ctx, id); err == nil && prev != nil {
		existingTLS = prev.TLS
	}
	var err error
	req.TLS, err = s.secrets.SealJSON(req.TLS, existingTLS, secretbox.TLSSecretKeys)
	if err != nil {
		return nil, false, errx.Internal("encrypt upstream tls secret", err)
	}
	saved, created, err := s.repo.Upsert(ctx, id, req, ifMatch)
	if err != nil {
		return nil, false, err
	}
	redacted := Redact(*saved)
	return &redacted, created, nil
}

func (s *Service) Delete(ctx context.Context, id string) error {
	return s.repo.Delete(ctx, id)
}
