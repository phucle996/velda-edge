package rbac

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"sort"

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

func (r *Repository) CreateUser(ctx context.Context, id, username, passHash, role string, mustChange bool) (*user.User, error) {
	tx, err := r.store.Begin(ctx)
	if err != nil {
		return nil, errx.Internal("begin create user", err)
	}
	defer func() { _ = tx.Rollback() }()

	var u user.User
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

	if role != "" {
		_, _ = tx.Exec(ctx, `
			INSERT INTO user_roles (user_id, role_id)
			SELECT ?, id FROM roles WHERE name = ?
			ON CONFLICT DO NOTHING
		`, u.ID, role)
		var lvl int
		if err := tx.QueryRow(ctx, `SELECT level FROM roles WHERE name = ?`, role).Scan(&lvl); err == nil {
			u.RoleLevel = &lvl
		}
	}

	if err := tx.Commit(); err != nil {
		return nil, errx.Internal("commit create user", err)
	}
	if role != "" {
		u.Roles = []string{role}
	} else {
		u.Roles = []string{}
	}
	return &u, nil
}

func (r *Repository) GetUser(ctx context.Context, id string) (*user.User, error) {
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
	u.Roles, _ = r.rolesForUser(ctx, u.ID, u.Role)
	return &u, nil
}

func (r *Repository) ListUsers(ctx context.Context) ([]user.User, error) {
	rows, err := r.store.Query(ctx, `
		SELECT u.id, u.username, u.first_name, u.last_name, u.email, u.phone, u.department, u.bio,
		       (u.avatar_etag <> ''), u.avatar_etag, u.totp_enabled,
		       u.role,
		       (SELECT MIN(ro.level) FROM roles ro
		        LEFT JOIN user_roles ur ON ur.role_id = ro.id AND ur.user_id = u.id
		        WHERE ur.user_id IS NOT NULL OR ro.name = u.role) AS role_level,
		       u.enabled, u.must_change_password, u.created_at, u.updated_at
		FROM users u
		ORDER BY COALESCE(role_level, 1000000) ASC, u.username ASC
	`)
	if err != nil {
		return nil, errx.Internal("list users", err)
	}
	var out []user.User
	for rows.Next() {
		var u user.User
		var roleLevel sql.NullInt64
		if err := rows.Scan(
			&u.ID, &u.Username, &u.FirstName, &u.LastName, &u.Email, &u.Phone, &u.Department, &u.Bio,
			&u.HasAvatar, &u.AvatarETag, &u.TOTPEnabled,
			&u.Role, &roleLevel, &u.Enabled, &u.MustChangePassword, db.ScanTime(&u.CreatedAt), db.ScanTime(&u.UpdatedAt),
		); err != nil {
			_ = rows.Close()
			return nil, errx.Internal("scan user", err)
		}
		if roleLevel.Valid {
			v := int(roleLevel.Int64)
			u.RoleLevel = &v
		}
		out = append(out, u)
	}
	_ = rows.Close()

	for i := range out {
		out[i].Roles, _ = r.rolesForUser(ctx, out[i].ID, out[i].Role)
	}
	if out == nil {
		out = []user.User{}
	}
	return out, nil
}

func (r *Repository) UpdateUser(ctx context.Context, id string, role *string, enabled *bool, passHash *string, mustChange *bool) (*user.User, error) {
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

	var u user.User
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
		if curRole != "" {
			_, _ = tx.Exec(ctx, `
				INSERT INTO user_roles (user_id, role_id)
				SELECT ?, id FROM roles WHERE name = ?
				ON CONFLICT DO NOTHING
			`, id, curRole)
		}
	}
	if curRole != "" {
		var lvl int
		if err := tx.QueryRow(ctx, `SELECT level FROM roles WHERE name = ?`, curRole).Scan(&lvl); err == nil {
			u.RoleLevel = &lvl
		}
	}
	if err := tx.Commit(); err != nil {
		return nil, errx.Internal("commit update user", err)
	}
	u.Roles, _ = r.rolesForUser(ctx, u.ID, u.Role)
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

