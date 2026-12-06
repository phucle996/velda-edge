package auth

import (
	"context"
	"crypto/sha256"
	"database/sql"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"strings"

	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
)

func (r *Repository) UpdateProfile(ctx context.Context, userID string, p ProfileUpdate) (*User, error) {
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

func (r *Repository) ListUserSessions(ctx context.Context, userID, currentHash string) ([]SessionInfo, error) {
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

	var out []SessionInfo
	for rows.Next() {
		var s SessionInfo
		var tokHash string
		if err := rows.Scan(&s.ID, &tokHash, &s.RemoteIP, &s.UserAgent, db.ScanTime(&s.CreatedAt), db.ScanTime(&s.ExpiresAt)); err != nil {
			return nil, errx.Internal("scan session", err)
		}
		s.Current = tokHash == currentHash
		out = append(out, s)
	}
	if out == nil {
		out = []SessionInfo{}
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

func (r *Repository) CreateAuthFlow(ctx context.Context, f authFlow) error {
	_, err := r.store.Exec(ctx, `
		INSERT INTO auth_flows (token_hash, kind, user_id, provider_id, code_verifier, expires_at)
		VALUES (?, ?, ?, ?, ?, ?)
	`, f.TokenHash, f.Kind, f.UserID, f.ProviderID, f.CodeVerifier, r.store.TimeArg(f.ExpiresAt))
	if err != nil {
		return errx.Internal("create auth flow", err)
	}
	_, _ = r.store.Exec(ctx, `DELETE FROM auth_flows WHERE expires_at < ?`, r.store.NowArg())
	return nil
}

func (r *Repository) ConsumeAuthFlow(ctx context.Context, tokenHash, kind string) (*authFlow, error) {
	var f authFlow
	err := r.store.QueryRow(ctx, `
		SELECT token_hash, kind, user_id, provider_id, code_verifier, expires_at
		FROM auth_flows
		WHERE token_hash = ? AND kind = ? AND expires_at > ?
	`, tokenHash, kind, r.store.NowArg()).Scan(
		&f.TokenHash, &f.Kind, &f.UserID, &f.ProviderID, &f.CodeVerifier, db.ScanTime(&f.ExpiresAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, nil
	}
	if err != nil {
		return nil, errx.Internal("consume auth flow", err)
	}
	_, _ = r.store.Exec(ctx, `DELETE FROM auth_flows WHERE token_hash = ?`, tokenHash)
	return &f, nil
}

func (r *Repository) ListOIDCProviders(ctx context.Context) ([]OIDCProvider, error) {
	rows, err := r.store.Query(ctx, `
		SELECT id, slug, name, provider_type, issuer_url, auth_url, token_url, userinfo_url,
		       client_id, (client_secret <> ''), scopes, enabled, created_at, updated_at
		FROM oidc_providers
		ORDER BY name ASC
	`)
	if err != nil {
		return nil, errx.Internal("list oidc providers", err)
	}
	defer func() { _ = rows.Close() }()

	var out []OIDCProvider
	for rows.Next() {
		var p OIDCProvider
		if err := rows.Scan(
			&p.ID, &p.Slug, &p.Name, &p.ProviderType, &p.IssuerURL, &p.AuthURL, &p.TokenURL, &p.UserInfoURL,
			&p.ClientID, &p.HasClientSecret, &p.Scopes, &p.Enabled, db.ScanTime(&p.CreatedAt), db.ScanTime(&p.UpdatedAt),
		); err != nil {
			return nil, errx.Internal("scan oidc provider", err)
		}
		out = append(out, p)
	}
	if out == nil {
		out = []OIDCProvider{}
	}
	return out, nil
}

func (r *Repository) ListPublicOIDCProviders(ctx context.Context) ([]PublicOIDCProvider, error) {
	rows, err := r.store.Query(ctx, `
		SELECT id, slug, name, provider_type FROM oidc_providers WHERE enabled = TRUE ORDER BY name ASC
	`)
	if err != nil {
		return nil, errx.Internal("list public oidc providers", err)
	}
	defer func() { _ = rows.Close() }()

	var out []PublicOIDCProvider
	for rows.Next() {
		var p PublicOIDCProvider
		if err := rows.Scan(&p.ID, &p.Slug, &p.Name, &p.ProviderType); err != nil {
			return nil, errx.Internal("scan public oidc provider", err)
		}
		out = append(out, p)
	}
	if out == nil {
		out = []PublicOIDCProvider{}
	}
	return out, nil
}

func (r *Repository) GetOIDCProviderBySlug(ctx context.Context, slug string) (*OIDCProvider, string, error) {
	var p OIDCProvider
	var secret string
	err := r.store.QueryRow(ctx, `
		SELECT id, slug, name, provider_type, issuer_url, auth_url, token_url, userinfo_url,
		       client_id, client_secret, scopes, enabled, created_at, updated_at
		FROM oidc_providers WHERE slug = ?
	`, slug).Scan(
		&p.ID, &p.Slug, &p.Name, &p.ProviderType, &p.IssuerURL, &p.AuthURL, &p.TokenURL, &p.UserInfoURL,
		&p.ClientID, &secret, &p.Scopes, &p.Enabled, db.ScanTime(&p.CreatedAt), db.ScanTime(&p.UpdatedAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, "", errx.NotFound("provider_not_found", fmt.Sprintf("oidc provider %q not found", slug))
	}
	if err != nil {
		return nil, "", errx.Internal("get oidc provider", err)
	}
	p.HasClientSecret = secret != ""
	return &p, secret, nil
}

func (r *Repository) CreateOIDCProvider(ctx context.Context, p OIDCProvider, sealedSecret string) (*OIDCProvider, error) {
	var out OIDCProvider
	var storedSecret string
	err := r.store.QueryRow(ctx, `
		INSERT INTO oidc_providers (
			id, slug, name, provider_type, issuer_url, auth_url, token_url, userinfo_url,
			client_id, client_secret, scopes, enabled
		) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
		RETURNING id, slug, name, provider_type, issuer_url, auth_url, token_url, userinfo_url,
		          client_id, client_secret, scopes, enabled, created_at, updated_at
	`, errx.NewID("idp"), p.Slug, p.Name, p.ProviderType, p.IssuerURL, p.AuthURL, p.TokenURL, p.UserInfoURL,
		p.ClientID, sealedSecret, p.Scopes, p.Enabled).Scan(
		&out.ID, &out.Slug, &out.Name, &out.ProviderType, &out.IssuerURL, &out.AuthURL, &out.TokenURL, &out.UserInfoURL,
		&out.ClientID, &storedSecret, &out.Scopes, &out.Enabled, db.ScanTime(&out.CreatedAt), db.ScanTime(&out.UpdatedAt),
	)
	if err != nil {
		if db.IsUniqueViolation(err) {
			return nil, errx.Conflict("duplicate_slug", fmt.Sprintf("provider slug %q already exists", p.Slug), nil)
		}
		return nil, errx.Internal("create oidc provider", err)
	}
	out.HasClientSecret = storedSecret != ""
	return &out, nil
}

func (r *Repository) UpdateOIDCProvider(ctx context.Context, id string, p OIDCProvider, sealedSecret *string) (*OIDCProvider, error) {
	var out OIDCProvider
	var storedSecret string
	var err error
	if sealedSecret != nil {
		err = r.store.QueryRow(ctx, `
			UPDATE oidc_providers
			SET name = ?, provider_type = ?, issuer_url = ?, auth_url = ?, token_url = ?, userinfo_url = ?,
			    client_id = ?, client_secret = ?, scopes = ?, enabled = ?, updated_at = ?
			WHERE id = ?
			RETURNING id, slug, name, provider_type, issuer_url, auth_url, token_url, userinfo_url,
			          client_id, client_secret, scopes, enabled, created_at, updated_at
		`, p.Name, p.ProviderType, p.IssuerURL, p.AuthURL, p.TokenURL, p.UserInfoURL,
			p.ClientID, *sealedSecret, p.Scopes, p.Enabled, r.store.NowArg(), id).Scan(
			&out.ID, &out.Slug, &out.Name, &out.ProviderType, &out.IssuerURL, &out.AuthURL, &out.TokenURL, &out.UserInfoURL,
			&out.ClientID, &storedSecret, &out.Scopes, &out.Enabled, db.ScanTime(&out.CreatedAt), db.ScanTime(&out.UpdatedAt),
		)
	} else {
		err = r.store.QueryRow(ctx, `
			UPDATE oidc_providers
			SET name = ?, provider_type = ?, issuer_url = ?, auth_url = ?, token_url = ?, userinfo_url = ?,
			    client_id = ?, scopes = ?, enabled = ?, updated_at = ?
			WHERE id = ?
			RETURNING id, slug, name, provider_type, issuer_url, auth_url, token_url, userinfo_url,
			          client_id, client_secret, scopes, enabled, created_at, updated_at
		`, p.Name, p.ProviderType, p.IssuerURL, p.AuthURL, p.TokenURL, p.UserInfoURL,
			p.ClientID, p.Scopes, p.Enabled, r.store.NowArg(), id).Scan(
			&out.ID, &out.Slug, &out.Name, &out.ProviderType, &out.IssuerURL, &out.AuthURL, &out.TokenURL, &out.UserInfoURL,
			&out.ClientID, &storedSecret, &out.Scopes, &out.Enabled, db.ScanTime(&out.CreatedAt), db.ScanTime(&out.UpdatedAt),
		)
	}
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("provider_not_found", fmt.Sprintf("oidc provider %q not found", id))
	}
	if err != nil {
		return nil, errx.Internal("update oidc provider", err)
	}
	out.HasClientSecret = storedSecret != ""
	return &out, nil
}

func (r *Repository) DeleteOIDCProvider(ctx context.Context, id string) error {
	res, err := r.store.Exec(ctx, `DELETE FROM oidc_providers WHERE id = ?`, id)
	if err != nil {
		return errx.Internal("delete oidc provider", err)
	}
	n, _ := res.RowsAffected()
	if n == 0 {
		return errx.NotFound("provider_not_found", fmt.Sprintf("oidc provider %q not found", id))
	}
	return nil
}

func (r *Repository) ListUserIdentities(ctx context.Context, userID string) ([]UserIdentity, error) {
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

	var out []UserIdentity
	for rows.Next() {
		var u UserIdentity
		if err := rows.Scan(
			&u.ID, &u.UserID, &u.ProviderID, &u.ProviderSlug, &u.ProviderName, &u.ProviderType,
			&u.Subject, &u.ExternalEmail, &u.ExternalName, db.ScanTime(&u.LinkedAt), db.ScanNullTime(&u.LastLoginAt),
		); err != nil {
			return nil, errx.Internal("scan user identity", err)
		}
		out = append(out, u)
	}
	if out == nil {
		out = []UserIdentity{}
	}
	return out, nil
}

func (r *Repository) LinkUserIdentity(ctx context.Context, userID, providerID, subject, email, name string) error {
	var existingUserID string
	err := r.store.QueryRow(ctx, `
		SELECT user_id FROM user_identities WHERE provider_id = ? AND subject = ?
	`, providerID, subject).Scan(&existingUserID)
	if err == nil && existingUserID != userID {
		return errx.Conflict("identity_already_linked", "this external account is already linked to another user", nil)
	}
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return errx.Internal("check identity link", err)
	}

	_, err = r.store.Exec(ctx, `
		INSERT INTO user_identities (id, user_id, provider_id, subject, external_email, external_name, linked_at)
		VALUES (?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT (user_id, provider_id) DO UPDATE SET
			subject = EXCLUDED.subject,
			external_email = EXCLUDED.external_email,
			external_name = EXCLUDED.external_name,
			linked_at = EXCLUDED.linked_at
	`, errx.NewID("idn"), userID, providerID, subject, strings.TrimSpace(email), strings.TrimSpace(name), r.store.NowArg())
	if err != nil {
		if db.IsUniqueViolation(err) {
			return errx.Conflict("identity_already_linked", "this external account is already linked to another user", nil)
		}
		return errx.Internal("link user identity", err)
	}
	return nil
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

func (r *Repository) FindUserByIdentity(ctx context.Context, providerID, subject string) (*User, string, error) {
	var userID, identityID string
	err := r.store.QueryRow(ctx, `
		SELECT id, user_id FROM user_identities WHERE provider_id = ? AND subject = ?
	`, providerID, subject).Scan(&identityID, &userID)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, "", nil
	}
	if err != nil {
		return nil, "", errx.Internal("lookup identity", err)
	}
	u, err := r.GetUser(ctx, userID)
	if err != nil {
		return nil, "", err
	}
	return u, identityID, nil
}

func (r *Repository) TouchIdentityLogin(ctx context.Context, identityID string) {
	_, _ = r.store.Exec(ctx, `UPDATE user_identities SET last_login_at = ? WHERE id = ?`, r.store.NowArg(), identityID)
}
