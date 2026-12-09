package auth

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"sort"
	"strings"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

type Repository struct {
	store   *db.Store
	secrets *secretbox.Box
}

func NewRepository(store *db.Store, secrets *secretbox.Box) *Repository {
	return &Repository{store: store, secrets: secrets}
}

func (r *Repository) EnsureAdminRole(ctx context.Context) error {
	if r.secrets == nil || !r.secrets.Enabled() {
		return errors.New("VELDA_CP_SECRET_KEY is required")
	}
	if err := user.SeedDefaultRoles(ctx, r.store, r.secrets); err != nil {
		return err
	}

	cond, args := user.MatchIndexSQL("name_idx", r.secrets.BlindIndexes(user.IdxDomainRole, "admin"))
	var existingID string
	var existingPayload []byte
	err := r.store.QueryRow(ctx, `SELECT id, payload FROM iam_roles WHERE `+cond, args...).Scan(&existingID, &existingPayload)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return fmt.Errorf("lookup admin role: %w", err)
	}

	rec := user.RoleRecord{
		Name:        "admin",
		Description: "Full administrative access to all control plane resources",
		Level:       user.RootLevel,
		IsSystem:    true,
		Permissions: append([]string(nil), user.AllPermissions...),
	}
	nameIdx := r.secrets.BlindIndex(user.IdxDomainRole, "admin")
	if existingID != "" {
		blob, err := user.SealRecord(r.secrets, user.TableRoles, existingID, rec)
		if err != nil {
			return fmt.Errorf("seal admin role: %w", err)
		}
		if _, err := r.store.Exec(ctx, `
			UPDATE iam_roles SET name_idx = ?, payload = ?, updated_at = ? WHERE id = ?
		`, nameIdx, blob, r.store.NowArg(), existingID); err != nil {
			return fmt.Errorf("update admin role: %w", err)
		}
		return nil
	}

	newID := errx.NewUUIDv7()
	blob, err := user.SealRecord(r.secrets, user.TableRoles, newID, rec)
	if err != nil {
		return fmt.Errorf("seal new admin role: %w", err)
	}
	if _, err := r.store.Exec(ctx, `
		INSERT INTO iam_roles (id, name_idx, payload) VALUES (?, ?, ?)
	`, newID, nameIdx, blob); err != nil {
		return fmt.Errorf("insert admin role: %w", err)
	}
	return nil
}

func (r *Repository) CountUsers(ctx context.Context) (int64, error) {
	var n int64
	if err := r.store.QueryRow(ctx, "SELECT COUNT(*) FROM iam_users").Scan(&n); err != nil {
		return 0, err
	}
	return n, nil
}

func (r *Repository) CreateBootstrapUser(ctx context.Context, id, username, passHash, roleName string, mustChange bool) error {
	var roleID string
	if roleName != "" {
		cond, args := user.MatchIndexSQL("name_idx", r.secrets.BlindIndexes(user.IdxDomainRole, roleName))
		_ = r.store.QueryRow(ctx, `SELECT id FROM iam_roles WHERE `+cond, args...).Scan(&roleID)
	}
	rec := user.UserRecord{
		Username:           username,
		PasswordHash:       passHash,
		RoleID:             roleID,
		Enabled:            true,
		MustChangePassword: mustChange,
	}
	blob, err := user.SealRecord(r.secrets, user.TableUsers, id, rec)
	if err != nil {
		return errx.Internal("seal bootstrap user", err)
	}
	userIdx := r.secrets.BlindIndex(user.IdxDomainUser, username)
	if _, err := r.store.Exec(ctx, `
		INSERT INTO iam_users (id, username_idx, payload) VALUES (?, ?, ?)
	`, id, userIdx, blob); err != nil {
		return errx.Internal("insert bootstrap user", err)
	}
	return nil
}

