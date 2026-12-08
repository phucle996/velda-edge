package account

import (
	"context"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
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

func (s *Service) verifySecondFactor(ctx context.Context, userID, code string) error {
	sealed, enabled, hashes, err := s.repo.GetTOTPState(ctx, userID)
	if err != nil {
		return err
	}
	if !enabled {
		return errx.Validation("totp_not_enabled", "2FA is not enabled for this account")
	}
	secret, err := s.secrets.Open(sealed)
	if err != nil {
		return errx.Internal("decrypt totp secret", err)
	}
	if user.VerifyTOTPCode(secret, code, time.Now()) {
		return nil
	}
	remaining, ok := user.ConsumeRecoveryCode(hashes, code)
	if !ok {
		return errx.Unauthorized("invalid_totp", "invalid 2FA code or recovery code")
	}
	return s.repo.UpdateTOTPRecoveryHashes(ctx, userID, remaining)
}
