package auth

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"time"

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

func (r *Repository) EnsureAdminRole(ctx context.Context) error {
	tx, err := r.store.Begin(ctx)
	if err != nil {
		return fmt.Errorf("begin ensure admin role: %w", err)
	}
	defer func() { _ = tx.Rollback() }()

	now := r.store.NowArg()
	if _, err := tx.Exec(ctx, `
		INSERT INTO roles (id, name, description, level, is_system)
		VALUES ('role_admin', 'admin', 'Full administrative access to all control plane resources', 0, TRUE)
		ON CONFLICT (id) DO UPDATE SET
			level = 0,
			is_system = TRUE,
			updated_at = ?
	`, now); err != nil {
		return fmt.Errorf("ensure admin role: %w", err)
	}
	if _, err := tx.Exec(ctx, `DELETE FROM role_permissions WHERE role_id = 'role_admin'`); err != nil {
		return fmt.Errorf("clear admin perms: %w", err)
	}
	for _, perm := range user.AllPermissions {
		if _, err := tx.Exec(ctx, `
			INSERT INTO role_permissions (role_id, permission)
			VALUES ('role_admin', ?)
			ON CONFLICT DO NOTHING
		`, perm); err != nil {
			return fmt.Errorf("ensure admin perm %q: %w", perm, err)
		}
	}
	return tx.Commit()
}

func (r *Repository) CountUsers(ctx context.Context) (int64, error) {
	var n int64
	if err := r.store.QueryRow(ctx, "SELECT COUNT(*) FROM users").Scan(&n); err != nil {
		return 0, err
	}
	return n, nil
}

func (r *Repository) CreateBootstrapUser(ctx context.Context, id, username, passHash, role string, mustChange bool) error {
	tx, err := r.store.Begin(ctx)
	if err != nil {
		return errx.Internal("begin bootstrap user", err)
	}
	defer func() { _ = tx.Rollback() }()

	if _, err := tx.Exec(ctx, `
		INSERT INTO users (id, username, password_hash, role, enabled, must_change_password)
		VALUES (?, ?, ?, ?, TRUE, ?)
	`, id, username, passHash, role, mustChange); err != nil {
		return errx.Internal("insert bootstrap user", err)
	}
	_, _ = tx.Exec(ctx, `
		INSERT INTO user_roles (user_id, role_id)
		SELECT ?, id FROM roles WHERE name = ?
		ON CONFLICT DO NOTHING
	`, id, role)
	return tx.Commit()
}