func (r *Repository) FindUserByUsername(ctx context.Context, username string) (*user.User, string, error) {
	cond, args := user.MatchIndexSQL("username_idx", r.secrets.BlindIndexes(user.IdxDomainUser, username))
	var id string
	var payload []byte
	var createdAt, updatedAt time.Time
	err := r.store.QueryRow(ctx, `
		SELECT id, payload, created_at, updated_at FROM iam_users WHERE `+cond, args...,
	).Scan(&id, &payload, db.ScanTime(&createdAt), db.ScanTime(&updatedAt))
	if errors.Is(err, sql.ErrNoRows) {
		return nil, "", nil
	}
	if err != nil {
		return nil, "", errx.Internal("query user", err)
	}
	rec, err := user.OpenRecord[user.UserRecord](r.secrets, user.TableUsers, id, payload)
	if err != nil {
		return nil, "", errx.Internal("decrypt user", err)
	}
	ro, err := user.LoadRoleByID(ctx, r.store, r.secrets, rec.RoleID)
	if err != nil {
		return nil, "", err
	}
	u := user.BuildUserFromRecord(id, rec, createdAt, updatedAt, ro)
	return &u, rec.PasswordHash, nil
}

func (r *Repository) GetUserByID(ctx context.Context, id string) (*user.User, error) {
	var payload []byte
	var createdAt, updatedAt time.Time
	err := r.store.QueryRow(ctx, `
		SELECT payload, created_at, updated_at FROM iam_users WHERE id = ?
	`, id).Scan(&payload, db.ScanTime(&createdAt), db.ScanTime(&updatedAt))
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("user_not_found", fmt.Sprintf("user %q not found", id))
	}
	if err != nil {
		return nil, errx.Internal("query user", err)
	}
	rec, err := user.OpenRecord[user.UserRecord](r.secrets, user.TableUsers, id, payload)
	if err != nil {
		return nil, errx.Internal("decrypt user", err)
	}
	ro, err := user.LoadRoleByID(ctx, r.store, r.secrets, rec.RoleID)
	if err != nil {
		return nil, err
	}
	u := user.BuildUserFromRecord(id, rec, createdAt, updatedAt, ro)
	return &u, nil
}

func (r *Repository) CreateSession(ctx context.Context, tokenHash, userID, remoteIP, userAgent string, expiresAt time.Time) error {
	if len(userAgent) > 256 {
		userAgent = userAgent[:256]
	}
	sid := errx.NewUUIDv7()
	blob, err := user.SealRecord(r.secrets, user.TableSessions, sid, user.SessionRecord{
		RemoteIP:  remoteIP,
		UserAgent: userAgent,
	})
	if err != nil {
		return errx.Internal("seal session", err)
	}
	_, err = r.store.Exec(ctx, `
		INSERT INTO iam_sessions (token_hash, id, user_id, payload, expires_at)
		VALUES (?, ?, ?, ?, ?)
	`, tokenHash, sid, userID, blob, r.store.TimeArg(expiresAt))
	if err != nil {
		return errx.Internal("create session", err)
	}
	_, _ = r.store.Exec(ctx, `DELETE FROM iam_sessions WHERE expires_at < ?`, r.store.NowArg())
	return nil
}

