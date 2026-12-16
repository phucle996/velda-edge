package rbac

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

func (r *Repository) CreateUser(ctx context.Context, id, username, passHash string, ro *user.Role, mustChange bool) (*user.User, error) {
	rec := user.UserRecord{
		Username:           username,
		PasswordHash:       passHash,
		Enabled:            true,
		MustChangePassword: mustChange,
	}
	if ro != nil {
		rec.RoleID = ro.ID
	}
	blob, err := user.SealRecord(r.secrets, user.TableUsers, id, rec)
	if err != nil {
		return nil, errx.Internal("seal user", err)
	}
	userIdx := r.secrets.BlindIndex(user.IdxDomainUser, username)
	var createdAt, updatedAt time.Time
	err = r.store.QueryRow(ctx, `
		INSERT INTO iam_users (id, username_idx, payload)
		VALUES (?, ?, ?)
		RETURNING created_at, updated_at
	`, id, userIdx, blob).Scan(db.ScanTime(&createdAt), db.ScanTime(&updatedAt))
	if err != nil {
		if db.IsUniqueViolation(err) {
			return nil, errx.Conflict("duplicate_username", fmt.Sprintf("username %q already exists", username), nil)
		}
		return nil, errx.Internal("insert user", err)
	}
	u := user.User{
		ID: id, Username: rec.Username,
		Enabled: rec.Enabled, MustChangePassword: rec.MustChangePassword,
		CreatedAt: createdAt, UpdatedAt: updatedAt,
	}
	if ro != nil {
		lvl := ro.Level
		u.Role = ro.Name
		u.RoleLevel = &lvl
	}
	return &u, nil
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
		Enabled: uRec.Enabled, MustChangePassword: uRec.MustChangePassword,
		CreatedAt: uCreated, UpdatedAt: uUpdated,
	}
	if ro := roles[uRec.RoleID]; ro != nil {
		lvl := ro.Level
		u.Role = ro.Name
		u.RoleLevel = &lvl
		u.Permissions = ro.Permissions
	}
	return &u, nil
}

func (r *Repository) ListUsers(ctx context.Context) ([]user.User, error) {
	rows, err := r.store.Query(ctx, `
		SELECT 'u' AS kind, id, payload, created_at, updated_at FROM iam_users
		UNION ALL
		SELECT 'r' AS kind, id, payload, created_at, updated_at FROM iam_roles
	`)
	if err != nil {
		return nil, errx.Internal("list users", err)
	}
	defer func() { _ = rows.Close() }()

	type rawUser struct {
		id        string
		rec       user.UserRecord
		createdAt time.Time
		updatedAt time.Time
	}
	var rawUsers []rawUser
	roles := make(map[string]*user.Role)
	for rows.Next() {
		var kind, id string
		var payload []byte
		var cAt, uAt time.Time
		if err := rows.Scan(&kind, &id, &payload, db.ScanTime(&cAt), db.ScanTime(&uAt)); err != nil {
			return nil, errx.Internal("scan user", err)
		}
		if kind == "u" {
			rec, err := user.OpenRecord[user.UserRecord](r.secrets, user.TableUsers, id, payload)
			if err != nil {
				return nil, errx.Internal("decrypt user", err)
			}
			rawUsers = append(rawUsers, rawUser{id: id, rec: rec, createdAt: cAt, updatedAt: uAt})
		} else {
			rec, err := user.OpenRecord[user.RoleRecord](r.secrets, user.TableRoles, id, payload)
			if err != nil {
				return nil, errx.Internal("decrypt role", err)
			}
			perms := rec.Permissions
			if perms == nil {
				perms = []string{}
			}
			roles[id] = &user.Role{
				ID: id, Name: rec.Name, Description: rec.Description, Level: rec.Level,
				IsSystem: rec.IsSystem, Permissions: perms, CreatedAt: cAt, UpdatedAt: uAt,
			}
		}
	}

	if err := rows.Err(); err != nil {
		return nil, errx.Internal("iterate users", err)
	}

	out := make([]user.User, 0, len(rawUsers))
	for _, ru := range rawUsers {
		u := user.User{
			ID: ru.id, Username: ru.rec.Username, FirstName: ru.rec.FirstName, LastName: ru.rec.LastName,
			Email: ru.rec.Email, Phone: ru.rec.Phone, Department: ru.rec.Department, Bio: ru.rec.Bio,
			HasAvatar: ru.rec.AvatarETag != "", AvatarETag: ru.rec.AvatarETag, TOTPEnabled: ru.rec.TOTPEnabled,
			Enabled: ru.rec.Enabled, MustChangePassword: ru.rec.MustChangePassword,
			CreatedAt: ru.createdAt, UpdatedAt: ru.updatedAt,
		}
		if ro := roles[ru.rec.RoleID]; ro != nil {
			lvl := ro.Level
			u.Role = ro.Name
			u.RoleLevel = &lvl
			u.Permissions = ro.Permissions
		}
		out = append(out, u)
	}
	sort.Slice(out, func(i, j int) bool {
		li, lj := out[i].EffectiveLevel(), out[j].EffectiveLevel()
		if li != lj {
			return li < lj
		}
		return out[i].Username < out[j].Username
	})
	return out, nil
}