func (r *Repository) DeleteSessionsByUser(ctx context.Context, userID string) error {
	_, err := r.store.Exec(ctx, `DELETE FROM sessions WHERE user_id = ?`, userID)
	return err
}

func (r *Repository) DisableUserTOTP(ctx context.Context, userID string) error {
	_, err := r.store.Exec(ctx, `
		UPDATE users SET totp_secret = '', totp_enabled = FALSE, totp_recovery_hashes = '[]', updated_at = ? WHERE id = ?
	`, r.store.NowArg(), userID)
	if err != nil {
		return errx.Internal("disable totp", err)
	}
	return nil
}

func (r *Repository) rolesForUser(ctx context.Context, userID, primaryRole string) ([]string, error) {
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

func (r *Repository) GetRole(ctx context.Context, id string) (*user.Role, error) {
	var ro user.Role
	err := r.store.QueryRow(ctx, `
		SELECT id, name, description, level, is_system, created_at, updated_at
		FROM roles WHERE id = ?
	`, id).Scan(&ro.ID, &ro.Name, &ro.Description, &ro.Level, &ro.IsSystem, db.ScanTime(&ro.CreatedAt), db.ScanTime(&ro.UpdatedAt))
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("role_not_found", fmt.Sprintf("role %q not found", id))
	}
	if err != nil {
		return nil, errx.Internal("get role", err)
	}
	ro.Permissions, _ = r.rolePermissions(ctx, ro.ID)
	return &ro, nil
}

func (r *Repository) ListRoles(ctx context.Context) ([]user.Role, error) {
	rows, err := r.store.Query(ctx, `
		SELECT id, name, description, level, is_system, created_at, updated_at
		FROM roles ORDER BY level ASC, name ASC
	`)
	if err != nil {
		return nil, errx.Internal("list roles", err)
	}
	var out []user.Role
	for rows.Next() {
		var ro user.Role
		if err := rows.Scan(&ro.ID, &ro.Name, &ro.Description, &ro.Level, &ro.IsSystem, db.ScanTime(&ro.CreatedAt), db.ScanTime(&ro.UpdatedAt)); err != nil {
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
		out = []user.Role{}
	}
	return out, nil
}

func (r *Repository) GetRoleByName(ctx context.Context, roleName string) (*user.Role, error) {
	var ro user.Role
	err := r.store.QueryRow(ctx, `
		SELECT id, name, description, level, is_system, created_at, updated_at
		FROM roles WHERE name = ?
	`, roleName).Scan(&ro.ID, &ro.Name, &ro.Description, &ro.Level, &ro.IsSystem, db.ScanTime(&ro.CreatedAt), db.ScanTime(&ro.UpdatedAt))
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.Validation("unknown_role", fmt.Sprintf("role %q does not exist", roleName))
	}
	if err != nil {
		return nil, errx.Internal("lookup role", err)
	}
	ro.Permissions, _ = r.rolePermissions(ctx, ro.ID)
	return &ro, nil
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

func (r *Repository) CreateRole(ctx context.Context, id, name, desc string, level int, perms []string) (*user.Role, error) {
	tx, err := r.store.Begin(ctx)
	if err != nil {
		return nil, errx.Internal("begin create role", err)
	}
	defer func() { _ = tx.Rollback() }()

	var ro user.Role
	err = tx.QueryRow(ctx, `
		INSERT INTO roles (id, name, description, level, is_system)
		VALUES (?, ?, ?, ?, FALSE)
		RETURNING id, name, description, level, is_system, created_at, updated_at
	`, id, name, desc, level).Scan(&ro.ID, &ro.Name, &ro.Description, &ro.Level, &ro.IsSystem, db.ScanTime(&ro.CreatedAt), db.ScanTime(&ro.UpdatedAt))
	if err != nil {
		if db.IsUniqueViolation(err) {
			return nil, errx.Conflict("duplicate_role", fmt.Sprintf("role %q already exists", name), nil)
		}
		return nil, errx.Internal("create role", err)
	}
	for _, p := range perms {
		if _, err := tx.Exec(ctx, `INSERT INTO role_permissions (role_id, permission) VALUES (?, ?) ON CONFLICT DO NOTHING`, id, p); err != nil {
			return nil, errx.Internal("insert role perm", err)
		}
	}
	if err := tx.Commit(); err != nil {
		return nil, errx.Internal("commit create role", err)
	}
	ro.Permissions = perms
	return &ro, nil
}

func (r *Repository) UpdateRole(ctx context.Context, id, name, desc string, level int, perms []string) (*user.Role, error) {
	tx, err := r.store.Begin(ctx)
	if err != nil {
		return nil, errx.Internal("begin update role", err)
	}
	defer func() { _ = tx.Rollback() }()

	var oldName string
	err = tx.QueryRow(ctx, `SELECT name FROM roles WHERE id = ?`, id).Scan(&oldName)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("role_not_found", fmt.Sprintf("role %q not found", id))
	}
	if err != nil {
		return nil, errx.Internal("load role for update", err)
	}

	var ro user.Role
	err = tx.QueryRow(ctx, `
		UPDATE roles
		SET name = ?, description = ?, level = ?, updated_at = ?
		WHERE id = ?
		RETURNING id, name, description, level, is_system, created_at, updated_at
	`, name, desc, level, r.store.NowArg(), id).Scan(&ro.ID, &ro.Name, &ro.Description, &ro.Level, &ro.IsSystem, db.ScanTime(&ro.CreatedAt), db.ScanTime(&ro.UpdatedAt))
	if err != nil {
		if db.IsUniqueViolation(err) {
			return nil, errx.Conflict("duplicate_role", fmt.Sprintf("role %q already exists", name), nil)
		}
		return nil, errx.Internal("update role", err)
	}
	if oldName != name {
		if _, err := tx.Exec(ctx, `UPDATE users SET role = ? WHERE role = ?`, name, oldName); err != nil {
			return nil, errx.Internal("sync renamed role on users", err)
		}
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
		return nil, errx.Internal("commit update role", err)
	}
	ro.Permissions = perms
	return &ro, nil
}

