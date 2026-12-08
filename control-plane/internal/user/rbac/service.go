package rbac

import (
	"context"

	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

type Service struct {
	repo        *Repository
	secrets     *secretbox.Box
	invalidator user.Invalidator
}

func NewService(repo *Repository, secrets *secretbox.Box, invalidator user.Invalidator) *Service {
	if secrets == nil {
		secrets = secretbox.New("")
	}
	return &Service{
		repo:        repo,
		secrets:     secrets,
		invalidator: invalidator,
	}
}

func (s *Service) invalidate(ctx context.Context, event string) {
	if s.invalidator != nil {
		s.invalidator.Invalidate(ctx, event)
	}
}