func (r *Repository) UpdateUser(ctx context.Context, id string, roleSet bool, newRole *user.Role, enabled *bool, passHash *string, mustChange *bool, revokeSessions bool) (*user.User, error) {
	tx, err := r.store.Begin(ctx)
	if err != nil {
		return nil, errx.Internal("begin update user", err)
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
	`, id)
	if err != nil {
		return nil, errx.Internal("load user for update", err)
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
			return nil, errx.Internal("scan user for update", err)
		}
		if kind == "u" {
			uRec, err := user.OpenRecord[user.UserRecord](r.secrets, user.TableUsers, rowID, payload)
			if err != nil {
				_ = rows.Close()
				return nil, errx.Internal("decrypt user for update", err)
			}
			foundUser, rec, createdAt = true, uRec, cAt
		} else {
			rRec, err := user.OpenRecord[user.RoleRecord](r.secrets, user.TableRoles, rowID, payload)
			if err != nil {
				_ = rows.Close()
				return nil, errx.Internal("decrypt role for update", err)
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
		return nil, errx.Internal("iterate user update", err)
	}
	_ = rows.Close()
	if !foundUser {
		return nil, errx.NotFound("user_not_found", fmt.Sprintf("user %q not found", id))
	}

	if roleSet {
		if newRole == nil {
			rec.RoleID = ""
		} else {
			rec.RoleID = newRole.ID
			roles[newRole.ID] = newRole
		}
	}
	if enabled != nil {
		rec.Enabled = *enabled
	}
	if passHash != nil {
		rec.PasswordHash = *passHash
	}
	if mustChange != nil {
		rec.MustChangePassword = *mustChange
	}

	nextBlob, err := user.SealRecord(r.secrets, user.TableUsers, id, rec)
	if err != nil {
		return nil, errx.Internal("seal updated user", err)
	}
	var updatedAt time.Time
	err = tx.QueryRow(ctx, `
		UPDATE iam_users SET payload = ?, updated_at = ? WHERE id = ? RETURNING updated_at
	`, nextBlob, r.store.NowArg(), id).Scan(db.ScanTime(&updatedAt))
	if err != nil {
		return nil, errx.Internal("update user", err)
	}
	if revokeSessions {
		_, _ = tx.Exec(ctx, `DELETE FROM iam_sessions WHERE user_id = ?`, id)
	}
	if err := tx.Commit(); err != nil {
		return nil, errx.Internal("commit update user", err)
	}
	u := user.User{
		ID: id, Username: rec.Username, FirstName: rec.FirstName, LastName: rec.LastName,
		Email: rec.Email, Phone: rec.Phone, Department: rec.Department, Bio: rec.Bio,
		HasAvatar: rec.AvatarETag != "", AvatarETag: rec.AvatarETag, TOTPEnabled: rec.TOTPEnabled,
		Enabled: rec.Enabled, MustChangePassword: rec.MustChangePassword,
		CreatedAt: createdAt, UpdatedAt: updatedAt,
	}
	if ro := roles[rec.RoleID]; ro != nil {
		lvl := ro.Level
		u.Role = ro.Name
		u.RoleLevel = &lvl
		u.Permissions = ro.Permissions
	}
	return &u, nil
}

func (r *Repository) DeleteUser(ctx context.Context, id string) error {
	res, err := r.store.Exec(ctx, `
		WITH owned AS (
			SELECT 1 FROM etps WHERE owner_id = ?
			UNION ALL
			SELECT 1 FROM ai_models WHERE owner_id = ?
			UNION ALL
			SELECT 1 FROM llm_upstreams WHERE owner_id = ?
			UNION ALL
			SELECT 1 FROM ai_keys WHERE owner_id = ?
			LIMIT 1
		)
		DELETE FROM iam_users
		WHERE id = ? AND NOT EXISTS (SELECT 1 FROM owned)
	`, id, id, id, id, id)
	if err != nil {
		return errx.Internal("delete user", err)
	}
	if affected, _ := res.RowsAffected(); affected > 0 {
		return nil
	}

	rows, err := r.store.Query(ctx, `
		WITH target AS (
			SELECT id FROM iam_users WHERE id = ?
		), owned_resources AS (
			SELECT 'etp:' || e.id AS rid FROM etps e JOIN target t ON e.owner_id = t.id
			UNION ALL
			SELECT 'ai_model:' || m.id AS rid FROM ai_models m JOIN target t ON m.owner_id = t.id
			UNION ALL
			SELECT 'llm_upstream:' || u.id AS rid FROM llm_upstreams u JOIN target t ON u.owner_id = t.id
			UNION ALL
			SELECT 'ai_key:' || k.key_prefix AS rid FROM ai_keys k JOIN target t ON k.owner_id = t.id
		)
		SELECT rid FROM owned_resources
		ORDER BY rid ASC
		LIMIT 5
	`, id)
	if err != nil {
		return errx.Internal("check user owned etps", err)
	}
	defer func() { _ = rows.Close() }()

	var ownedETPs []string
	for rows.Next() {
		var etpID string
		if scanErr := rows.Scan(&etpID); scanErr != nil {
			return errx.Internal("scan owned etp", scanErr)
		}
		ownedETPs = append(ownedETPs, etpID)
	}
	if err := rows.Err(); err != nil {
		return errx.Internal("iterate owned etps", err)
	}
	if len(ownedETPs) > 0 {
		return errx.Conflict(
			"user_owns_resources",
			fmt.Sprintf("cannot delete user while they still own ETP resource(s): %s — transfer ownership or delete them first", strings.Join(ownedETPs, ", ")),
			map[string]any{"etp_ids": ownedETPs},
		)
	}
	return errx.NotFound("user_not_found", fmt.Sprintf("user %q not found", id))
}

func (r *Repository) DisableUserTOTP(ctx context.Context, userID string) error {
	tx, err := r.store.Begin(ctx)
	if err != nil {
		return errx.Internal("begin disable totp", err)
	}
	defer func() { _ = tx.Rollback() }()

	var payload []byte
	if err := tx.QueryRow(ctx, `SELECT payload FROM iam_users WHERE id = ?`, userID).Scan(&payload); err != nil {
		if errors.Is(err, sql.ErrNoRows) {
			return errx.NotFound("user_not_found", fmt.Sprintf("user %q not found", userID))
		}
		return errx.Internal("load user for totp reset", err)
	}
	rec, err := user.OpenRecord[user.UserRecord](r.secrets, user.TableUsers, userID, payload)
	if err != nil {
		return errx.Internal("decrypt user for totp reset", err)
	}
	rec.TOTPSecret = ""
	rec.TOTPEnabled = false
	rec.TOTPRecoveryHashes = nil
	nextBlob, err := user.SealRecord(r.secrets, user.TableUsers, userID, rec)
	if err != nil {
		return errx.Internal("seal totp reset", err)
	}
	if _, err := tx.Exec(ctx, `UPDATE iam_users SET payload = ?, updated_at = ? WHERE id = ?`, nextBlob, r.store.NowArg(), userID); err != nil {
		return errx.Internal("disable totp", err)
	}
	return tx.Commit()
}

func (r *Repository) GetRole(ctx context.Context, id string) (*user.Role, error) {
	var payload []byte
	var createdAt, updatedAt time.Time
	err := r.store.QueryRow(ctx, `
		SELECT payload, created_at, updated_at FROM iam_roles WHERE id = ?
	`, id).Scan(&payload, db.ScanTime(&createdAt), db.ScanTime(&updatedAt))
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("role_not_found", fmt.Sprintf("role %q not found", id))
	}
	if err != nil {
		return nil, errx.Internal("query role", err)
	}
	rec, err := user.OpenRecord[user.RoleRecord](r.secrets, user.TableRoles, id, payload)
	if err != nil {
		return nil, errx.Internal("decrypt role", err)
	}
	perms := rec.Permissions
	if perms == nil {
		perms = []string{}
	}
	return &user.Role{
		ID: id, Name: rec.Name, Description: rec.Description, Level: rec.Level,
		IsSystem: rec.IsSystem, Permissions: perms, CreatedAt: createdAt, UpdatedAt: updatedAt,
	}, nil
}

func (r *Repository) ListRoles(ctx context.Context) ([]user.Role, error) {
	rows, err := r.store.Query(ctx, `SELECT id, payload, created_at, updated_at FROM iam_roles`)
	if err != nil {
		return nil, errx.Internal("list roles", err)
	}
	defer func() { _ = rows.Close() }()

	out := []user.Role{}
	for rows.Next() {
		var id string
		var payload []byte
		var createdAt, updatedAt time.Time
		if err := rows.Scan(&id, &payload, db.ScanTime(&createdAt), db.ScanTime(&updatedAt)); err != nil {
			return nil, errx.Internal("scan role", err)
		}
		rec, err := user.OpenRecord[user.RoleRecord](r.secrets, user.TableRoles, id, payload)
		if err != nil {
			return nil, errx.Internal("decrypt role", err)
		}
		perms := rec.Permissions
		if perms == nil {
			perms = []string{}
		}
		out = append(out, user.Role{
			ID: id, Name: rec.Name, Description: rec.Description, Level: rec.Level,
			IsSystem: rec.IsSystem, Permissions: perms, CreatedAt: createdAt, UpdatedAt: updatedAt,
		})
	}
	if err := rows.Err(); err != nil {
		return nil, errx.Internal("iterate roles", err)
	}
	sort.Slice(out, func(i, j int) bool {
		if out[i].Level != out[j].Level {
			return out[i].Level < out[j].Level
		}
		return out[i].Name < out[j].Name
	})
	return out, nil
}

func (r *Repository) GetRoleByName(ctx context.Context, roleName string) (*user.Role, error) {
	cond, args := db.MatchIn("name_idx", r.secrets.BlindIndexes(user.IdxDomainRole, roleName))
	var id string
	var payload []byte
	var createdAt, updatedAt time.Time
	err := r.store.QueryRow(ctx, `
		SELECT id, payload, created_at, updated_at FROM iam_roles WHERE `+cond, args...,
	).Scan(&id, &payload, db.ScanTime(&createdAt), db.ScanTime(&updatedAt))
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.Validation("unknown_role", fmt.Sprintf("role %q does not exist", roleName))
	}
	if err != nil {
		return nil, errx.Internal("lookup role", err)
	}
	rec, err := user.OpenRecord[user.RoleRecord](r.secrets, user.TableRoles, id, payload)
	if err != nil {
		return nil, errx.Internal("decrypt role", err)
	}
	perms := rec.Permissions
	if perms == nil {
		perms = []string{}
	}
	return &user.Role{
		ID: id, Name: rec.Name, Description: rec.Description, Level: rec.Level,
		IsSystem: rec.IsSystem, Permissions: perms, CreatedAt: createdAt, UpdatedAt: updatedAt,
	}, nil
}

func (r *Repository) CreateRole(ctx context.Context, id, name, desc string, level int, perms []string) (*user.Role, error) {
	rec := user.RoleRecord{
		Name:        name,
		Description: desc,
		Level:       level,
		IsSystem:    false,
		Permissions: perms,
	}
	blob, err := user.SealRecord(r.secrets, user.TableRoles, id, rec)
	if err != nil {
		return nil, errx.Internal("seal role", err)
	}
	nameIdx := r.secrets.BlindIndex(user.IdxDomainRole, name)
	var createdAt, updatedAt time.Time
	err = r.store.QueryRow(ctx, `
		INSERT INTO iam_roles (id, name_idx, payload)
		VALUES (?, ?, ?)
		RETURNING created_at, updated_at
	`, id, nameIdx, blob).Scan(db.ScanTime(&createdAt), db.ScanTime(&updatedAt))
	if err != nil {
		if db.IsUniqueViolation(err) {
			return nil, errx.Conflict("duplicate_role", fmt.Sprintf("role %q already exists", name), nil)
		}
		return nil, errx.Internal("create role", err)
	}
	return &user.Role{
		ID: id, Name: name, Description: desc, Level: level,
		IsSystem: false, Permissions: perms, CreatedAt: createdAt, UpdatedAt: updatedAt,
	}, nil
}

func (r *Repository) UpdateRole(ctx context.Context, id, name, desc string, level int, perms []string) (*user.Role, error) {
	tx, err := r.store.Begin(ctx)
	if err != nil {
		return nil, errx.Internal("begin update role", err)
	}
	defer func() { _ = tx.Rollback() }()

	var payload []byte
	var createdAt time.Time
	err = tx.QueryRow(ctx, `SELECT payload, created_at FROM iam_roles WHERE id = ?`, id).Scan(&payload, db.ScanTime(&createdAt))
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("role_not_found", fmt.Sprintf("role %q not found", id))
	}
	if err != nil {
		return nil, errx.Internal("load role for update", err)
	}
	existing, err := user.OpenRecord[user.RoleRecord](r.secrets, user.TableRoles, id, payload)
	if err != nil {
		return nil, errx.Internal("decrypt role for update", err)
	}
	nextRec := user.RoleRecord{
		Name:        name,
		Description: desc,
		Level:       level,
		IsSystem:    existing.IsSystem,
		Permissions: perms,
	}
	nextBlob, err := user.SealRecord(r.secrets, user.TableRoles, id, nextRec)
	if err != nil {
		return nil, errx.Internal("seal updated role", err)
	}
	nameIdx := r.secrets.BlindIndex(user.IdxDomainRole, name)
	var updatedAt time.Time
	err = tx.QueryRow(ctx, `
		UPDATE iam_roles SET name_idx = ?, payload = ?, updated_at = ? WHERE id = ? RETURNING updated_at
	`, nameIdx, nextBlob, r.store.NowArg(), id).Scan(db.ScanTime(&updatedAt))
	if err != nil {
		if db.IsUniqueViolation(err) {
			return nil, errx.Conflict("duplicate_role", fmt.Sprintf("role %q already exists", name), nil)
		}
		return nil, errx.Internal("update role", err)
	}
	if err := tx.Commit(); err != nil {
		return nil, errx.Internal("commit update role", err)
	}
	return &user.Role{
		ID: id, Name: name, Description: desc, Level: level,
		IsSystem: existing.IsSystem, Permissions: perms, CreatedAt: createdAt, UpdatedAt: updatedAt,
	}, nil
}

func (r *Repository) DeleteRole(ctx context.Context, id string) error {
	tx, err := r.store.Begin(ctx)
	if err != nil {
		return errx.Internal("begin delete role", err)
	}
	defer func() { _ = tx.Rollback() }()

	res, err := tx.Exec(ctx, `DELETE FROM iam_roles WHERE id = ?`, id)
	if err != nil {
		return errx.Internal("delete role", err)
	}
	affected, _ := res.RowsAffected()
	if affected == 0 {
		return errx.NotFound("role_not_found", fmt.Sprintf("role %q not found", id))
	}

	type uRow struct {
		id      string
		payload []byte
	}
	var users []uRow
	rows, err := tx.Query(ctx, `SELECT id, payload FROM iam_users`)
	if err != nil {
		return errx.Internal("scan users on role delete", err)
	}
	for rows.Next() {
		var u uRow
		if err := rows.Scan(&u.id, &u.payload); err == nil {
			users = append(users, u)
		}
	}
	if err := rows.Err(); err != nil {
		_ = rows.Close()
		return errx.Internal("iterate users on role delete", err)
	}
	_ = rows.Close()

	now := r.store.NowArg()
	for _, u := range users {
		rec, err := user.OpenRecord[user.UserRecord](r.secrets, user.TableUsers, u.id, u.payload)
		if err != nil || rec.RoleID != id {
			continue
		}
		rec.RoleID = ""
		nextBlob, err := user.SealRecord(r.secrets, user.TableUsers, u.id, rec)
		if err != nil {
			return errx.Internal("seal user after role delete", err)
		}
		if _, err := tx.Exec(ctx, `UPDATE iam_users SET payload = ?, updated_at = ? WHERE id = ?`, nextBlob, now, u.id); err != nil {
			return errx.Internal("clear deleted role from user", err)
		}
	}
	return tx.Commit()
}

func (r *Repository) ListOIDCProviders(ctx context.Context) ([]user.OIDCProvider, error) {
	rows, err := r.store.Query(ctx, `SELECT id, payload, created_at, updated_at FROM iam_oidc_providers`)
	if err != nil {
		return nil, errx.Internal("list oidc providers", err)
	}
	defer func() { _ = rows.Close() }()

	out := []user.OIDCProvider{}
	for rows.Next() {
		var id string
		var payload []byte
		var createdAt, updatedAt time.Time
		if err := rows.Scan(&id, &payload, db.ScanTime(&createdAt), db.ScanTime(&updatedAt)); err != nil {
			return nil, errx.Internal("scan oidc provider", err)
		}
		rec, err := user.OpenRecord[user.OIDCProviderRecord](r.secrets, user.TableOIDCProviders, id, payload)
		if err != nil {
			return nil, errx.Internal("decrypt oidc provider", err)
		}
		out = append(out, user.OIDCProvider{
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
		})
	}
	if err := rows.Err(); err != nil {
		return nil, errx.Internal("iterate oidc providers", err)
	}
	sort.Slice(out, func(i, j int) bool { return out[i].Name < out[j].Name })
	return out, nil
}

func (r *Repository) CreateOIDCProvider(ctx context.Context, p user.OIDCProvider, clientSecret string) (*user.OIDCProvider, error) {
	id := errx.NewUUIDv7()
	rec := user.OIDCProviderRecord{
		Slug:         p.Slug,
		Name:         p.Name,
		ProviderType: p.ProviderType,
		IssuerURL:    p.IssuerURL,
		AuthURL:      p.AuthURL,
		TokenURL:     p.TokenURL,
		UserInfoURL:  p.UserInfoURL,
		ClientID:     p.ClientID,
		ClientSecret: clientSecret,
		Scopes:       p.Scopes,
		Enabled:      p.Enabled,
	}
	blob, err := user.SealRecord(r.secrets, user.TableOIDCProviders, id, rec)
	if err != nil {
		return nil, errx.Internal("seal oidc provider", err)
	}
	slugIdx := r.secrets.BlindIndex(user.IdxDomainOIDCSlug, p.Slug)
	var createdAt, updatedAt time.Time
	err = r.store.QueryRow(ctx, `
		INSERT INTO iam_oidc_providers (id, slug_idx, payload)
		VALUES (?, ?, ?)
		RETURNING created_at, updated_at
	`, id, slugIdx, blob).Scan(db.ScanTime(&createdAt), db.ScanTime(&updatedAt))
	if err != nil {
		if db.IsUniqueViolation(err) {
			return nil, errx.Conflict("duplicate_slug", fmt.Sprintf("provider slug %q already exists", p.Slug), nil)
		}
		return nil, errx.Internal("create oidc provider", err)
	}
	out := p
	out.ID = id
	out.HasClientSecret = clientSecret != ""
	out.CreatedAt = createdAt
	out.UpdatedAt = updatedAt
	return &out, nil
}

func (r *Repository) UpdateOIDCProvider(ctx context.Context, id string, p user.OIDCProvider, clientSecret *string) (*user.OIDCProvider, error) {
	tx, err := r.store.Begin(ctx)
	if err != nil {
		return nil, errx.Internal("begin update oidc provider", err)
	}
	defer func() { _ = tx.Rollback() }()

	var payload []byte
	var createdAt time.Time
	err = tx.QueryRow(ctx, `SELECT payload, created_at FROM iam_oidc_providers WHERE id = ?`, id).Scan(&payload, db.ScanTime(&createdAt))
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("provider_not_found", fmt.Sprintf("oidc provider %q not found", id))
	}
	if err != nil {
		return nil, errx.Internal("load oidc provider", err)
	}
	existing, err := user.OpenRecord[user.OIDCProviderRecord](r.secrets, user.TableOIDCProviders, id, payload)
	if err != nil {
		return nil, errx.Internal("decrypt oidc provider", err)
	}
	secret := existing.ClientSecret
	if clientSecret != nil {
		secret = *clientSecret
	}
	nextRec := user.OIDCProviderRecord{
		Slug:         existing.Slug,
		Name:         p.Name,
		ProviderType: p.ProviderType,
		IssuerURL:    p.IssuerURL,
		AuthURL:      p.AuthURL,
		TokenURL:     p.TokenURL,
		UserInfoURL:  p.UserInfoURL,
		ClientID:     p.ClientID,
		ClientSecret: secret,
		Scopes:       p.Scopes,
		Enabled:      p.Enabled,
	}
	nextBlob, err := user.SealRecord(r.secrets, user.TableOIDCProviders, id, nextRec)
	if err != nil {
		return nil, errx.Internal("seal oidc provider", err)
	}
	var updatedAt time.Time
	err = tx.QueryRow(ctx, `
		UPDATE iam_oidc_providers SET payload = ?, updated_at = ? WHERE id = ? RETURNING updated_at
	`, nextBlob, r.store.NowArg(), id).Scan(db.ScanTime(&updatedAt))
	if err != nil {
		return nil, errx.Internal("update oidc provider", err)
	}
	if err := tx.Commit(); err != nil {
		return nil, errx.Internal("commit update oidc provider", err)
	}
	return &user.OIDCProvider{
		ID:              id,
		Slug:            existing.Slug,
		Name:            nextRec.Name,
		ProviderType:    nextRec.ProviderType,
		IssuerURL:       nextRec.IssuerURL,
		AuthURL:         nextRec.AuthURL,
		TokenURL:        nextRec.TokenURL,
		UserInfoURL:     nextRec.UserInfoURL,
		ClientID:        nextRec.ClientID,
		HasClientSecret: nextRec.ClientSecret != "",
		Scopes:          nextRec.Scopes,
		Enabled:         nextRec.Enabled,
		CreatedAt:       createdAt,
		UpdatedAt:       updatedAt,
	}, nil
}

func (r *Repository) DeleteOIDCProvider(ctx context.Context, id string) error {
	res, err := r.store.Exec(ctx, `DELETE FROM iam_oidc_providers WHERE id = ?`, id)
	if err != nil {
		return errx.Internal("delete oidc provider", err)
	}
	n, _ := res.RowsAffected()
	if n == 0 {
		return errx.NotFound("provider_not_found", fmt.Sprintf("oidc provider %q not found", id))
	}
	return nil
}
