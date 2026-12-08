package etp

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

func Redact(item ETP) ETP {
	item.Settings = secretbox.RedactJSON(item.Settings, secretbox.ETPSecretKeys)
	item.TLS = secretbox.RedactJSON(item.TLS, secretbox.TLSSecretKeys)
	return item
}

func (s *Service) List(ctx context.Context, limit, offset int, enabled *bool) ([]ETP, int64, error) {
	items, total, err := s.repo.List(ctx, limit, offset, enabled)
	if err != nil {
		return nil, 0, err
	}
	for i := range items {
		items[i] = Redact(items[i])
	}
	return items, total, nil
}

func (s *Service) Get(ctx context.Context, id string) (*ETP, error) {
	item, err := s.repo.Get(ctx, id)
	if err != nil {
		return nil, err
	}
	redacted := Redact(*item)
	return &redacted, nil
}

func (s *Service) Create(ctx context.Context, req UpsertRequest) (*ETP, bool, error) {
	id := strings.TrimSpace(req.ID)
	if id == "" {
		id = errx.NewID("etp")
	}
	return s.save(ctx, id, req, nil)
}

func (s *Service) Upsert(ctx context.Context, id string, req UpsertRequest, ifMatch *int64) (*ETP, bool, error) {
	return s.save(ctx, strings.TrimSpace(id), req, ifMatch)
}

func (s *Service) save(ctx context.Context, id string, req UpsertRequest, ifMatch *int64) (*ETP, bool, error) {
	if err := ValidateAndNormalize(id, &req); err != nil {
		return nil, false, err
	}
	var existingSettings, existingTLS json.RawMessage
	if prev, err := s.repo.Get(ctx, id); err == nil && prev != nil {
		existingSettings = prev.Settings
		existingTLS = prev.TLS
	}
	var err error
	req.Settings, err = s.secrets.SealJSON(req.Settings, existingSettings, secretbox.ETPSecretKeys)
	if err != nil {
		return nil, false, errx.Internal("encrypt etp settings secret", err)
	}
	req.TLS, err = s.secrets.SealJSON(req.TLS, existingTLS, secretbox.TLSSecretKeys)
	if err != nil {
		return nil, false, errx.Internal("encrypt etp tls secret", err)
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