func (r *Repository) GetSessionUser(ctx context.Context, tokenHash string) (*user.User, time.Time, error) {
	var userID string
	var payload []byte
	var createdAt, updatedAt, expiresAt time.Time
	err := r.store.QueryRow(ctx, `
		SELECT u.id, u.payload, u.created_at, u.updated_at, s.expires_at
		FROM iam_sessions s
		JOIN iam_users u ON u.id = s.user_id
		WHERE s.token_hash = ? AND s.expires_at > ?
	`, tokenHash, r.store.NowArg()).Scan(
		&userID, &payload, db.ScanTime(&createdAt), db.ScanTime(&updatedAt), db.ScanTime(&expiresAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, time.Time{}, nil
	}
	if err != nil {
		return nil, time.Time{}, errx.Internal("lookup session", err)
	}
	rec, err := user.OpenRecord[user.UserRecord](r.secrets, user.TableUsers, userID, payload)
	if err != nil {
		return nil, time.Time{}, errx.Internal("decrypt session user", err)
	}
	if !rec.Enabled {
		return nil, time.Time{}, nil
	}
	ro, err := user.LoadRoleByID(ctx, r.store, r.secrets, rec.RoleID)
	if err != nil {
		return nil, time.Time{}, err
	}
	u := user.BuildUserFromRecord(userID, rec, createdAt, updatedAt, ro)
	return &u, expiresAt, nil
}

func (r *Repository) ExtendSession(ctx context.Context, tokenHash string, newExpiresAt time.Time) (bool, error) {
	res, err := r.store.Exec(ctx, `
		UPDATE iam_sessions SET expires_at = ?
		WHERE token_hash = ? AND expires_at > ?
	`, r.store.TimeArg(newExpiresAt), tokenHash, r.store.NowArg())
	if err != nil {
		return false, errx.Internal("extend session", err)
	}
	n, _ := res.RowsAffected()
	return n > 0, nil
}

func (r *Repository) DeleteSession(ctx context.Context, tokenHash string) error {
	_, err := r.store.Exec(ctx, `DELETE FROM iam_sessions WHERE token_hash = ?`, tokenHash)
	return err
}

func (r *Repository) GetTOTPState(ctx context.Context, userID string) (secret string, enabled bool, recoveryHashes []string, err error) {
	var payload []byte
	err = r.store.QueryRow(ctx, `SELECT payload FROM iam_users WHERE id = ?`, userID).Scan(&payload)
	if errors.Is(err, sql.ErrNoRows) {
		return "", false, nil, errx.NotFound("user_not_found", "user not found")
	}
	if err != nil {
		return "", false, nil, errx.Internal("load totp state", err)
	}
	rec, err := user.OpenRecord[user.UserRecord](r.secrets, user.TableUsers, userID, payload)
	if err != nil {
		return "", false, nil, errx.Internal("decrypt totp state", err)
	}
	hashes := rec.TOTPRecoveryHashes
	if hashes == nil {
		hashes = []string{}
	}
	return rec.TOTPSecret, rec.TOTPEnabled, hashes, nil
}

func (r *Repository) UpdateTOTPRecoveryHashes(ctx context.Context, userID string, recoveryHashes []string) error {
	tx, err := r.store.Begin(ctx)
	if err != nil {
		return errx.Internal("begin update recovery hashes", err)
	}
	defer func() { _ = tx.Rollback() }()

	var payload []byte
	if err := tx.QueryRow(ctx, `SELECT payload FROM iam_users WHERE id = ?`, userID).Scan(&payload); err != nil {
		if errors.Is(err, sql.ErrNoRows) {
			return errx.NotFound("user_not_found", "user not found")
		}
		return errx.Internal("load user for recovery hashes", err)
	}
	rec, err := user.OpenRecord[user.UserRecord](r.secrets, user.TableUsers, userID, payload)
	if err != nil {
		return errx.Internal("decrypt user for recovery hashes", err)
	}
	rec.TOTPRecoveryHashes = recoveryHashes
	nextBlob, err := user.SealRecord(r.secrets, user.TableUsers, userID, rec)
	if err != nil {
		return errx.Internal("seal recovery hashes", err)
	}
	if _, err := tx.Exec(ctx, `UPDATE iam_users SET payload = ?, updated_at = ? WHERE id = ?`, nextBlob, r.store.NowArg(), userID); err != nil {
		return errx.Internal("update recovery hashes", err)
	}
	return tx.Commit()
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
	rows, err := r.store.Query(ctx, `SELECT id, payload FROM iam_oidc_providers`)
	if err != nil {
		return nil, errx.Internal("list public oidc providers", err)
	}
	defer func() { _ = rows.Close() }()

	out := []user.PublicOIDCProvider{}
	for rows.Next() {
		var id string
		var payload []byte
		if err := rows.Scan(&id, &payload); err != nil {
			return nil, errx.Internal("scan public oidc provider", err)
		}
		rec, err := user.OpenRecord[user.OIDCProviderRecord](r.secrets, user.TableOIDCProviders, id, payload)
		if err != nil {
			return nil, errx.Internal("decrypt oidc provider", err)
		}
		if !rec.Enabled {
			continue
		}
		out = append(out, user.PublicOIDCProvider{
			ID:           id,
			Slug:         rec.Slug,
			Name:         rec.Name,
			ProviderType: rec.ProviderType,
		})
	}
	sort.Slice(out, func(i, j int) bool { return out[i].Name < out[j].Name })
	return out, nil
}

func (r *Repository) GetOIDCProviderBySlug(ctx context.Context, slug string) (*user.OIDCProvider, string, error) {
	cond, args := user.MatchIndexSQL("slug_idx", r.secrets.BlindIndexes(user.IdxDomainOIDCSlug, slug))
	var id string
	var payload []byte
	var createdAt, updatedAt time.Time
	err := r.store.QueryRow(ctx, `
		SELECT id, payload, created_at, updated_at FROM iam_oidc_providers WHERE `+cond, args...,
	).Scan(&id, &payload, db.ScanTime(&createdAt), db.ScanTime(&updatedAt))
	if errors.Is(err, sql.ErrNoRows) {
		return nil, "", errx.NotFound("provider_not_found", fmt.Sprintf("oidc provider %q not found", slug))
	}
	if err != nil {
		return nil, "", errx.Internal("get oidc provider", err)
	}
	rec, err := user.OpenRecord[user.OIDCProviderRecord](r.secrets, user.TableOIDCProviders, id, payload)
	if err != nil {
		return nil, "", errx.Internal("decrypt oidc provider", err)
	}
	p := &user.OIDCProvider{
		ID:              id,
		Slug:            rec.Slug,
		Name:            rec.Name,
		ProviderType:    rec.ProviderType,
		IssuerURL:       rec.IssuerURL,
		AuthURL:         rec.AuthURL,
		TokenURL:        rec.TokenURL,
		UserInfoURL:     rec.UserInfoURL,
		ClientID:        rec.ClientID,
		HasClientSecret: rec.ClientSecret != "",
		Scopes:          rec.Scopes,
		Enabled:         rec.Enabled,
		CreatedAt:       createdAt,
		UpdatedAt:       updatedAt,
	}
	return p, rec.ClientSecret, nil
}

func (r *Repository) LinkUserIdentity(ctx context.Context, userID, providerID, subject, email, name string) error {
	subIndexes := r.secrets.BlindIndexes(user.IdxDomainOIDCSub, providerID+":"+subject)
	cond, args := user.MatchIndexSQL("subject_idx", subIndexes)
	qArgs := append([]any{providerID}, args...)
	var existingUserID string
	err := r.store.QueryRow(ctx, `
		SELECT user_id FROM iam_user_identities WHERE provider_id = ? AND `+cond, qArgs...,
	).Scan(&existingUserID)
	if err == nil && existingUserID != userID {
		return errx.Conflict("identity_already_linked", "this external account is already linked to another user", nil)
	}
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return errx.Internal("check identity link", err)
	}

	var id string
	err = r.store.QueryRow(ctx, `
		SELECT id FROM iam_user_identities WHERE user_id = ? AND provider_id = ?
	`, userID, providerID).Scan(&id)
	if errors.Is(err, sql.ErrNoRows) {
		id = errx.NewUUIDv7()
	} else if err != nil {
		return errx.Internal("lookup existing identity", err)
	}

	rec := user.UserIdentityRecord{
		Subject:       subject,
		ExternalEmail: strings.TrimSpace(email),
		ExternalName:  strings.TrimSpace(name),
	}
	blob, err := user.SealRecord(r.secrets, user.TableUserIdentities, id, rec)
	if err != nil {
		return errx.Internal("seal identity", err)
	}
	subIdx := r.secrets.BlindIndex(user.IdxDomainOIDCSub, providerID+":"+subject)

	_, err = r.store.Exec(ctx, `
		INSERT INTO iam_user_identities (id, user_id, provider_id, subject_idx, payload, linked_at)
		VALUES (?, ?, ?, ?, ?, ?)
		ON CONFLICT (user_id, provider_id) DO UPDATE SET
			subject_idx = EXCLUDED.subject_idx,
			payload = EXCLUDED.payload,
			linked_at = EXCLUDED.linked_at
	`, id, userID, providerID, subIdx, blob, r.store.NowArg())
	if err != nil {
		if db.IsUniqueViolation(err) {
			return errx.Conflict("identity_already_linked", "this external account is already linked to another user", nil)
		}
		return errx.Internal("link user identity", err)
	}
	return nil
}

