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

func NewRepository(store *db.Store, secrets *secretbox.Box) *Repository {
	return &Repository{store: store, secrets: secrets}
}

func (r *Repository) FindPasswordByUsername(ctx context.Context, username string) (string, string, error) {
	cond, args := user.MatchIndexSQL("username_idx", r.secrets.BlindIndexes(user.IdxDomainUser, username))
	var id string
	var payload []byte
	err := r.store.QueryRow(ctx, `SELECT id, payload FROM iam_users WHERE `+cond, args...).Scan(&id, &payload)
	if errors.Is(err, sql.ErrNoRows) {
		return "", "", nil
	}
	if err != nil {
		return "", "", errx.Internal("query user password", err)
	}
	rec, err := user.OpenRecord[user.UserRecord](r.secrets, user.TableUsers, id, payload)
	if err != nil {
		return "", "", errx.Internal("decrypt user password", err)
	}
	return id, rec.PasswordHash, nil
}

func (r *Repository) UpdatePassword(ctx context.Context, userID, passHash string) error {
	return r.mutateUser(ctx, userID, func(rec *user.UserRecord) {
		rec.PasswordHash = passHash
		rec.MustChangePassword = false
	})
}

func (r *Repository) GetUser(ctx context.Context, id string) (*user.User, error) {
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

func (r *Repository) UpdateProfile(ctx context.Context, userID string, p user.ProfileUpdate) (*user.User, error) {
	if err := r.mutateUser(ctx, userID, func(rec *user.UserRecord) {
		rec.FirstName = p.FirstName
		rec.LastName = p.LastName
		rec.Email = p.Email
		rec.Phone = p.Phone
		rec.Department = p.Department
		rec.Bio = p.Bio
	}); err != nil {
		return nil, err
	}
	return r.GetUser(ctx, userID)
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

func (r *Repository) ListUserSessions(ctx context.Context, userID, currentHash string) ([]user.SessionInfo, error) {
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

	out := []user.SessionInfo{}
	for rows.Next() {
		var s user.SessionInfo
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
	return out, nil
}

func (r *Repository) DeleteUserSessionByID(ctx context.Context, userID, sessionID string) (string, error) {
	var tokHash string
	err := r.store.QueryRow(ctx, `
		SELECT token_hash FROM iam_sessions WHERE id = ? AND user_id = ?
	`, sessionID, userID).Scan(&tokHash)
	if errors.Is(err, sql.ErrNoRows) {
		return "", errx.NotFound("session_not_found", "session not found")
	}
	if err != nil {
		return "", errx.Internal("lookup session", err)
	}
	if _, err := r.store.Exec(ctx, `DELETE FROM iam_sessions WHERE token_hash = ?`, tokHash); err != nil {
		return "", errx.Internal("delete session", err)
	}
	return tokHash, nil
}

func (r *Repository) DeleteOtherSessions(ctx context.Context, userID, keepTokenHash string) ([]string, error) {
	rows, err := r.store.Query(ctx, `
		SELECT token_hash FROM iam_sessions WHERE user_id = ? AND token_hash <> ?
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
		DELETE FROM iam_sessions WHERE user_id = ? AND token_hash <> ?
	`, userID, keepTokenHash); err != nil {
		return nil, errx.Internal("delete other sessions", err)
	}
	return hashes, nil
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

func (r *Repository) SetPendingTOTPSecret(ctx context.Context, userID, secret string) error {
	return r.mutateUser(ctx, userID, func(rec *user.UserRecord) {
		if !rec.TOTPEnabled {
			rec.TOTPSecret = secret
		}
	})
}

func (r *Repository) EnableTOTP(ctx context.Context, userID, secret string, recoveryHashes []string) error {
	return r.mutateUser(ctx, userID, func(rec *user.UserRecord) {
		rec.TOTPSecret = secret
		rec.TOTPEnabled = true
		rec.TOTPRecoveryHashes = recoveryHashes
	})
}

func (r *Repository) UpdateTOTPRecoveryHashes(ctx context.Context, userID string, recoveryHashes []string) error {
	return r.mutateUser(ctx, userID, func(rec *user.UserRecord) {
		rec.TOTPRecoveryHashes = recoveryHashes
	})
}

func (r *Repository) DisableTOTP(ctx context.Context, userID string) error {
	return r.mutateUser(ctx, userID, func(rec *user.UserRecord) {
		rec.TOTPSecret = ""
		rec.TOTPEnabled = false
		rec.TOTPRecoveryHashes = nil
	})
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

func (r *Repository) ListUserIdentities(ctx context.Context, userID string) ([]user.UserIdentity, error) {
	rows, err := r.store.Query(ctx, `
		SELECT ui.id, ui.user_id, ui.provider_id, ui.payload, ui.linked_at, ui.last_login_at, p.payload
		FROM iam_user_identities ui
		JOIN iam_oidc_providers p ON p.id = ui.provider_id
		WHERE ui.user_id = ?
	`, userID)
	if err != nil {
		return nil, errx.Internal("list user identities", err)
	}
	defer func() { _ = rows.Close() }()

	out := []user.UserIdentity{}
	for rows.Next() {
		var id, uid, pid string
		var identBlob, provBlob []byte
		var linkedAt time.Time
		var lastLogin *time.Time
		if err := rows.Scan(&id, &uid, &pid, &identBlob, db.ScanTime(&linkedAt), db.ScanNullTime(&lastLogin), &provBlob); err != nil {
			return nil, errx.Internal("scan user identity", err)
		}
		ident, err := user.OpenRecord[user.UserIdentityRecord](r.secrets, user.TableUserIdentities, id, identBlob)
		if err != nil {
			return nil, errx.Internal("decrypt user identity", err)
		}
		prov, err := user.OpenRecord[user.OIDCProviderRecord](r.secrets, user.TableOIDCProviders, pid, provBlob)
		if err != nil {
			return nil, errx.Internal("decrypt oidc provider", err)
		}
		out = append(out, user.UserIdentity{
			ID:            id,
			UserID:        uid,
			ProviderID:    pid,
			ProviderSlug:  prov.Slug,
			ProviderName:  prov.Name,
			ProviderType:  prov.ProviderType,
			Subject:       ident.Subject,
			ExternalEmail: ident.ExternalEmail,
			ExternalName:  ident.ExternalName,
			LinkedAt:      linkedAt,
			LastLoginAt:   lastLogin,
		})
	}
	sort.Slice(out, func(i, j int) bool { return out[i].ProviderName < out[j].ProviderName })
	return out, nil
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

func (r *Repository) mutateUser(ctx context.Context, userID string, fn func(rec *user.UserRecord)) error {
	tx, err := r.store.Begin(ctx)
	if err != nil {
		return errx.Internal("begin update user", err)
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
	fn(&rec)
	nextBlob, err := user.SealRecord(r.secrets, user.TableUsers, userID, rec)
	if err != nil {
		return errx.Internal("seal user", err)
	}
	if _, err := tx.Exec(ctx, `UPDATE iam_users SET payload = ?, updated_at = ? WHERE id = ?`, nextBlob, r.store.NowArg(), userID); err != nil {
		return errx.Internal("update user", err)
	}
	return tx.Commit()
}
