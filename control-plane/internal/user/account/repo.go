package account

import (
	"context"
	"crypto/sha256"
	"database/sql"
	"encoding/hex"
	"errors"
	"fmt"
	"sort"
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

type UserAuthState struct {
	PasswordHash   string
	TOTPSecret     string
	TOTPEnabled    bool
	RecoveryHashes []string
}

type SessionInfo struct {
	ID        string    `json:"id"`
	RemoteIP  string    `json:"remote_ip"`
	UserAgent string    `json:"user_agent"`
	Current   bool      `json:"current"`
	CreatedAt time.Time `json:"created_at"`
	ExpiresAt time.Time `json:"expires_at"`
}

type UserIdentity struct {
	ID            string     `json:"id"`
	UserID        string     `json:"user_id"`
	ProviderID    string     `json:"provider_id"`
	ProviderSlug  string     `json:"provider_slug"`
	ProviderName  string     `json:"provider_name"`
	ProviderType  string     `json:"provider_type"`
	Subject       string     `json:"subject"`
	ExternalEmail string     `json:"external_email"`
	ExternalName  string     `json:"external_name"`
	LinkedAt      time.Time  `json:"linked_at"`
	LastLoginAt   *time.Time `json:"last_login_at,omitempty"`
}

func NewRepository(store *db.Store, secrets *secretbox.Box) *Repository {
	return &Repository{store: store, secrets: secrets}
}

func (r *Repository) GetUserAuthState(ctx context.Context, userID string) (*UserAuthState, error) {
	var payload []byte
	err := r.store.QueryRow(ctx, `SELECT payload FROM iam_users WHERE id = ?`, userID).Scan(&payload)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("user_not_found", "user not found")
	}
	if err != nil {
		return nil, errx.Internal("load user auth state", err)
	}
	rec, err := user.OpenRecord[user.UserRecord](r.secrets, user.TableUsers, userID, payload)
	if err != nil {
		return nil, errx.Internal("decrypt user auth state", err)
	}
	var secret string
	if rec.TOTPSecret != "" {
		secret, err = r.secrets.Open(rec.TOTPSecret)
		if err != nil {
			return nil, errx.Internal("decrypt totp secret", err)
		}
	}
	hashes := rec.TOTPRecoveryHashes
	if hashes == nil {
		hashes = []string{}
	}
	return &UserAuthState{
		PasswordHash:   rec.PasswordHash,
		TOTPSecret:     secret,
		TOTPEnabled:    rec.TOTPEnabled,
		RecoveryHashes: hashes,
	}, nil
}

func (r *Repository) UpdatePassword(ctx context.Context, userID, passHash string) error {
	tx, err := r.store.Begin(ctx)
	if err != nil {
		return errx.Internal("begin update password", err)
	}
	defer func() { _ = tx.Rollback() }()

	var payload []byte
	if err := tx.QueryRow(ctx, `SELECT payload FROM iam_users WHERE id = ?`, userID).Scan(&payload); err != nil {
		if errors.Is(err, sql.ErrNoRows) {
			return errx.NotFound("user_not_found", "user not found")
		}
		return errx.Internal("load user", err)
	}
	rec, err := user.OpenRecord[user.UserRecord](r.secrets, user.TableUsers, userID, payload)
	if err != nil {
		return errx.Internal("decrypt user", err)
	}
	rec.PasswordHash = passHash
	rec.MustChangePassword = false
	nextBlob, err := user.SealRecord(r.secrets, user.TableUsers, userID, rec)
	if err != nil {
		return errx.Internal("seal user", err)
	}
	if _, err := tx.Exec(ctx, `UPDATE iam_users SET payload = ?, updated_at = ? WHERE id = ?`, nextBlob, r.store.NowArg(), userID); err != nil {
		return errx.Internal("update password", err)
	}
	return tx.Commit()
}