func (r *Repository) FindUserByIdentity(ctx context.Context, providerID, subject string) (*user.User, string, error) {
	subIndexes := r.secrets.BlindIndexes(user.IdxDomainOIDCSub, providerID+":"+subject)
	cond, args := user.MatchIndexSQL("subject_idx", subIndexes)
	qArgs := append([]any{providerID}, args...)
	var identityID, userID string
	err := r.store.QueryRow(ctx, `
		SELECT id, user_id FROM iam_user_identities WHERE provider_id = ? AND `+cond, qArgs...,
	).Scan(&identityID, &userID)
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
	_, _ = r.store.Exec(ctx, `UPDATE iam_user_identities SET last_login_at = ? WHERE id = ?`, r.store.NowArg(), identityID)
}

func (r *Repository) CreateAPIToken(ctx context.Context, id, name, apiKey, secretHash string, level int, permissions []string, createdBy string, expiresAt *time.Time) (*user.APIToken, error) {
	if permissions == nil {
		permissions = []string{}
	}
	rec := user.APITokenRecord{
		Name:        name,
		APIKey:      apiKey,
		SecretHash:  secretHash,
		Level:       level,
		Permissions: permissions,
		CreatedBy:   createdBy,
		ExpiresAt:   expiresAt,
	}
	blob, err := user.SealRecord(r.secrets, user.TableAPITokens, id, rec)
	if err != nil {
		return nil, errx.Internal("seal api token", err)
	}
	keyIdx := r.secrets.BlindIndex(user.IdxDomainAPIKey, apiKey)
	var createdAt time.Time
	err = r.store.QueryRow(ctx, `
		INSERT INTO iam_api_tokens (id, key_idx, payload)
		VALUES (?, ?, ?)
		RETURNING created_at
	`, id, keyIdx, blob).Scan(db.ScanTime(&createdAt))
	if err != nil {
		return nil, errx.Internal("create api token", err)
	}
	return &user.APIToken{
		ID:          id,
		Name:        name,
		APIKey:      apiKey,
		Level:       level,
		Permissions: permissions,
		CreatedBy:   createdBy,
		ExpiresAt:   expiresAt,
		CreatedAt:   createdAt,
	}, nil
}