func (r *Repository) FindUserByUsername(ctx context.Context, username string) (*user.User, string, error) {
	var u user.User
	var passHash string
	var roleLevel sql.NullInt64
	err := r.store.QueryRow(ctx, `
		SELECT u.id, u.username, u.first_name, u.last_name, u.email, u.phone, u.department, u.bio,
		       (u.avatar_etag <> ''), u.avatar_etag, u.totp_enabled,
		       u.password_hash, u.role,
		       (SELECT MIN(ro.level) FROM roles ro
		        LEFT JOIN user_roles ur ON ur.role_id = ro.id AND ur.user_id = u.id
		        WHERE ur.user_id IS NOT NULL OR ro.name = u.role),
		       u.enabled, u.must_change_password, u.created_at, u.updated_at
		FROM users u WHERE u.username = ?
	`, username).Scan(
		&u.ID, &u.Username, &u.FirstName, &u.LastName, &u.Email, &u.Phone, &u.Department, &u.Bio,
		&u.HasAvatar, &u.AvatarETag, &u.TOTPEnabled,
		&passHash, &u.Role, &roleLevel, &u.Enabled, &u.MustChangePassword, db.ScanTime(&u.CreatedAt), db.ScanTime(&u.UpdatedAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, "", nil
	}
	if err != nil {
		return nil, "", errx.Internal("query user", err)
	}
	if roleLevel.Valid {
		v := int(roleLevel.Int64)
		u.RoleLevel = &v
	}
	u.Permissions, _ = r.permissionsForUser(ctx, u.ID, u.Role)
	return &u, passHash, nil
}

func (r *Repository) GetUserByID(ctx context.Context, id string) (*user.User, error) {
	var u user.User
	var roleLevel sql.NullInt64
	err := r.store.QueryRow(ctx, `
		SELECT u.id, u.username, u.first_name, u.last_name, u.email, u.phone, u.department, u.bio,
		       (u.avatar_etag <> ''), u.avatar_etag, u.totp_enabled,
		       u.role,
		       (SELECT MIN(ro.level) FROM roles ro
		        LEFT JOIN user_roles ur ON ur.role_id = ro.id AND ur.user_id = u.id
		        WHERE ur.user_id IS NOT NULL OR ro.name = u.role),
		       u.enabled, u.must_change_password, u.created_at, u.updated_at
		FROM users u WHERE u.id = ?
	`, id).Scan(
		&u.ID, &u.Username, &u.FirstName, &u.LastName, &u.Email, &u.Phone, &u.Department, &u.Bio,
		&u.HasAvatar, &u.AvatarETag, &u.TOTPEnabled,
		&u.Role, &roleLevel, &u.Enabled, &u.MustChangePassword, db.ScanTime(&u.CreatedAt), db.ScanTime(&u.UpdatedAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("user_not_found", fmt.Sprintf("user %q not found", id))
	}
	if err != nil {
		return nil, errx.Internal("query user", err)
	}
	if roleLevel.Valid {
		v := int(roleLevel.Int64)
		u.RoleLevel = &v
	}
	u.Permissions, _ = r.permissionsForUser(ctx, u.ID, u.Role)
	return &u, nil
}

func (r *Repository) permissionsForUser(ctx context.Context, userID, primaryRole string) ([]string, error) {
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

func (r *Repository) CreateSession(ctx context.Context, tokenHash, userID, remoteIP, userAgent string, expiresAt time.Time) error {
	if len(userAgent) > 256 {
		userAgent = userAgent[:256]
	}
	_, err := r.store.Exec(ctx, `
		INSERT INTO sessions (id, token_hash, user_id, remote_ip, user_agent, expires_at)
		VALUES (?, ?, ?, ?, ?, ?)
	`, errx.NewID("ses"), tokenHash, userID, remoteIP, userAgent, r.store.TimeArg(expiresAt))
	if err != nil {
		return errx.Internal("create session", err)
	}
	_, _ = r.store.Exec(ctx, `DELETE FROM sessions WHERE expires_at < ?`, r.store.NowArg())
	return nil
}

func (r *Repository) GetSessionUser(ctx context.Context, tokenHash string) (*user.User, time.Time, error) {
	var u user.User
	var expiresAt time.Time
	var roleLevel sql.NullInt64
	err := r.store.QueryRow(ctx, `
		SELECT u.id, u.username, u.first_name, u.last_name, u.email, u.phone, u.department, u.bio,
		       (u.avatar_etag <> ''), u.avatar_etag, u.totp_enabled,
		       u.role,
		       (SELECT MIN(ro.level) FROM roles ro
		        LEFT JOIN user_roles ur ON ur.role_id = ro.id AND ur.user_id = u.id
		        WHERE ur.user_id IS NOT NULL OR ro.name = u.role),
		       u.enabled, u.must_change_password, u.created_at, u.updated_at, s.expires_at
		FROM sessions s
		JOIN users u ON u.id = s.user_id
		WHERE s.token_hash = ? AND s.expires_at > ? AND u.enabled = TRUE
	`, tokenHash, r.store.NowArg()).Scan(
		&u.ID, &u.Username, &u.FirstName, &u.LastName, &u.Email, &u.Phone, &u.Department, &u.Bio,
		&u.HasAvatar, &u.AvatarETag, &u.TOTPEnabled,
		&u.Role, &roleLevel, &u.Enabled, &u.MustChangePassword,
		db.ScanTime(&u.CreatedAt), db.ScanTime(&u.UpdatedAt), db.ScanTime(&expiresAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, time.Time{}, nil
	}
	if err != nil {
		return nil, time.Time{}, errx.Internal("lookup session", err)
	}
	if roleLevel.Valid {
		v := int(roleLevel.Int64)
		u.RoleLevel = &v
	}
	u.Permissions, _ = r.permissionsForUser(ctx, u.ID, u.Role)
	return &u, expiresAt, nil
}

func (r *Repository) ExtendSession(ctx context.Context, tokenHash string, newExpiresAt time.Time) (bool, error) {
	res, err := r.store.Exec(ctx, `
		UPDATE sessions SET expires_at = ?
		WHERE token_hash = ? AND expires_at > ?
	`, r.store.TimeArg(newExpiresAt), tokenHash, r.store.NowArg())
	if err != nil {
		return false, errx.Internal("extend session", err)
	}
	n, _ := res.RowsAffected()
	return n > 0, nil
}

func (r *Repository) DeleteSession(ctx context.Context, tokenHash string) error {
	_, err := r.store.Exec(ctx, `DELETE FROM sessions WHERE token_hash = ?`, tokenHash)
	return err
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

func (r *Repository) CreateAuthFlow(ctx context.Context, f user.AuthFlow) error {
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

func (r *Repository) ConsumeAuthFlow(ctx context.Context, tokenHash, kind string) (*user.AuthFlow, error) {
	var f user.AuthFlow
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

func (r *Repository) GetOIDCProviderBySlug(ctx context.Context, slug string) (*user.OIDCProvider, string, error) {
	var p user.OIDCProvider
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

func (r *Repository) FindUserByIdentity(ctx context.Context, providerID, subject string) (*user.User, string, error) {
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
	u, err := r.GetUserByID(ctx, userID)
	if err != nil {
		return nil, "", err
	}
	return u, identityID, nil
}

func (r *Repository) TouchIdentityLogin(ctx context.Context, identityID string) {
	_, _ = r.store.Exec(ctx, `UPDATE user_identities SET last_login_at = ? WHERE id = ?`, r.store.NowArg(), identityID)
}

func (r *Repository) CreateAPIToken(ctx context.Context, id, name, apiKey, secretHash string, level int, permissions []string, createdBy string, expiresAt *time.Time) (*user.APIToken, error) {
	var expArg any
	if expiresAt != nil {
		expArg = r.store.TimeArg(*expiresAt)
	}
	permsJSON, err := json.Marshal(permissions)
	if err != nil {
		return nil, errx.Internal("marshal api token permissions", err)
	}
	var tok user.APIToken
	var rawPerms string
	err = r.store.QueryRow(ctx, `
		INSERT INTO api_tokens (id, name, api_key, secret_hash, level, permissions_json, created_by, expires_at)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?)
		RETURNING id, name, api_key, level, permissions_json, created_by, expires_at, last_used_at, created_at
	`, id, name, apiKey, secretHash, level, string(permsJSON), createdBy, expArg).Scan(
		&tok.ID, &tok.Name, &tok.APIKey, &tok.Level, &rawPerms, &tok.CreatedBy,
		db.ScanNullTime(&tok.ExpiresAt), db.ScanNullTime(&tok.LastUsedAt), db.ScanTime(&tok.CreatedAt),
	)
	if err != nil {
		return nil, errx.Internal("create api token", err)
	}
	_ = json.Unmarshal([]byte(rawPerms), &tok.Permissions)
	if tok.Permissions == nil {
		tok.Permissions = []string{}
	}
	return &tok, nil
}

func (r *Repository) ListAPITokens(ctx context.Context) ([]user.APIToken, error) {
	rows, err := r.store.Query(ctx, `
		SELECT id, name, api_key, level, created_by, expires_at, last_used_at, created_at
		FROM api_tokens ORDER BY level ASC, created_at DESC
	`)
	if err != nil {
		return nil, errx.Internal("list api tokens", err)
	}
	defer rows.Close()
	out := []user.APIToken{}
	for rows.Next() {
		var tok user.APIToken
		if err := rows.Scan(
			&tok.ID, &tok.Name, &tok.APIKey, &tok.Level, &tok.CreatedBy,
			db.ScanNullTime(&tok.ExpiresAt), db.ScanNullTime(&tok.LastUsedAt), db.ScanTime(&tok.CreatedAt),
		); err != nil {
			return nil, errx.Internal("scan api token", err)
		}
		out = append(out, tok)
	}
	return out, nil
}

func (r *Repository) GetAPITokenByID(ctx context.Context, id string) (*user.APIToken, error) {
	var tok user.APIToken
	err := r.store.QueryRow(ctx, `
		SELECT id, name, api_key, level, created_by, expires_at, last_used_at, created_at
		FROM api_tokens WHERE id = ?
	`, id).Scan(
		&tok.ID, &tok.Name, &tok.APIKey, &tok.Level, &tok.CreatedBy,
		db.ScanNullTime(&tok.ExpiresAt), db.ScanNullTime(&tok.LastUsedAt), db.ScanTime(&tok.CreatedAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("token_not_found", fmt.Sprintf("api token %q not found", id))
	}
	if err != nil {
		return nil, errx.Internal("get api token", err)
	}
	return &tok, nil
}

func (r *Repository) FindValidAPITokenByKey(ctx context.Context, apiKey string) (*user.APIToken, string, error) {
	var tok user.APIToken
	var secretHash, rawPerms string
	err := r.store.QueryRow(ctx, `
		SELECT id, name, api_key, secret_hash, level, permissions_json, created_by, expires_at, last_used_at, created_at
		FROM api_tokens
		WHERE api_key = ? AND (expires_at IS NULL OR expires_at > ?)
	`, apiKey, r.store.NowArg()).Scan(
		&tok.ID, &tok.Name, &tok.APIKey, &secretHash, &tok.Level, &rawPerms, &tok.CreatedBy,
		db.ScanNullTime(&tok.ExpiresAt), db.ScanNullTime(&tok.LastUsedAt), db.ScanTime(&tok.CreatedAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, "", nil
	}
	if err != nil {
		return nil, "", err
	}
	_ = json.Unmarshal([]byte(rawPerms), &tok.Permissions)
	if tok.Permissions == nil {
		tok.Permissions = []string{}
	}
	return &tok, secretHash, nil
}

func (r *Repository) TouchAPITokenUsage(ctx context.Context, id string) {
	_, _ = r.store.Exec(ctx, `UPDATE api_tokens SET last_used_at = ? WHERE id = ?`, r.store.NowArg(), id)
}

func (r *Repository) DeleteAPIToken(ctx context.Context, id string) (string, error) {
	var apiKey string
	err := r.store.QueryRow(ctx, `DELETE FROM api_tokens WHERE id = ? RETURNING api_key`, id).Scan(&apiKey)
	if errors.Is(err, sql.ErrNoRows) {
		return "", errx.NotFound("token_not_found", fmt.Sprintf("api token %q not found", id))
	}
	if err != nil {
		return "", errx.Internal("delete api token", err)
	}
	return apiKey, nil
}