func (r *Repository) GetUser(ctx context.Context, id string) (*user.User, error) {
	rows, err := r.store.Query(ctx, `
		WITH target AS (
			SELECT id, payload, created_at, updated_at
			FROM iam_users WHERE id = ?
		)
		SELECT 'u' AS kind, id, payload, created_at, updated_at FROM target
		UNION ALL
		SELECT 'r' AS kind, id, payload, created_at, updated_at FROM iam_roles
		WHERE EXISTS (SELECT 1 FROM target)
	`, id)
	if err != nil {
		return nil, errx.Internal("query user", err)
	}
	defer func() { _ = rows.Close() }()

	var foundUser bool
	var uID string
	var uRec user.UserRecord
	var uCreated, uUpdated time.Time
	roles := make(map[string]*user.Role)
	for rows.Next() {
		var kind, rowID string
		var payload []byte
		var cAt, uAt time.Time
		if err := rows.Scan(&kind, &rowID, &payload, db.ScanTime(&cAt), db.ScanTime(&uAt)); err != nil {
			return nil, errx.Internal("scan user", err)
		}
		if kind == "u" {
			rec, err := user.OpenRecord[user.UserRecord](r.secrets, user.TableUsers, rowID, payload)
			if err != nil {
				return nil, errx.Internal("decrypt user", err)
			}
			foundUser, uID, uRec, uCreated, uUpdated = true, rowID, rec, cAt, uAt
		} else {
			rec, err := user.OpenRecord[user.RoleRecord](r.secrets, user.TableRoles, rowID, payload)
			if err != nil {
				return nil, errx.Internal("decrypt role", err)
			}
			perms := rec.Permissions
			if perms == nil {
				perms = []string{}
			}
			roles[rowID] = &user.Role{
				ID: rowID, Name: rec.Name, Description: rec.Description, Level: rec.Level,
				IsSystem: rec.IsSystem, Permissions: perms, CreatedAt: cAt, UpdatedAt: uAt,
			}
		}
	}
	if err := rows.Err(); err != nil {
		return nil, errx.Internal("iterate user", err)
	}
	if !foundUser {
		return nil, errx.NotFound("user_not_found", fmt.Sprintf("user %q not found", id))
	}
	u := user.User{
		ID: uID, Username: uRec.Username, FirstName: uRec.FirstName, LastName: uRec.LastName,
		Email: uRec.Email, Phone: uRec.Phone, Department: uRec.Department, Bio: uRec.Bio,
		HasAvatar: uRec.AvatarETag != "", AvatarETag: uRec.AvatarETag, TOTPEnabled: uRec.TOTPEnabled,
		Roles: []string{}, Permissions: []string{}, Enabled: uRec.Enabled,
		MustChangePassword: uRec.MustChangePassword, CreatedAt: uCreated, UpdatedAt: uUpdated,
	}
	if ro := roles[uRec.RoleID]; ro != nil {
		lvl := ro.Level
		u.Role = ro.Name
		u.RoleLevel = &lvl
		u.Roles = []string{ro.Name}
		if len(ro.Permissions) > 0 {
			u.Permissions = append([]string(nil), ro.Permissions...)
		}
	}
	return &u, nil
}