func (r *Repository) ListAPITokens(ctx context.Context) ([]user.APIToken, error) {
	rows, err := r.store.Query(ctx, `
		SELECT id, payload, last_used_at, created_at FROM iam_api_tokens
	`)
	if err != nil {
		return nil, errx.Internal("list api tokens", err)
	}
	defer func() { _ = rows.Close() }()

	out := []user.APIToken{}
	for rows.Next() {
		var id string
		var payload []byte
		var lastUsed *time.Time
		var createdAt time.Time
		if err := rows.Scan(&id, &payload, db.ScanNullTime(&lastUsed), db.ScanTime(&createdAt)); err != nil {
			return nil, errx.Internal("scan api token", err)
		}
		rec, err := user.OpenRecord[user.APITokenRecord](r.secrets, user.TableAPITokens, id, payload)
		if err != nil {
			return nil, errx.Internal("decrypt api token", err)
		}
		out = append(out, user.APIToken{
			ID:         id,
			Name:       rec.Name,
			APIKey:     rec.APIKey,
			Level:      rec.Level,
			CreatedBy:  rec.CreatedBy,
			ExpiresAt:  rec.ExpiresAt,
			LastUsedAt: lastUsed,
			CreatedAt:  createdAt,
		})
	}
	sort.Slice(out, func(i, j int) bool {
		if out[i].Level != out[j].Level {
			return out[i].Level < out[j].Level
		}
		return out[i].CreatedAt.After(out[j].CreatedAt)
	})
	return out, nil
}

