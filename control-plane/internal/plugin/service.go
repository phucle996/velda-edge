package plugin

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

func Redact(item Plugin) Plugin {
	if keys := secretbox.PluginSecretKeys(item.Kind); len(keys) > 0 {
		item.Config = secretbox.RedactJSON(item.Config, keys)
	}
	return item
}

func (s *Service) List(ctx context.Context, limit, offset int, enabled *bool) ([]Plugin, int64, error) {
	items, total, err := s.repo.List(ctx, limit, offset, enabled)
	if err != nil {
		return nil, 0, err
	}
	for i := range items {
		items[i] = Redact(items[i])
	}
	return items, total, nil
}

func (s *Service) Get(ctx context.Context, id string) (*Plugin, error) {
	item, err := s.repo.Get(ctx, id)
	if err != nil {
		return nil, err
	}
	redacted := Redact(*item)
	return &redacted, nil
}

func (s *Service) Create(ctx context.Context, req UpsertRequest) (*Plugin, bool, error) {
	id := strings.TrimSpace(req.ID)
	if id == "" {
		id = errx.NewID("plg")
	}
	return s.save(ctx, id, req, nil)
}

func (s *Service) Upsert(ctx context.Context, id string, req UpsertRequest, ifMatch *int64) (*Plugin, bool, error) {
	return s.save(ctx, strings.TrimSpace(id), req, ifMatch)
}

func (s *Service) save(ctx context.Context, id string, req UpsertRequest, ifMatch *int64) (*Plugin, bool, error) {
	phase, err := ValidateAndNormalize(id, &req)
	if err != nil {
		return nil, false, err
	}
	if keys := secretbox.PluginSecretKeys(req.Kind); len(keys) > 0 {
		var existingCfg json.RawMessage
		if prev, err := s.repo.Get(ctx, id); err == nil && prev != nil {
			existingCfg = prev.Config
		}
		req.Config, err = s.secrets.SealJSON(req.Config, existingCfg, keys)
		if err != nil {
			return nil, false, errx.Internal("encrypt plugin secret", err)
		}
	}
	saved, created, err := s.repo.Upsert(ctx, id, phase, req, ifMatch)
	if err != nil {
		return nil, false, err
	}
	redacted := Redact(*saved)
	return &redacted, created, nil
}

func (s *Service) Delete(ctx context.Context, id string) error {
	return s.repo.Delete(ctx, id)
}