func (r *Repository) UpdateProfile(ctx context.Context, userID, firstName, lastName, email, phone, department, bio string) (*user.User, error) {
	tx, err := r.store.Begin(ctx)
	if err != nil {
		return nil, errx.Internal("begin update profile", err)
	}
	defer func() { _ = tx.Rollback() }()

	rows, err := tx.Query(ctx, `
		WITH target AS (
			SELECT id, payload, created_at, updated_at
			FROM iam_users WHERE id = ?
		)
		SELECT 'u' AS kind, id, payload, created_at, updated_at FROM target
		UNION ALL
		SELECT 'r' AS kind, id, payload, created_at, updated_at FROM iam_roles
		WHERE EXISTS (SELECT 1 FROM target)
	`, userID)
	if err != nil {
		return nil, errx.Internal("load user for profile", err)
	}
	var foundUser bool
	var rec user.UserRecord
	var createdAt time.Time
	roles := make(map[string]*user.Role)
	for rows.Next() {
		var kind, rowID string
		var payload []byte
		var cAt, uAt time.Time
		if err := rows.Scan(&kind, &rowID, &payload, db.ScanTime(&cAt), db.ScanTime(&uAt)); err != nil {
			_ = rows.Close()
			return nil, errx.Internal("scan user for profile", err)
		}
		if kind == "u" {
			uRec, err := user.OpenRecord[user.UserRecord](r.secrets, user.TableUsers, rowID, payload)
			if err != nil {
				_ = rows.Close()
				return nil, errx.Internal("decrypt user for profile", err)
			}
			foundUser, rec, createdAt = true, uRec, cAt
		} else {
			rRec, err := user.OpenRecord[user.RoleRecord](r.secrets, user.TableRoles, rowID, payload)
			if err != nil {
				_ = rows.Close()
				return nil, errx.Internal("decrypt role for profile", err)
			}
			perms := rRec.Permissions
			if perms == nil {
				perms = []string{}
			}
			roles[rowID] = &user.Role{
				ID: rowID, Name: rRec.Name, Description: rRec.Description, Level: rRec.Level,
				IsSystem: rRec.IsSystem, Permissions: perms, CreatedAt: cAt, UpdatedAt: uAt,
			}
		}
	}
	if err := rows.Err(); err != nil {
		_ = rows.Close()
		return nil, errx.Internal("iterate user for profile", err)
	}
	_ = rows.Close()
	if !foundUser {
		return nil, errx.NotFound("user_not_found", "user not found")
	}

	rec.FirstName = firstName
	rec.LastName = lastName
	rec.Email = email
	rec.Phone = phone
	rec.Department = department
	rec.Bio = bio

	nextBlob, err := user.SealRecord(r.secrets, user.TableUsers, userID, rec)
	if err != nil {
		return nil, errx.Internal("seal profile", err)
	}
	var updatedAt time.Time
	err = tx.QueryRow(ctx, `
		UPDATE iam_users SET payload = ?, updated_at = ? WHERE id = ? RETURNING updated_at
	`, nextBlob, r.store.NowArg(), userID).Scan(db.ScanTime(&updatedAt))
	if err != nil {
		return nil, errx.Internal("update profile", err)
	}
	if err := tx.Commit(); err != nil {
		return nil, errx.Internal("commit profile", err)
	}
	u := user.User{
		ID: userID, Username: rec.Username, FirstName: rec.FirstName, LastName: rec.LastName,
		Email: rec.Email, Phone: rec.Phone, Department: rec.Department, Bio: rec.Bio,
		HasAvatar: rec.AvatarETag != "", AvatarETag: rec.AvatarETag, TOTPEnabled: rec.TOTPEnabled,
		Roles: []string{}, Permissions: []string{}, Enabled: rec.Enabled,
		MustChangePassword: rec.MustChangePassword, CreatedAt: createdAt, UpdatedAt: updatedAt,
	}
	if ro := roles[rec.RoleID]; ro != nil {
		lvl := ro.Level
		u.Role = ro.Name
		u.RoleLevel = &lvl
		u.Roles = []string{ro.Name}
		if len(ro.Permissions) > 0 {
			u.Permissions = append([]string(nil), ro.Permissions...)
		}
	}
	return &u, nil
}

func (r *Repository) SetAvatar(ctx context.Context, userID string, data []byte, mime string) (string, error) {
	sum := sha256.Sum256(data)
	etag := hex.EncodeToString(sum[:8])
	avatarBlob, err := r.secrets.SealBlob(data, user.AAD(user.TableUsersAvatar, userID))
	if err != nil {
		return "", errx.Internal("seal avatar", err)
	}

	tx, err := r.store.Begin(ctx)
	if err != nil {
		return "", errx.Internal("begin set avatar", err)
	}
	defer func() { _ = tx.Rollback() }()

	var payload []byte
	if err := tx.QueryRow(ctx, `SELECT payload FROM iam_users WHERE id = ?`, userID).Scan(&payload); err != nil {
		if errors.Is(err, sql.ErrNoRows) {
			return "", errx.NotFound("user_not_found", "user not found")
		}
		return "", errx.Internal("load user for avatar", err)
	}
	rec, err := user.OpenRecord[user.UserRecord](r.secrets, user.TableUsers, userID, payload)
	if err != nil {
		return "", errx.Internal("decrypt user for avatar", err)
	}
	rec.AvatarMime = mime
	rec.AvatarETag = etag
	nextBlob, err := user.SealRecord(r.secrets, user.TableUsers, userID, rec)
	if err != nil {
		return "", errx.Internal("seal user avatar metadata", err)
	}
	if _, err := tx.Exec(ctx, `
		UPDATE iam_users SET payload = ?, avatar_payload = ?, updated_at = ? WHERE id = ?
	`, nextBlob, avatarBlob, r.store.NowArg(), userID); err != nil {
		return "", errx.Internal("save avatar", err)
	}
	if err := tx.Commit(); err != nil {
		return "", errx.Internal("commit avatar", err)
	}
	return etag, nil
}

