package account

import (
	"context"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

type Service struct {
	repo        *Repository
	invalidator user.Invalidator
}

func NewService(repo *Repository, invalidator user.Invalidator) *Service {
	return &Service{
		repo:        repo,
		invalidator: invalidator,
	}
}

func (s *Service) UpdateProfile(ctx context.Context, userID, firstName, lastName, email, phone, department, bio string) (*user.User, error) {
	u, err := s.repo.UpdateProfile(ctx, userID, firstName, lastName, email, phone, department, bio)
	if err != nil {
		return nil, err
	}
	if s.invalidator != nil {
		s.invalidator.Invalidate(ctx, "user:"+userID)
	}
	return u, nil
}

func (s *Service) UploadAvatar(ctx context.Context, userID string, data []byte, mime string) (string, error) {
	etag, err := s.repo.SetAvatar(ctx, userID, data, mime)
	if err != nil {
		return "", err
	}
	if s.invalidator != nil {
		s.invalidator.Invalidate(ctx, "user:"+userID)
	}
	return etag, nil
}

func (s *Service) ClearAvatar(ctx context.Context, userID string) error {
	if err := s.repo.ClearAvatar(ctx, userID); err != nil {
		return err
	}
	if s.invalidator != nil {
		s.invalidator.Invalidate(ctx, "user:"+userID)
	}
	return nil
}

func (s *Service) GetAvatar(ctx context.Context, userID string) ([]byte, string, string, error) {
	return s.repo.GetAvatar(ctx, userID)
}

func (s *Service) ChangePassword(ctx context.Context, userID, currentPassword, newPassword, currentCookie string) error {
	state, err := s.repo.GetUserAuthState(ctx, userID)
	if err != nil {
		return errx.Unauthorized("unauthorized", "user not found")
	}
	if !user.VerifyPassword(state.PasswordHash, currentPassword) {
		return errx.Unauthorized("invalid_password", "current password is incorrect")
	}
	newHash, err := user.HashPassword(newPassword)
	if err != nil {
		return errx.Internal("hash password", err)
	}
	if err := s.repo.UpdatePassword(ctx, userID, newHash); err != nil {
		return err
	}
	if currentCookie != "" {
		if revoked, err := s.repo.DeleteOtherSessions(ctx, userID, user.HashToken(currentCookie)); err == nil && s.invalidator != nil {
			for _, rh := range revoked {
				s.invalidator.Invalidate(ctx, "session:"+rh)
			}
		}
	}
	if s.invalidator != nil {
		s.invalidator.Invalidate(ctx, "user:"+userID)
	}
	return nil
}

func (s *Service) ListSessions(ctx context.Context, userID, currentCookie string) ([]SessionInfo, error) {
	var currentHash string
	if currentCookie != "" {
		currentHash = user.HashToken(currentCookie)
	}
	return s.repo.ListUserSessions(ctx, userID, currentHash)
}

func (s *Service) RevokeSession(ctx context.Context, userID, sessionID string) error {
	tokHash, err := s.repo.DeleteUserSessionByID(ctx, userID, sessionID)
	if err != nil {
		return err
	}
	if s.invalidator != nil {
		s.invalidator.Invalidate(ctx, "session:"+tokHash)
	}
	return nil
}

func (s *Service) RevokeOtherSessions(ctx context.Context, userID, currentCookie string) (int, error) {
	revoked, err := s.repo.DeleteOtherSessions(ctx, userID, user.HashToken(currentCookie))
	if err != nil {
		return 0, err
	}
	if s.invalidator != nil {
		for _, rh := range revoked {
			s.invalidator.Invalidate(ctx, "session:"+rh)
		}
	}
	return len(revoked), nil
}

func (s *Service) Get2FAStatus(ctx context.Context, userID string) (bool, int, error) {
	state, err := s.repo.GetUserAuthState(ctx, userID)
	if err != nil {
		return false, 0, err
	}
	return state.TOTPEnabled, len(state.RecoveryHashes), nil
}

func (s *Service) Start2FASetup(ctx context.Context, userID, username string) (string, string, error) {
	state, err := s.repo.GetUserAuthState(ctx, userID)
	if err != nil {
		return "", "", err
	}
	if state.TOTPEnabled {
		return "", "", errx.Conflict("totp_already_enabled", "2FA is already enabled on this account", nil)
	}
	secret, err := user.GenerateTOTPSecret()
	if err != nil {
		return "", "", errx.Internal("generate totp secret", err)
	}
	if err := s.repo.SetPendingTOTPSecret(ctx, userID, secret); err != nil {
		return "", "", err
	}
	return secret, user.BuildOTPAuthURI("Velda Edge", username, secret), nil
}

func (s *Service) Confirm2FA(ctx context.Context, userID, code string) ([]string, error) {
	state, err := s.repo.GetUserAuthState(ctx, userID)
	if err != nil {
		return nil, err
	}
	if state.TOTPEnabled {
		return nil, errx.Conflict("totp_already_enabled", "2FA is already enabled", nil)
	}
	if state.TOTPSecret == "" {
		return nil, errx.Validation("totp_setup_required", "start 2FA setup first")
	}
	if !user.VerifyTOTPCode(state.TOTPSecret, code, time.Now()) {
		return nil, errx.Validation("invalid_totp", "verification code is invalid")
	}
	plainCodes, hashes, err := user.GenerateRecoveryCodes(8)
	if err != nil {
		return nil, errx.Internal("generate recovery codes", err)
	}
	if err := s.repo.EnableTOTP(ctx, userID, state.TOTPSecret, hashes); err != nil {
		return nil, err
	}
	if s.invalidator != nil {
		s.invalidator.Invalidate(ctx, "user:"+userID)
	}
	return plainCodes, nil
}

func (s *Service) Disable2FA(ctx context.Context, userID, currentPassword, code string) error {
	state, err := s.repo.GetUserAuthState(ctx, userID)
	if err != nil || !user.VerifyPassword(state.PasswordHash, currentPassword) {
		return errx.Unauthorized("invalid_password", "current password is incorrect")
	}
	if !state.TOTPEnabled {
		return errx.Validation("totp_not_enabled", "2FA is not enabled for this account")
	}
	if !user.VerifyTOTPCode(state.TOTPSecret, code, time.Now()) {
		remaining, ok := user.ConsumeRecoveryCode(state.RecoveryHashes, code)
		if !ok {
			return errx.Unauthorized("invalid_totp", "invalid 2FA code or recovery code")
		}
		if err := s.repo.UpdateTOTPRecoveryHashes(ctx, userID, remaining); err != nil {
			return err
		}
	}
	if err := s.repo.DisableTOTP(ctx, userID); err != nil {
		return err
	}
	if s.invalidator != nil {
		s.invalidator.Invalidate(ctx, "user:"+userID)
	}
	return nil
}

func (s *Service) RegenerateRecoveryCodes(ctx context.Context, userID, currentPassword, code string) ([]string, error) {
	state, err := s.repo.GetUserAuthState(ctx, userID)
	if err != nil || !user.VerifyPassword(state.PasswordHash, currentPassword) {
		return nil, errx.Unauthorized("invalid_password", "current password is incorrect")
	}
	if !state.TOTPEnabled {
		return nil, errx.Validation("totp_not_enabled", "2FA is not enabled for this account")
	}
	if !user.VerifyTOTPCode(state.TOTPSecret, code, time.Now()) {
		if _, ok := user.ConsumeRecoveryCode(state.RecoveryHashes, code); !ok {
			return nil, errx.Unauthorized("invalid_totp", "invalid 2FA code or recovery code")
		}
	}
	plainCodes, hashes, err := user.GenerateRecoveryCodes(8)
	if err != nil {
		return nil, errx.Internal("generate recovery codes", err)
	}
	if err := s.repo.UpdateTOTPRecoveryHashes(ctx, userID, hashes); err != nil {
		return nil, err
	}
	return plainCodes, nil
}

func (s *Service) ListIdentities(ctx context.Context, userID string) ([]user.PublicOIDCProvider, []UserIdentity, error) {
	return s.repo.ListProvidersAndIdentities(ctx, userID)
}

func (s *Service) UnlinkIdentity(ctx context.Context, userID, identityID string) error {
	return s.repo.UnlinkUserIdentity(ctx, userID, identityID)
}