func (r *Repository) DeleteRole(ctx context.Context, id string) error {
	tx, err := r.store.Begin(ctx)
	if err != nil {
		return errx.Internal("begin delete role", err)
	}
	defer func() { _ = tx.Rollback() }()

	var name string
	err = tx.QueryRow(ctx, `SELECT name FROM roles WHERE id = ?`, id).Scan(&name)
	if errors.Is(err, sql.ErrNoRows) {
		return errx.NotFound("role_not_found", fmt.Sprintf("role %q not found", id))
	}
	if err != nil {
		return errx.Internal("check role", err)
	}
	if _, err := tx.Exec(ctx, `UPDATE users SET role = '' WHERE role = ?`, name); err != nil {
		return errx.Internal("clear deleted role from users", err)
	}
	if _, err := tx.Exec(ctx, `DELETE FROM roles WHERE id = ?`, id); err != nil {
		return errx.Internal("delete role", err)
	}
	return tx.Commit()
}

func (r *Repository) ListOIDCProviders(ctx context.Context) ([]user.OIDCProvider, error) {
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

	var out []user.OIDCProvider
	for rows.Next() {
		var p user.OIDCProvider
		if err := rows.Scan(
			&p.ID, &p.Slug, &p.Name, &p.ProviderType, &p.IssuerURL, &p.AuthURL, &p.TokenURL, &p.UserInfoURL,
			&p.ClientID, &p.HasClientSecret, &p.Scopes, &p.Enabled, db.ScanTime(&p.CreatedAt), db.ScanTime(&p.UpdatedAt),
		); err != nil {
			return nil, errx.Internal("scan oidc provider", err)
		}
		out = append(out, p)
	}
	if out == nil {
		out = []user.OIDCProvider{}
	}
	return out, nil
}

func (r *Repository) CreateOIDCProvider(ctx context.Context, p user.OIDCProvider, sealedSecret string) (*user.OIDCProvider, error) {
	var out user.OIDCProvider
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

func (r *Repository) UpdateOIDCProvider(ctx context.Context, id string, p user.OIDCProvider, sealedSecret *string) (*user.OIDCProvider, error) {
	var out user.OIDCProvider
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