func (r *Repository) ClearAvatar(ctx context.Context, userID string) error {
	tx, err := r.store.Begin(ctx)
	if err != nil {
		return errx.Internal("begin clear avatar", err)
	}
	defer func() { _ = tx.Rollback() }()

	var payload []byte
	if err := tx.QueryRow(ctx, `SELECT payload FROM iam_users WHERE id = ?`, userID).Scan(&payload); err != nil {
		if errors.Is(err, sql.ErrNoRows) {
			return errx.NotFound("user_not_found", "user not found")
		}
		return errx.Internal("load user for clear avatar", err)
	}
	rec, err := user.OpenRecord[user.UserRecord](r.secrets, user.TableUsers, userID, payload)
	if err != nil {
		return errx.Internal("decrypt user for clear avatar", err)
	}
	rec.AvatarMime = ""
	rec.AvatarETag = ""
	nextBlob, err := user.SealRecord(r.secrets, user.TableUsers, userID, rec)
	if err != nil {
		return errx.Internal("seal cleared avatar", err)
	}
	if _, err := tx.Exec(ctx, `
		UPDATE iam_users SET payload = ?, avatar_payload = NULL, updated_at = ? WHERE id = ?
	`, nextBlob, r.store.NowArg(), userID); err != nil {
		return errx.Internal("clear avatar", err)
	}
	return tx.Commit()
}

func (r *Repository) GetAvatar(ctx context.Context, userID string) ([]byte, string, string, error) {
	var payload, avatarBlob []byte
	err := r.store.QueryRow(ctx, `
		SELECT payload, avatar_payload FROM iam_users WHERE id = ?
	`, userID).Scan(&payload, &avatarBlob)
	if errors.Is(err, sql.ErrNoRows) || len(avatarBlob) == 0 {
		return nil, "", "", errx.NotFound("avatar_not_found", "no avatar set")
	}
	if err != nil {
		return nil, "", "", errx.Internal("load avatar", err)
	}
	rec, err := user.OpenRecord[user.UserRecord](r.secrets, user.TableUsers, userID, payload)
	if err != nil {
		return nil, "", "", errx.Internal("decrypt user avatar meta", err)
	}
	data, err := r.secrets.OpenBlob(avatarBlob, user.AAD(user.TableUsersAvatar, userID))
	if err != nil {
		return nil, "", "", errx.Internal("decrypt avatar", err)
	}
	return data, rec.AvatarMime, rec.AvatarETag, nil
}

func (r *Repository) ListUserSessions(ctx context.Context, userID, currentHash string) ([]SessionInfo, error) {
	rows, err := r.store.Query(ctx, `
		SELECT id, token_hash, payload, created_at, expires_at
		FROM iam_sessions
		WHERE user_id = ? AND expires_at > ?
		ORDER BY created_at DESC
	`, userID, r.store.NowArg())
	if err != nil {
		return nil, errx.Internal("list user sessions", err)
	}
	defer func() { _ = rows.Close() }()

	out := []SessionInfo{}
	for rows.Next() {
		var s SessionInfo
		var tokHash string
		var payload []byte
		if err := rows.Scan(&s.ID, &tokHash, &payload, db.ScanTime(&s.CreatedAt), db.ScanTime(&s.ExpiresAt)); err != nil {
			return nil, errx.Internal("scan session", err)
		}
		if rec, err := user.OpenRecord[user.SessionRecord](r.secrets, user.TableSessions, s.ID, payload); err == nil {
			s.RemoteIP = rec.RemoteIP
			s.UserAgent = rec.UserAgent
		}
		s.Current = tokHash == currentHash
		out = append(out, s)
	}
	if err := rows.Err(); err != nil {
		return nil, errx.Internal("iterate user sessions", err)
	}
	return out, nil
}

func (r *Repository) DeleteUserSessionByID(ctx context.Context, userID, sessionID string) (string, error) {
	var tokHash string
	err := r.store.QueryRow(ctx, `
		DELETE FROM iam_sessions WHERE id = ? AND user_id = ? RETURNING token_hash
	`, sessionID, userID).Scan(&tokHash)
	if errors.Is(err, sql.ErrNoRows) {
		return "", errx.NotFound("session_not_found", "session not found")
	}
	if err != nil {
		return "", errx.Internal("delete session", err)
	}
	return tokHash, nil
}

func (r *Repository) DeleteOtherSessions(ctx context.Context, userID, keepTokenHash string) ([]string, error) {
	rows, err := r.store.Query(ctx, `
		DELETE FROM iam_sessions WHERE user_id = ? AND token_hash <> ? RETURNING token_hash
	`, userID, keepTokenHash)
	if err != nil {
		return nil, errx.Internal("delete other sessions", err)
	}
	defer func() { _ = rows.Close() }()

	var hashes []string
	for rows.Next() {
		var h string
		if err := rows.Scan(&h); err == nil {
			hashes = append(hashes, h)
		}
	}
	if err := rows.Err(); err != nil {
		return nil, errx.Internal("iterate deleted sessions", err)
	}
	return hashes, nil
}