func (r *Repository) GetAPITokenByID(ctx context.Context, id string) (*user.APIToken, error) {
	var payload []byte
	var lastUsed *time.Time
	var createdAt time.Time
	err := r.store.QueryRow(ctx, `
		SELECT payload, last_used_at, created_at FROM iam_api_tokens WHERE id = ?
	`, id).Scan(&payload, db.ScanNullTime(&lastUsed), db.ScanTime(&createdAt))
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("token_not_found", fmt.Sprintf("api token %q not found", id))
	}
	if err != nil {
		return nil, errx.Internal("get api token", err)
	}
	rec, err := user.OpenRecord[user.APITokenRecord](r.secrets, user.TableAPITokens, id, payload)
	if err != nil {
		return nil, errx.Internal("decrypt api token", err)
	}
	return &user.APIToken{
		ID:         id,
		Name:       rec.Name,
		APIKey:     rec.APIKey,
		Level:      rec.Level,
		CreatedBy:  rec.CreatedBy,
		ExpiresAt:  rec.ExpiresAt,
		LastUsedAt: lastUsed,
		CreatedAt:  createdAt,
	}, nil
}

func (r *Repository) FindValidAPITokenByKey(ctx context.Context, apiKey string) (*user.APIToken, string, error) {
	cond, args := user.MatchIndexSQL("key_idx", r.secrets.BlindIndexes(user.IdxDomainAPIKey, apiKey))
	var id string
	var payload []byte
	var lastUsed *time.Time
	var createdAt time.Time
	err := r.store.QueryRow(ctx, `
		SELECT id, payload, last_used_at, created_at FROM iam_api_tokens WHERE `+cond, args...,
	).Scan(&id, &payload, db.ScanNullTime(&lastUsed), db.ScanTime(&createdAt))
	if errors.Is(err, sql.ErrNoRows) {
		return nil, "", nil
	}
	if err != nil {
		return nil, "", err
	}
	rec, err := user.OpenRecord[user.APITokenRecord](r.secrets, user.TableAPITokens, id, payload)
	if err != nil {
		return nil, "", err
	}
	if rec.APIKey != apiKey {
		return nil, "", nil
	}
	if rec.ExpiresAt != nil && !time.Now().UTC().Before(*rec.ExpiresAt) {
		return nil, "", nil
	}
	perms := rec.Permissions
	if perms == nil {
		perms = []string{}
	}
	return &user.APIToken{
		ID:          id,
		Name:        rec.Name,
		APIKey:      rec.APIKey,
		Level:       rec.Level,
		Permissions: perms,
		CreatedBy:   rec.CreatedBy,
		ExpiresAt:   rec.ExpiresAt,
		LastUsedAt:  lastUsed,
		CreatedAt:   createdAt,
	}, rec.SecretHash, nil
}

func (r *Repository) TouchAPITokenUsage(ctx context.Context, id string) {
	_, _ = r.store.Exec(ctx, `UPDATE iam_api_tokens SET last_used_at = ? WHERE id = ?`, r.store.NowArg(), id)
}

func (r *Repository) DeleteAPIToken(ctx context.Context, id string) (string, error) {
	var payload []byte
	err := r.store.QueryRow(ctx, `DELETE FROM iam_api_tokens WHERE id = ? RETURNING payload`, id).Scan(&payload)
	if errors.Is(err, sql.ErrNoRows) {
		return "", errx.NotFound("token_not_found", fmt.Sprintf("api token %q not found", id))
	}
	if err != nil {
		return "", errx.Internal("delete api token", err)
	}
	rec, err := user.OpenRecord[user.APITokenRecord](r.secrets, user.TableAPITokens, id, payload)
	if err != nil {
		return "", nil
	}
	return rec.APIKey, nil
}
