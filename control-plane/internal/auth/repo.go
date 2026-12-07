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
)

type Repository struct {
	store *db.Store
}

func NewRepository(store *db.Store) *Repository {
	return &Repository{store: store}
}

func (r *Repository) EnsureSystemRoles(ctx context.Context) error {
	tx, err := r.store.Begin(ctx)
	if err != nil {
		return fmt.Errorf("begin seed system roles: %w", err)
	}
	defer func() { _ = tx.Rollback() }()

	var adminExists int
	err = tx.QueryRow(ctx, `SELECT 1 FROM roles WHERE id = 'role_admin'`).Scan(&adminExists)
	freshBootstrap := errors.Is(err, sql.ErrNoRows)
	if err != nil && !freshBootstrap {
		return fmt.Errorf("check admin role: %w", err)
	}

	now := r.store.NowArg()
	adminDesc := SystemRoleDescriptions["admin"]
	if adminDesc == "" {
		adminDesc = "Full administrative access to all control plane resources"
	}
	if _, err := tx.Exec(ctx, `
		INSERT INTO roles (id, name, description, is_system)
		VALUES ('role_admin', 'admin', ?, TRUE)
		ON CONFLICT (id) DO UPDATE SET
			description = EXCLUDED.description,
			is_system = TRUE,
			updated_at = ?
	`, adminDesc, now); err != nil {
		return fmt.Errorf("seed role admin: %w", err)
	}
	if _, err := tx.Exec(ctx, `DELETE FROM role_permissions WHERE role_id = 'role_admin'`); err != nil {
		return fmt.Errorf("clear admin perms: %w", err)
	}
	for _, p := range SystemRoles["admin"] {
		if _, err := tx.Exec(ctx, `
			INSERT INTO role_permissions (role_id, permission)
			VALUES ('role_admin', ?)
			ON CONFLICT DO NOTHING
		`, p); err != nil {
			return fmt.Errorf("seed admin perm %s: %w", p, err)
		}
	}

	if freshBootstrap {
		for name, perms := range SystemRoles {
			if name == "admin" {
				continue
			}
			roleID := "role_" + name
			desc := SystemRoleDescriptions[name]
			if _, err := tx.Exec(ctx, `
				INSERT INTO roles (id, name, description, is_system)
				VALUES (?, ?, ?, FALSE)
				ON CONFLICT (id) DO NOTHING
			`, roleID, name, desc); err != nil {
				return fmt.Errorf("seed starter role %s: %w", name, err)
			}
			for _, p := range perms {
				if _, err := tx.Exec(ctx, `
					INSERT INTO role_permissions (role_id, permission)
					VALUES (?, ?)
					ON CONFLICT DO NOTHING
				`, roleID, p); err != nil {
					return fmt.Errorf("seed starter role perm %s/%s: %w", name, p, err)
				}
			}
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

func (r *Repository) CreateUser(ctx context.Context, id, username, passHash, role string, mustChange bool) (*User, error) {
	tx, err := r.store.Begin(ctx)
	if err != nil {
		return nil, errx.Internal("begin create user", err)
	}
	defer func() { _ = tx.Rollback() }()

	var u User
	err = tx.QueryRow(ctx, `
		INSERT INTO users (id, username, password_hash, role, enabled, must_change_password)
		VALUES (?, ?, ?, ?, TRUE, ?)
		RETURNING id, username, role, enabled, must_change_password, created_at, updated_at
	`, id, username, passHash, role, mustChange).Scan(
		&u.ID, &u.Username, &u.Role, &u.Enabled, &u.MustChangePassword, db.ScanTime(&u.CreatedAt), db.ScanTime(&u.UpdatedAt),
	)
	if err != nil {
		if db.IsUniqueViolation(err) {
			return nil, errx.Conflict("duplicate_username", fmt.Sprintf("username %q already exists", username), nil)
		}
		return nil, errx.Internal("insert user", err)
	}

	_, _ = tx.Exec(ctx, `
		INSERT INTO user_roles (user_id, role_id)
		SELECT ?, id FROM roles WHERE name = ?
		ON CONFLICT DO NOTHING
	`, u.ID, role)

	if err := tx.Commit(); err != nil {
		return nil, errx.Internal("commit create user", err)
	}
	u.Roles = []string{role}
	u.Permissions, _ = r.PermissionsForUser(ctx, u.ID, u.Role)
	return &u, nil
}

func (r *Repository) FindUserByUsername(ctx context.Context, username string) (*User, string, error) {
	var u User
	var passHash string
	err := r.store.QueryRow(ctx, `
		SELECT id, username, first_name, last_name, email, phone, department, bio,
		       (avatar_etag <> ''), avatar_etag, totp_enabled,
		       password_hash, role, enabled, must_change_password, created_at, updated_at
		FROM users WHERE username = ?
	`, username).Scan(
		&u.ID, &u.Username, &u.FirstName, &u.LastName, &u.Email, &u.Phone, &u.Department, &u.Bio,
		&u.HasAvatar, &u.AvatarETag, &u.TOTPEnabled,
		&passHash, &u.Role, &u.Enabled, &u.MustChangePassword, db.ScanTime(&u.CreatedAt), db.ScanTime(&u.UpdatedAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, "", nil
	}
	if err != nil {
		return nil, "", errx.Internal("query user", err)
	}
	u.Permissions, _ = r.PermissionsForUser(ctx, u.ID, u.Role)
	return &u, passHash, nil
}

func (r *Repository) GetUser(ctx context.Context, id string) (*User, error) {
	var u User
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
	u.Permissions, _ = r.PermissionsForUser(ctx, u.ID, u.Role)
	u.Roles, _ = r.RolesForUser(ctx, u.ID, u.Role)
	return &u, nil
}

func (r *Repository) ListUsers(ctx context.Context) ([]User, error) {
	rows, err := r.store.Query(ctx, `
		SELECT id, username, first_name, last_name, email, phone, department, bio,
		       (avatar_etag <> ''), avatar_etag, totp_enabled,
		       role, enabled, must_change_password, created_at, updated_at
		FROM users ORDER BY username ASC
	`)
	if err != nil {
		return nil, errx.Internal("list users", err)
	}
	var out []User
	for rows.Next() {
		var u User
		if err := rows.Scan(
			&u.ID, &u.Username, &u.FirstName, &u.LastName, &u.Email, &u.Phone, &u.Department, &u.Bio,
			&u.HasAvatar, &u.AvatarETag, &u.TOTPEnabled,
			&u.Role, &u.Enabled, &u.MustChangePassword, db.ScanTime(&u.CreatedAt), db.ScanTime(&u.UpdatedAt),
		); err != nil {
			_ = rows.Close()
			return nil, errx.Internal("scan user", err)
		}
		out = append(out, u)
	}
	_ = rows.Close()

	for i := range out {
		out[i].Roles, _ = r.RolesForUser(ctx, out[i].ID, out[i].Role)
		out[i].Permissions, _ = r.PermissionsForUser(ctx, out[i].ID, out[i].Role)
	}
	if out == nil {
		out = []User{}
	}
	return out, nil
}

func (r *Repository) UpdateUser(ctx context.Context, id string, role *string, enabled *bool, passHash *string, mustChange *bool) (*User, error) {
	tx, err := r.store.Begin(ctx)
	if err != nil {
		return nil, errx.Internal("begin update user", err)
	}
	defer func() { _ = tx.Rollback() }()

	var curRole string
	var curEnabled, curMustChange bool
	var curPassHash string
	err = tx.QueryRow(ctx, `SELECT role, enabled, password_hash, must_change_password FROM users WHERE id = ?`, id).
		Scan(&curRole, &curEnabled, &curPassHash, &curMustChange)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("user_not_found", fmt.Sprintf("user %q not found", id))
	}
	if err != nil {
		return nil, errx.Internal("load user for update", err)
	}

	if role != nil {
		curRole = *role
	}
	if enabled != nil {
		curEnabled = *enabled
	}
	if passHash != nil {
		curPassHash = *passHash
	}
	if mustChange != nil {
		curMustChange = *mustChange
	}

	var u User
	err = tx.QueryRow(ctx, `
		UPDATE users
		SET role = ?, enabled = ?, password_hash = ?, must_change_password = ?, updated_at = ?
		WHERE id = ?
		RETURNING id, username, role, enabled, must_change_password, created_at, updated_at
	`, curRole, curEnabled, curPassHash, curMustChange, r.store.NowArg(), id).Scan(
		&u.ID, &u.Username, &u.Role, &u.Enabled, &u.MustChangePassword, db.ScanTime(&u.CreatedAt), db.ScanTime(&u.UpdatedAt),
	)
	if err != nil {
		return nil, errx.Internal("update user", err)
	}

	if role != nil {
		_, _ = tx.Exec(ctx, `DELETE FROM user_roles WHERE user_id = ?`, id)
		_, _ = tx.Exec(ctx, `
			INSERT INTO user_roles (user_id, role_id)
			SELECT ?, id FROM roles WHERE name = ?
			ON CONFLICT DO NOTHING
		`, id, curRole)
	}
	if err := tx.Commit(); err != nil {
		return nil, errx.Internal("commit update user", err)
	}
	u.Roles, _ = r.RolesForUser(ctx, u.ID, u.Role)
	u.Permissions, _ = r.PermissionsForUser(ctx, u.ID, u.Role)
	return &u, nil
}

func (r *Repository) DeleteUser(ctx context.Context, id string) error {
	res, err := r.store.Exec(ctx, `DELETE FROM users WHERE id = ?`, id)
	if err != nil {
		return errx.Internal("delete user", err)
	}
	affected, _ := res.RowsAffected()
	if affected == 0 {
		return errx.NotFound("user_not_found", fmt.Sprintf("user %q not found", id))
	}
	return nil
}

func (r *Repository) RolesForUser(ctx context.Context, userID, primaryRole string) ([]string, error) {
	rows, err := r.store.Query(ctx, `
		SELECT ro.name FROM user_roles ur
		JOIN roles ro ON ro.id = ur.role_id
		WHERE ur.user_id = ?
		ORDER BY ro.name ASC
	`, userID)
	if err != nil {
		return []string{primaryRole}, err
	}
	defer func() { _ = rows.Close() }()
	set := map[string]struct{}{}
	for rows.Next() {
		var name string
		if err := rows.Scan(&name); err == nil {
			set[name] = struct{}{}
		}
	}
	if primaryRole != "" {
		set[primaryRole] = struct{}{}
	}
	out := make([]string, 0, len(set))
	for k := range set {
		out = append(out, k)
	}
	sort.Strings(out)
	return out, nil
}

func (r *Repository) PermissionsForUser(ctx context.Context, userID, primaryRole string) ([]string, error) {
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

func (r *Repository) GetSessionUser(ctx context.Context, tokenHash string) (*User, time.Time, error) {
	var u User
	var expiresAt time.Time
	err := r.store.QueryRow(ctx, `
		SELECT u.id, u.username, u.first_name, u.last_name, u.email, u.phone, u.department, u.bio,
		       (u.avatar_etag <> ''), u.avatar_etag, u.totp_enabled,
		       u.role, u.enabled, u.must_change_password, u.created_at, u.updated_at, s.expires_at
		FROM sessions s
		JOIN users u ON u.id = s.user_id
		WHERE s.token_hash = ? AND s.expires_at > ? AND u.enabled = TRUE
	`, tokenHash, r.store.NowArg()).Scan(
		&u.ID, &u.Username, &u.FirstName, &u.LastName, &u.Email, &u.Phone, &u.Department, &u.Bio,
		&u.HasAvatar, &u.AvatarETag, &u.TOTPEnabled,
		&u.Role, &u.Enabled, &u.MustChangePassword,
		db.ScanTime(&u.CreatedAt), db.ScanTime(&u.UpdatedAt), db.ScanTime(&expiresAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, time.Time{}, nil
	}
	if err != nil {
		return nil, time.Time{}, errx.Internal("lookup session", err)
	}
	u.Permissions, _ = r.PermissionsForUser(ctx, u.ID, u.Role)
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

func (r *Repository) DeleteSessionsByUser(ctx context.Context, userID string) error {
	_, err := r.store.Exec(ctx, `DELETE FROM sessions WHERE user_id = ?`, userID)
	return err
}

func (r *Repository) ListRoles(ctx context.Context) ([]Role, error) {
	rows, err := r.store.Query(ctx, `
		SELECT id, name, description, is_system, created_at, updated_at
		FROM roles ORDER BY is_system DESC, name ASC
	`)
	if err != nil {
		return nil, errx.Internal("list roles", err)
	}
	var out []Role
	for rows.Next() {
		var ro Role
		if err := rows.Scan(&ro.ID, &ro.Name, &ro.Description, &ro.IsSystem, db.ScanTime(&ro.CreatedAt), db.ScanTime(&ro.UpdatedAt)); err != nil {
			_ = rows.Close()
			return nil, errx.Internal("scan role", err)
		}
		out = append(out, ro)
	}
	_ = rows.Close()

	for i := range out {
		out[i].Permissions, _ = r.rolePermissions(ctx, out[i].ID)
	}
	if out == nil {
		out = []Role{}
	}
	return out, nil
}

func (r *Repository) rolePermissions(ctx context.Context, roleID string) ([]string, error) {
	rows, err := r.store.Query(ctx, `SELECT permission FROM role_permissions WHERE role_id = ? ORDER BY permission ASC`, roleID)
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

func (r *Repository) UpsertRole(ctx context.Context, id, name, desc string, perms []string) (*Role, error) {
	if id == "role_admin" || strings.EqualFold(strings.TrimSpace(name), "admin") {
		return nil, errx.Forbidden("protected_admin_role", "the system admin role cannot be modified")
	}

	var existingSystem bool
	if err := r.store.QueryRow(ctx, `SELECT is_system FROM roles WHERE id = ?`, id).Scan(&existingSystem); err == nil && existingSystem {
		return nil, errx.Forbidden("protected_admin_role", "system roles cannot be modified")
	} else if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return nil, errx.Internal("check role before upsert", err)
	}

	tx, err := r.store.Begin(ctx)
	if err != nil {
		return nil, errx.Internal("begin upsert role", err)
	}
	defer func() { _ = tx.Rollback() }()

	var ro Role
	err = tx.QueryRow(ctx, `
		INSERT INTO roles (id, name, description, is_system)
		VALUES (?, ?, ?, FALSE)
		ON CONFLICT (id) DO UPDATE SET
			name = EXCLUDED.name,
			description = EXCLUDED.description,
			updated_at = ?
		RETURNING id, name, description, is_system, created_at, updated_at
	`, id, name, desc, r.store.NowArg()).Scan(&ro.ID, &ro.Name, &ro.Description, &ro.IsSystem, db.ScanTime(&ro.CreatedAt), db.ScanTime(&ro.UpdatedAt))
	if err != nil {
		return nil, errx.Internal("upsert role", err)
	}

	if _, err := tx.Exec(ctx, `DELETE FROM role_permissions WHERE role_id = ?`, id); err != nil {
		return nil, errx.Internal("clear role perms", err)
	}
	for _, p := range perms {
		if _, err := tx.Exec(ctx, `INSERT INTO role_permissions (role_id, permission) VALUES (?, ?) ON CONFLICT DO NOTHING`, id, p); err != nil {
			return nil, errx.Internal("insert role perm", err)
		}
	}
	if err := tx.Commit(); err != nil {
		return nil, errx.Internal("commit upsert role", err)
	}
	ro.Permissions = perms
	return &ro, nil
}

func (r *Repository) DeleteRole(ctx context.Context, id string) error {
	var isSystem bool
	err := r.store.QueryRow(ctx, `SELECT is_system FROM roles WHERE id = ?`, id).Scan(&isSystem)
	if errors.Is(err, sql.ErrNoRows) {
		return errx.NotFound("role_not_found", fmt.Sprintf("role %q not found", id))
	}
	if err != nil {
		return errx.Internal("check role", err)
	}
	if isSystem || id == "role_admin" {
		return errx.Forbidden("protected_admin_role", "the system admin role cannot be deleted")
	}
	_, err = r.store.Exec(ctx, `DELETE FROM roles WHERE id = ?`, id)
	return err
}

func (r *Repository) RoleExists(ctx context.Context, name string) (bool, error) {
	var exists int
	err := r.store.QueryRow(ctx, `SELECT 1 FROM roles WHERE name = ?`, name).Scan(&exists)
	if errors.Is(err, sql.ErrNoRows) {
		return false, nil
	}
	if err != nil {
		return false, errx.Internal("check role exists", err)
	}
	return true, nil
}

func (r *Repository) PermissionsForRole(ctx context.Context, roleName string) ([]string, error) {
	if roleName == "admin" {
		return []string{"*"}, nil
	}
	rows, err := r.store.Query(ctx, `
		SELECT rp.permission
		FROM role_permissions rp
		JOIN roles ro ON ro.id = rp.role_id
		WHERE ro.name = ?
		ORDER BY rp.permission ASC
	`, roleName)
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

func (r *Repository) CreateAPIToken(ctx context.Context, id, name, role, prefix, tokenHash, createdBy string, expiresAt *time.Time) (*APIToken, error) {
	var expArg any
	if expiresAt != nil {
		expArg = r.store.TimeArg(*expiresAt)
	}
	var tok APIToken
	err := r.store.QueryRow(ctx, `
		INSERT INTO api_tokens (id, name, scope, role, prefix, token_hash, created_by, expires_at)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?)
		RETURNING id, name, role, prefix, created_by, expires_at, last_used_at, created_at
	`, id, name, role, role, prefix, tokenHash, createdBy, expArg).Scan(
		&tok.ID, &tok.Name, &tok.Role, &tok.Prefix, &tok.CreatedBy,
		db.ScanNullTime(&tok.ExpiresAt), db.ScanNullTime(&tok.LastUsedAt), db.ScanTime(&tok.CreatedAt),
	)
	if err != nil {
		return nil, errx.Internal("create api token", err)
	}
	tok.Permissions, _ = r.PermissionsForRole(ctx, tok.Role)
	return &tok, nil
}

func (r *Repository) ListAPITokens(ctx context.Context) ([]APIToken, error) {
	rows, err := r.store.Query(ctx, `
		SELECT id, name, role, prefix, created_by, expires_at, last_used_at, created_at
		FROM api_tokens ORDER BY created_at DESC
	`)
	if err != nil {
		return nil, errx.Internal("list api tokens", err)
	}
	var out []APIToken
	for rows.Next() {
		var tok APIToken
		if err := rows.Scan(
			&tok.ID, &tok.Name, &tok.Role, &tok.Prefix, &tok.CreatedBy,
			db.ScanNullTime(&tok.ExpiresAt), db.ScanNullTime(&tok.LastUsedAt), db.ScanTime(&tok.CreatedAt),
		); err != nil {
			_ = rows.Close()
			return nil, errx.Internal("scan api token", err)
		}
		out = append(out, tok)
	}
	_ = rows.Close()

	rolePerms := map[string][]string{}
	for i := range out {
		perms, ok := rolePerms[out[i].Role]
		if !ok {
			perms, _ = r.PermissionsForRole(ctx, out[i].Role)
			rolePerms[out[i].Role] = perms
		}
		out[i].Permissions = perms
	}
	if out == nil {
		out = []APIToken{}
	}
	return out, nil
}

func (r *Repository) FindValidAPIToken(ctx context.Context, tokenHash string) (*APIToken, error) {
	var tok APIToken
	err := r.store.QueryRow(ctx, `
		SELECT id, name, role, prefix, created_by, expires_at, last_used_at, created_at
		FROM api_tokens
		WHERE token_hash = ? AND (expires_at IS NULL OR expires_at > ?)
	`, tokenHash, r.store.NowArg()).Scan(
		&tok.ID, &tok.Name, &tok.Role, &tok.Prefix, &tok.CreatedBy,
		db.ScanNullTime(&tok.ExpiresAt), db.ScanNullTime(&tok.LastUsedAt), db.ScanTime(&tok.CreatedAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	tok.Permissions, _ = r.PermissionsForRole(ctx, tok.Role)
	_, _ = r.store.Exec(ctx, `UPDATE api_tokens SET last_used_at = ? WHERE id = ?`, r.store.NowArg(), tok.ID)
	return &tok, nil
}

func (r *Repository) DeleteAPIToken(ctx context.Context, id string) error {
	res, err := r.store.Exec(ctx, `DELETE FROM api_tokens WHERE id = ?`, id)
	if err != nil {
		return errx.Internal("delete api token", err)
	}
	affected, _ := res.RowsAffected()
	if affected == 0 {
		return errx.NotFound("token_not_found", fmt.Sprintf("api token %q not found", id))
	}
	return nil
}