func (r *Repository) SetPendingTOTPSecret(ctx context.Context, userID, secret string) error {
	tx, err := r.store.Begin(ctx)
	if err != nil {
		return errx.Internal("begin set totp secret", err)
	}
	defer func() { _ = tx.Rollback() }()

	var payload []byte
	if err := tx.QueryRow(ctx, `SELECT payload FROM iam_users WHERE id = ?`, userID).Scan(&payload); err != nil {
		if errors.Is(err, sql.ErrNoRows) {
			return errx.NotFound("user_not_found", "user not found")
		}
		return errx.Internal("load user", err)
	}
	rec, err := user.OpenRecord[user.UserRecord](r.secrets, user.TableUsers, userID, payload)
	if err != nil {
		return errx.Internal("decrypt user", err)
	}
	if !rec.TOTPEnabled {
		rec.TOTPSecret = secret
	}
	nextBlob, err := user.SealRecord(r.secrets, user.TableUsers, userID, rec)
	if err != nil {
		return errx.Internal("seal user", err)
	}
	if _, err := tx.Exec(ctx, `UPDATE iam_users SET payload = ?, updated_at = ? WHERE id = ?`, nextBlob, r.store.NowArg(), userID); err != nil {
		return errx.Internal("save pending totp secret", err)
	}
	return tx.Commit()
}

func (r *Repository) EnableTOTP(ctx context.Context, userID, secret string, recoveryHashes []string) error {
	tx, err := r.store.Begin(ctx)
	if err != nil {
		return errx.Internal("begin enable totp", err)
	}
	defer func() { _ = tx.Rollback() }()

	var payload []byte
	if err := tx.QueryRow(ctx, `SELECT payload FROM iam_users WHERE id = ?`, userID).Scan(&payload); err != nil {
		if errors.Is(err, sql.ErrNoRows) {
			return errx.NotFound("user_not_found", "user not found")
		}
		return errx.Internal("load user", err)
	}
	rec, err := user.OpenRecord[user.UserRecord](r.secrets, user.TableUsers, userID, payload)
	if err != nil {
		return errx.Internal("decrypt user", err)
	}
	rec.TOTPSecret = secret
	rec.TOTPEnabled = true
	rec.TOTPRecoveryHashes = recoveryHashes
	nextBlob, err := user.SealRecord(r.secrets, user.TableUsers, userID, rec)
	if err != nil {
		return errx.Internal("seal user", err)
	}
	if _, err := tx.Exec(ctx, `UPDATE iam_users SET payload = ?, updated_at = ? WHERE id = ?`, nextBlob, r.store.NowArg(), userID); err != nil {
		return errx.Internal("enable totp", err)
	}
	return tx.Commit()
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
		return errx.Internal("load user", err)
	}
	rec, err := user.OpenRecord[user.UserRecord](r.secrets, user.TableUsers, userID, payload)
	if err != nil {
		return errx.Internal("decrypt user", err)
	}
	rec.TOTPRecoveryHashes = recoveryHashes
	nextBlob, err := user.SealRecord(r.secrets, user.TableUsers, userID, rec)
	if err != nil {
		return errx.Internal("seal user", err)
	}
	if _, err := tx.Exec(ctx, `UPDATE iam_users SET payload = ?, updated_at = ? WHERE id = ?`, nextBlob, r.store.NowArg(), userID); err != nil {
		return errx.Internal("update recovery hashes", err)
	}
	return tx.Commit()
}

func (r *Repository) DisableTOTP(ctx context.Context, userID string) error {
	tx, err := r.store.Begin(ctx)
	if err != nil {
		return errx.Internal("begin disable totp", err)
	}
	defer func() { _ = tx.Rollback() }()

	var payload []byte
	if err := tx.QueryRow(ctx, `SELECT payload FROM iam_users WHERE id = ?`, userID).Scan(&payload); err != nil {
		if errors.Is(err, sql.ErrNoRows) {
			return errx.NotFound("user_not_found", "user not found")
		}
		return errx.Internal("load user", err)
	}
	rec, err := user.OpenRecord[user.UserRecord](r.secrets, user.TableUsers, userID, payload)
	if err != nil {
		return errx.Internal("decrypt user", err)
	}
	rec.TOTPSecret = ""
	rec.TOTPEnabled = false
	rec.TOTPRecoveryHashes = nil
	nextBlob, err := user.SealRecord(r.secrets, user.TableUsers, userID, rec)
	if err != nil {
		return errx.Internal("seal user", err)
	}
	if _, err := tx.Exec(ctx, `UPDATE iam_users SET payload = ?, updated_at = ? WHERE id = ?`, nextBlob, r.store.NowArg(), userID); err != nil {
		return errx.Internal("disable totp", err)
	}
	return tx.Commit()
}

