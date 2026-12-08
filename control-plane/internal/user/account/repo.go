package account

import (
	"context"
	"crypto/sha256"
	"database/sql"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"

	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

type Repository struct {
	store *db.Store
}

func NewRepository(store *db.Store) *Repository {
	return &Repository{store: store}
}

func (r *Repository) FindPasswordByUsername(ctx context.Context, username string) (string, string, error) {
	var id, passHash string
	err := r.store.QueryRow(ctx, `SELECT id, password_hash FROM users WHERE username = ?`, username).Scan(&id, &passHash)
	if errors.Is(err, sql.ErrNoRows) {
		return "", "", nil
	}
	if err != nil {
		return "", "", errx.Internal("query user password", err)
	}
	return id, passHash, nil
}

func (r *Repository) UpdatePassword(ctx context.Context, userID, passHash string) error {
	if _, err := r.store.Exec(ctx, `
		UPDATE users SET password_hash = ?, must_change_password = FALSE, updated_at = ? WHERE id = ?
	`, passHash, r.store.NowArg(), userID); err != nil {
		return errx.Internal("update password", err)
	}
	return nil
}

func (r *Repository) GetUser(ctx context.Context, id string) (*user.User, error) {
	var u user.User
	err := r.store.QueryRow(ctx, `
		SELECT id, username, first_name, last_name, email, phone, department, bio,
		       (avatar_etag <> ''), avatar_etag, totp_enabled,
		       role, enabled, must_change_password, created_at, updated_at
		FROM users WHERE id = ?
	`, id).Scan(
		&u.ID, &u.Username, &u.FirstName, &u.LastName, &u.Email, &u.Phone, &u.Department, &u.Bio,
		&u.HasAvatar, &u.AvatarETag, &u.TOTPEnabled,
		&u.Role, &u.Enabled, &u.MustChangePassword, db.ScanTime(&u.CreatedAt), db.ScanTime(&u.UpdatedAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("user_not_found", fmt.Sprintf("user %q not found", id))
	}
	if err != nil {
		return nil, errx.Internal("query user", err)
	}
	u.Permissions, _ = r.permissionsForUser(ctx, u.ID, u.Role)
	return &u, nil
}

func (r *Repository) permissionsForUser(ctx context.Context, userID, primaryRole string) ([]string, error) {
	if primaryRole == "admin" {
		return []string{"*"}, nil
	}
	rows, err := r.store.Query(ctx, `
		SELECT DISTINCT rp.permission
		FROM role_permissions rp
		JOIN roles ro ON ro.id = rp.role_id
		LEFT JOIN user_roles ur ON ur.role_id = ro.id AND ur.user_id = ?
		WHERE ur.user_id IS NOT NULL OR ro.name = ?
		ORDER BY rp.permission ASC
	`, userID, primaryRole)
	if err != nil {
		return []string{}, err
	}
	defer func() { _ = rows.Close() }()
	var perms []string
	for rows.Next() {
		var p string
		if err := rows.Scan(&p); err == nil {
			perms = append(perms, p)
		}
	}
	if perms == nil {
		perms = []string{}
	}
	return perms, nil
}

func (r *Repository) UpdateProfile(ctx context.Context, userID string, p user.ProfileUpdate) (*user.User, error) {
	if _, err := r.store.Exec(ctx, `
		UPDATE users
		SET first_name = ?, last_name = ?, email = ?, phone = ?, department = ?, bio = ?, updated_at = ?
		WHERE id = ?
	`, p.FirstName, p.LastName, p.Email, p.Phone, p.Department, p.Bio, r.store.NowArg(), userID); err != nil {
		return nil, errx.Internal("update profile", err)
	}
	return r.GetUser(ctx, userID)
}

func (r *Repository) SetAvatar(ctx context.Context, userID string, data []byte, mime string) (string, error) {
	sum := sha256.Sum256(data)
	etag := hex.EncodeToString(sum[:8])
	if _, err := r.store.Exec(ctx, `
		UPDATE users SET avatar_bytes = ?, avatar_mime = ?, avatar_etag = ?, updated_at = ? WHERE id = ?
	`, data, mime, etag, r.store.NowArg(), userID); err != nil {
		return "", errx.Internal("save avatar", err)
	}
	return etag, nil
}

func (r *Repository) ClearAvatar(ctx context.Context, userID string) error {
	if _, err := r.store.Exec(ctx, `
		UPDATE users SET avatar_bytes = NULL, avatar_mime = '', avatar_etag = '', updated_at = ? WHERE id = ?
	`, r.store.NowArg(), userID); err != nil {
		return errx.Internal("clear avatar", err)
	}
	return nil
}

func (r *Repository) GetAvatar(ctx context.Context, userID string) ([]byte, string, string, error) {
	var data []byte
	var mime, etag string
	err := r.store.QueryRow(ctx, `
		SELECT avatar_bytes, avatar_mime, avatar_etag FROM users WHERE id = ?
	`, userID).Scan(&data, &mime, &etag)
	if errors.Is(err, sql.ErrNoRows) || len(data) == 0 {
		return nil, "", "", errx.NotFound("avatar_not_found", "no avatar set")
	}
	if err != nil {
		return nil, "", "", errx.Internal("load avatar", err)
	}
	return data, mime, etag, nil
}

func (r *Repository) ListUserSessions(ctx context.Context, userID, currentHash string) ([]user.SessionInfo, error) {
	rows, err := r.store.Query(ctx, `
		SELECT id, token_hash, remote_ip, user_agent, created_at, expires_at
		FROM sessions
		WHERE user_id = ? AND expires_at > ?
		ORDER BY created_at DESC
	`, userID, r.store.NowArg())
	if err != nil {
		return nil, errx.Internal("list user sessions", err)
	}
	defer func() { _ = rows.Close() }()

	var out []user.SessionInfo
	for rows.Next() {
		var s user.SessionInfo
		var tokHash string
		if err := rows.Scan(&s.ID, &tokHash, &s.RemoteIP, &s.UserAgent, db.ScanTime(&s.CreatedAt), db.ScanTime(&s.ExpiresAt)); err != nil {
			return nil, errx.Internal("scan session", err)
		}
		s.Current = tokHash == currentHash
		out = append(out, s)
	}
	if out == nil {
		out = []user.SessionInfo{}
	}
	return out, nil
}

func (r *Repository) DeleteUserSessionByID(ctx context.Context, userID, sessionID string) (string, error) {
	var tokHash string
	err := r.store.QueryRow(ctx, `
		SELECT token_hash FROM sessions WHERE id = ? AND user_id = ?
	`, sessionID, userID).Scan(&tokHash)
	if errors.Is(err, sql.ErrNoRows) {
		return "", errx.NotFound("session_not_found", "session not found")
	}
	if err != nil {
		return "", errx.Internal("lookup session", err)
	}
	if _, err := r.store.Exec(ctx, `DELETE FROM sessions WHERE token_hash = ?`, tokHash); err != nil {
		return "", errx.Internal("delete session", err)
	}
	return tokHash, nil
}

func (r *Repository) DeleteOtherSessions(ctx context.Context, userID, keepTokenHash string) ([]string, error) {
	rows, err := r.store.Query(ctx, `
		SELECT token_hash FROM sessions WHERE user_id = ? AND token_hash <> ?
	`, userID, keepTokenHash)
	if err != nil {
		return nil, errx.Internal("list other sessions", err)
	}
	var hashes []string
	for rows.Next() {
		var h string
		if err := rows.Scan(&h); err == nil {
			hashes = append(hashes, h)
		}
	}
	_ = rows.Close()

	if _, err := r.store.Exec(ctx, `
		DELETE FROM sessions WHERE user_id = ? AND token_hash <> ?
	`, userID, keepTokenHash); err != nil {
		return nil, errx.Internal("delete other sessions", err)
	}
	return hashes, nil
}

func (r *Repository) GetTOTPState(ctx context.Context, userID string) (secret string, enabled bool, recoveryHashes []string, err error) {
	var rawHashes string
	err = r.store.QueryRow(ctx, `
		SELECT totp_secret, totp_enabled, totp_recovery_hashes FROM users WHERE id = ?
	`, userID).Scan(&secret, &enabled, &rawHashes)
	if errors.Is(err, sql.ErrNoRows) {
		return "", false, nil, errx.NotFound("user_not_found", "user not found")
	}
	if err != nil {
		return "", false, nil, errx.Internal("load totp state", err)
	}
	if rawHashes != "" {
		_ = json.Unmarshal([]byte(rawHashes), &recoveryHashes)
	}
	if recoveryHashes == nil {
		recoveryHashes = []string{}
	}
	return secret, enabled, recoveryHashes, nil
}

func (r *Repository) SetPendingTOTPSecret(ctx context.Context, userID, sealedSecret string) error {
	_, err := r.store.Exec(ctx, `
		UPDATE users SET totp_secret = ?, updated_at = ? WHERE id = ? AND totp_enabled = FALSE
	`, sealedSecret, r.store.NowArg(), userID)
	if err != nil {
		return errx.Internal("store pending totp secret", err)
	}
	return nil
}

func (r *Repository) EnableTOTP(ctx context.Context, userID, sealedSecret string, recoveryHashes []string) error {
	raw, _ := json.Marshal(recoveryHashes)
	_, err := r.store.Exec(ctx, `
		UPDATE users SET totp_secret = ?, totp_enabled = TRUE, totp_recovery_hashes = ?, updated_at = ? WHERE id = ?
	`, sealedSecret, string(raw), r.store.NowArg(), userID)
	if err != nil {
		return errx.Internal("enable totp", err)
	}
	return nil
}

func (r *Repository) UpdateTOTPRecoveryHashes(ctx context.Context, userID string, recoveryHashes []string) error {
	raw, _ := json.Marshal(recoveryHashes)
	_, err := r.store.Exec(ctx, `
		UPDATE users SET totp_recovery_hashes = ?, updated_at = ? WHERE id = ?
	`, string(raw), r.store.NowArg(), userID)
	if err != nil {
		return errx.Internal("update recovery hashes", err)
	}
	return nil
}

func (r *Repository) DisableTOTP(ctx context.Context, userID string) error {
	_, err := r.store.Exec(ctx, `
		UPDATE users SET totp_secret = '', totp_enabled = FALSE, totp_recovery_hashes = '[]', updated_at = ? WHERE id = ?
	`, r.store.NowArg(), userID)
	if err != nil {
		return errx.Internal("disable totp", err)
	}
	return nil
}

func (r *Repository) ListPublicOIDCProviders(ctx context.Context) ([]user.PublicOIDCProvider, error) {
	rows, err := r.store.Query(ctx, `
		SELECT id, slug, name, provider_type FROM oidc_providers WHERE enabled = TRUE ORDER BY name ASC
	`)
	if err != nil {
		return nil, errx.Internal("list public oidc providers", err)
	}
	defer func() { _ = rows.Close() }()

	var out []user.PublicOIDCProvider
	for rows.Next() {
		var p user.PublicOIDCProvider
		if err := rows.Scan(&p.ID, &p.Slug, &p.Name, &p.ProviderType); err != nil {
			return nil, errx.Internal("scan public oidc provider", err)
		}
		out = append(out, p)
	}
	if out == nil {
		out = []user.PublicOIDCProvider{}
	}
	return out, nil
}

func (r *Repository) ListUserIdentities(ctx context.Context, userID string) ([]user.UserIdentity, error) {
	rows, err := r.store.Query(ctx, `
		SELECT ui.id, ui.user_id, ui.provider_id, p.slug, p.name, p.provider_type,
		       ui.subject, ui.external_email, ui.external_name, ui.linked_at, ui.last_login_at
		FROM user_identities ui
		JOIN oidc_providers p ON p.id = ui.provider_id
		WHERE ui.user_id = ?
		ORDER BY p.name ASC
	`, userID)
	if err != nil {
		return nil, errx.Internal("list user identities", err)
	}
	defer func() { _ = rows.Close() }()

	var out []user.UserIdentity
	for rows.Next() {
		var u user.UserIdentity
		if err := rows.Scan(
			&u.ID, &u.UserID, &u.ProviderID, &u.ProviderSlug, &u.ProviderName, &u.ProviderType,
			&u.Subject, &u.ExternalEmail, &u.ExternalName, db.ScanTime(&u.LinkedAt), db.ScanNullTime(&u.LastLoginAt),
		); err != nil {
			return nil, errx.Internal("scan user identity", err)
		}
		out = append(out, u)
	}
	if out == nil {
		out = []user.UserIdentity{}
	}
	return out, nil
}

func (r *Repository) UnlinkUserIdentity(ctx context.Context, userID, identityID string) error {
	res, err := r.store.Exec(ctx, `DELETE FROM user_identities WHERE id = ? AND user_id = ?`, identityID, userID)
	if err != nil {
		return errx.Internal("unlink identity", err)
	}
	n, _ := res.RowsAffected()
	if n == 0 {
		return errx.NotFound("identity_not_found", "linked account not found")
	}
	return nil
}