func (r *Repository) ListProvidersAndIdentities(ctx context.Context, userID string) ([]user.PublicOIDCProvider, []UserIdentity, error) {
	rows, err := r.store.Query(ctx, `
		SELECT 'i' AS kind, id, user_id, provider_id, payload, linked_at AS ts, last_login_at
		FROM iam_user_identities WHERE user_id = ?
		UNION ALL
		SELECT 'p' AS kind, id, '' AS user_id, '' AS provider_id, payload, created_at AS ts, NULL AS last_login_at
		FROM iam_oidc_providers
	`, userID)
	if err != nil {
		return nil, nil, errx.Internal("list identities", err)
	}
	defer func() { _ = rows.Close() }()

	type rawIdent struct {
		id          string
		userID      string
		providerID  string
		rec         user.UserIdentityRecord
		linkedAt    time.Time
		lastLoginAt *time.Time
	}
	var rawIdents []rawIdent
	providersByID := make(map[string]user.OIDCProviderRecord)
	publicProviders := []user.PublicOIDCProvider{}

	for rows.Next() {
		var kind, id, uid, pid string
		var payload []byte
		var ts time.Time
		var lastLogin *time.Time
		if err := rows.Scan(&kind, &id, &uid, &pid, &payload, db.ScanTime(&ts), db.ScanNullTime(&lastLogin)); err != nil {
			return nil, nil, errx.Internal("scan identity row", err)
		}
		if kind == "p" {
			rec, err := user.OpenRecord[user.OIDCProviderRecord](r.secrets, user.TableOIDCProviders, id, payload)
			if err != nil {
				return nil, nil, errx.Internal("decrypt oidc provider", err)
			}
			providersByID[id] = rec
			if rec.Enabled {
				publicProviders = append(publicProviders, user.PublicOIDCProvider{
					ID:           id,
					Slug:         rec.Slug,
					Name:         rec.Name,
					ProviderType: rec.ProviderType,
				})
			}
		} else {
			rec, err := user.OpenRecord[user.UserIdentityRecord](r.secrets, user.TableUserIdentities, id, payload)
			if err != nil {
				return nil, nil, errx.Internal("decrypt user identity", err)
			}
			rawIdents = append(rawIdents, rawIdent{
				id:          id,
				userID:      uid,
				providerID:  pid,
				rec:         rec,
				linkedAt:    ts,
				lastLoginAt: lastLogin,
			})
		}
	}
	if err := rows.Err(); err != nil {
		return nil, nil, errx.Internal("iterate identities", err)
	}

	identities := make([]UserIdentity, 0, len(rawIdents))
	for _, ri := range rawIdents {
		prov, ok := providersByID[ri.providerID]
		if !ok {
			continue
		}
		identities = append(identities, UserIdentity{
			ID:            ri.id,
			UserID:        ri.userID,
			ProviderID:    ri.providerID,
			ProviderSlug:  prov.Slug,
			ProviderName:  prov.Name,
			ProviderType:  prov.ProviderType,
			Subject:       ri.rec.Subject,
			ExternalEmail: ri.rec.ExternalEmail,
			ExternalName:  ri.rec.ExternalName,
			LinkedAt:      ri.linkedAt,
			LastLoginAt:   ri.lastLoginAt,
		})
	}
	sort.Slice(publicProviders, func(i, j int) bool { return publicProviders[i].Name < publicProviders[j].Name })
	sort.Slice(identities, func(i, j int) bool { return identities[i].ProviderName < identities[j].ProviderName })
	return publicProviders, identities, nil
}

func (r *Repository) UnlinkUserIdentity(ctx context.Context, userID, identityID string) error {
	res, err := r.store.Exec(ctx, `DELETE FROM iam_user_identities WHERE id = ? AND user_id = ?`, identityID, userID)
	if err != nil {
		return errx.Internal("unlink identity", err)
	}
	n, _ := res.RowsAffected()
	if n == 0 {
		return errx.NotFound("identity_not_found", "linked account not found")
	}
	return nil
}
