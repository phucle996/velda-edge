package auth

import (
	"context"
	"crypto/rand"
	"database/sql"
	"encoding/binary"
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

type AuthFlow struct {
	TokenHash    string
	Kind         string
	UserID       string
	ProviderID   string
	CodeVerifier string
	ExpiresAt    time.Time
}

type APIToken struct {
	ID          string     `json:"id"`
	Name        string     `json:"name"`
	APIKey      string     `json:"api_key"`
	Level       int        `json:"-"`
	Manageable  bool       `json:"manageable,omitempty"`
	Permissions []string   `json:"-"`
	CreatedBy   string     `json:"created_by"`
	ExpiresAt   *time.Time `json:"expires_at,omitempty"`
	LastUsedAt  *time.Time `json:"last_used_at,omitempty"`
	CreatedAt   time.Time  `json:"created_at"`
}

func NewRepository(store *db.Store, secrets *secretbox.Box) *Repository {
	return &Repository{store: store, secrets: secrets}
}

func (r *Repository) IsPostgres() bool {
	return r != nil && r.store != nil && r.store.IsPostgres()
}

func (r *Repository) ListenInvalidations(ctx context.Context, onReady func(), onEvent func(string)) error {
	if r.store.Pool == nil {
		return nil
	}
	conn, err := r.store.Pool.Acquire(ctx)
	if err != nil {
		return err
	}
	defer conn.Release()

	if _, err := conn.Exec(ctx, "LISTEN "+db.AuthNotifyChannel); err != nil {
		return err
	}
	if onReady != nil {
		onReady()
	}
	for {
		n, err := conn.Conn().WaitForNotification(ctx)
		if err != nil {
			return err
		}
		onEvent(n.Payload)
	}
}

func (r *Repository) NotifyInvalidation(ctx context.Context, event string) {
	if r.IsPostgres() {
		_, _ = r.store.Exec(ctx, "SELECT pg_notify(?, ?)", db.AuthNotifyChannel, event)
	}
}

func (r *Repository) EnsureAdminRole(ctx context.Context) (string, error) {
	if r.secrets == nil || !r.secrets.Enabled() {
		return "", errors.New("VELDA_CP_SECRET_KEY is required")
	}

	var count int64
	if err := r.store.QueryRow(ctx, `SELECT COUNT(*) FROM iam_roles`).Scan(&count); err != nil {
		return "", fmt.Errorf("count iam_roles: %w", err)
	}
	if count == 0 {
		defaults := []user.RoleRecord{
			{
				Name:        "admin",
				Description: "Full administrative access to all control plane resources",
				Level:       user.RootLevel,
				IsSystem:    true,
				Permissions: append([]string(nil), user.AllPermissions...),
			},
			{
				Name:        "operator",
				Description: "Manage gateway config, PR lifecycle, releases, observability, and audit logs",
				Level:       2,
				Permissions: []string{
					"listeners:read", "listeners:write",
					"upstreams:read", "upstreams:write",
					"routes:read", "routes:write",
					"plugins:read", "plugins:write",
					"containers:read", "containers:write",
					"etp:read", "etp:write",
					"tls:read", "tls:write",
					"config:export", "config:import", "config:validate",
					"changes:read", "changes:commit",
					"changes:pr:create", "changes:pr:comment", "changes:pr:review", "changes:pr:merge",
					"releases:sync", "releases:rollback",
					"observability:metrics:read", "observability:logs:read",
					"observability:traces:read", "observability:connections:read",
					"observability:connections:write", "audit:read",
				},
			},
			{
				Name:        "editor",
				Description: "Edit gateway config, author commits/PRs, and read observability signals",
				Level:       3,
				Permissions: []string{
					"listeners:read", "listeners:write",
					"upstreams:read", "upstreams:write",
					"routes:read", "routes:write",
					"plugins:read", "plugins:write",
					"containers:read", "containers:write",
					"etp:read", "etp:write",
					"tls:read", "tls:write",
					"config:export", "config:import", "config:validate",
					"changes:read", "changes:commit", "changes:pr:create", "changes:pr:comment",
					"releases:sync",
					"observability:metrics:read", "observability:logs:read",
					"observability:traces:read", "observability:connections:read",
				},
			},
			{
				Name:        "reviewer",
				Description: "Review PRs, inspect gateway config, audit logs, and observability signals",
				Level:       3,
				Permissions: []string{
					"listeners:read", "upstreams:read", "routes:read", "plugins:read", "containers:read", "etp:read", "tls:read",
					"config:export", "config:validate",
					"changes:read", "changes:pr:comment", "changes:pr:review",
					"releases:sync",
					"observability:metrics:read", "observability:logs:read",
					"observability:traces:read", "observability:connections:read",
					"audit:read",
				},
			},
			{
				Name:        "viewer",
				Description: "Read-only access to gateway config, releases, and observability signals",
				Level:       4,
				Permissions: []string{
					"listeners:read", "upstreams:read", "routes:read", "plugins:read", "containers:read", "etp:read", "tls:read",
					"config:export", "changes:read", "releases:sync",
					"observability:metrics:read", "observability:logs:read",
					"observability:traces:read", "observability:connections:read",
				},
			},
			{
				Name:        "sync-agent",
				Description: "Data Plane velda-sync snapshot pull (releases:sync)",
				Level:       5,
				Permissions: []string{"releases:sync"},
			},
		}
		var randBuf [8]byte
		for i := len(defaults) - 1; i > 0; i-- {
			_, _ = rand.Read(randBuf[:])
			j := int(binary.LittleEndian.Uint64(randBuf[:]) % uint64(i+1))
			defaults[i], defaults[j] = defaults[j], defaults[i]
		}
		tx, err := r.store.Begin(ctx)
		if err != nil {
			return "", fmt.Errorf("begin seed iam_roles: %w", err)
		}
		defer func() { _ = tx.Rollback() }()
		var adminID string
		for _, rec := range defaults {
			id := errx.NewUUIDv7()
			if rec.Name == "admin" {
				adminID = id
			}
			blob, err := user.SealRecord(r.secrets, user.TableRoles, id, rec)
			if err != nil {
				return "", fmt.Errorf("seal default role %q: %w", rec.Name, err)
			}
			nameIdx := r.secrets.BlindIndex(user.IdxDomainRole, rec.Name)
			if _, err := tx.Exec(ctx, `
				INSERT INTO iam_roles (id, name_idx, payload) VALUES (?, ?, ?) ON CONFLICT (name_idx) DO NOTHING
			`, id, nameIdx, blob); err != nil {
				return "", fmt.Errorf("insert default role %q: %w", rec.Name, err)
			}
		}
		if err := tx.Commit(); err != nil {
			return "", err
		}
		return adminID, nil
	}

	cond, args := db.MatchIn("name_idx", r.secrets.BlindIndexes(user.IdxDomainRole, "admin"))
	var existingID string
	err := r.store.QueryRow(ctx, `SELECT id FROM iam_roles WHERE `+cond, args...).Scan(&existingID)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return "", fmt.Errorf("lookup admin role: %w", err)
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
			return "", fmt.Errorf("seal admin role: %w", err)
		}
		if _, err := r.store.Exec(ctx, `
			UPDATE iam_roles SET name_idx = ?, payload = ?, updated_at = ? WHERE id = ?
		`, nameIdx, blob, r.store.NowArg(), existingID); err != nil {
			return "", fmt.Errorf("update admin role: %w", err)
		}
		return existingID, nil
	}

	newID := errx.NewUUIDv7()
	blob, err := user.SealRecord(r.secrets, user.TableRoles, newID, rec)
	if err != nil {
		return "", fmt.Errorf("seal new admin role: %w", err)
	}
	if _, err := r.store.Exec(ctx, `
		INSERT INTO iam_roles (id, name_idx, payload) VALUES (?, ?, ?)
	`, newID, nameIdx, blob); err != nil {
		return "", fmt.Errorf("insert admin role: %w", err)
	}
	return newID, nil
}

func (r *Repository) CountUsers(ctx context.Context) (int64, error) {
	var n int64
	if err := r.store.QueryRow(ctx, "SELECT COUNT(*) FROM iam_users").Scan(&n); err != nil {
		return 0, err
	}
	return n, nil
}

func (r *Repository) CreateBootstrapUser(ctx context.Context, id, username, passHash, roleID string, mustChange bool) error {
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
	cond, args := db.MatchIn("username_idx", r.secrets.BlindIndexes(user.IdxDomainUser, username))
	rows, err := r.store.Query(ctx, `
		WITH target AS (
			SELECT id, payload, created_at, updated_at
			FROM iam_users WHERE `+cond+`
		)
		SELECT 'u' AS kind, id, payload, created_at, updated_at FROM target
		UNION ALL
		SELECT 'r' AS kind, id, payload, created_at, updated_at FROM iam_roles
		WHERE EXISTS (SELECT 1 FROM target)
	`, args...)
	if err != nil {
		return nil, "", errx.Internal("query user", err)
	}
	defer func() { _ = rows.Close() }()

	var foundUser bool
	var uID string
	var uRec user.UserRecord
	var uCreated, uUpdated time.Time
	roles := make(map[string]*user.Role)
	for rows.Next() {
		var kind, id string
		var payload []byte
		var cAt, uAt time.Time
		if err := rows.Scan(&kind, &id, &payload, db.ScanTime(&cAt), db.ScanTime(&uAt)); err != nil {
			return nil, "", errx.Internal("scan user", err)
		}
		if kind == "u" {
			rec, err := user.OpenRecord[user.UserRecord](r.secrets, user.TableUsers, id, payload)
			if err != nil {
				return nil, "", errx.Internal("decrypt user", err)
			}
			foundUser, uID, uRec, uCreated, uUpdated = true, id, rec, cAt, uAt
		} else {
			rec, err := user.OpenRecord[user.RoleRecord](r.secrets, user.TableRoles, id, payload)
			if err != nil {
				return nil, "", errx.Internal("decrypt role", err)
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
		return nil, "", errx.Internal("iterate user", err)
	}
	if !foundUser {
		return nil, "", nil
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
	return &u, uRec.PasswordHash, nil
}

func (r *Repository) GetUserByID(ctx context.Context, id string) (*user.User, error) {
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

func (r *Repository) CreateSession(ctx context.Context, tokenHash, userID, remoteIP, userAgent string, expiresAt time.Time) error {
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
	rows, err := r.store.Query(ctx, `
		WITH target AS (
			SELECT u.id, u.payload, u.created_at, u.updated_at, s.expires_at
			FROM iam_sessions s
			JOIN iam_users u ON u.id = s.user_id
			WHERE s.token_hash = ? AND s.expires_at > ?
		)
		SELECT 'u' AS kind, id, payload, created_at, updated_at, expires_at FROM target
		UNION ALL
		SELECT 'r' AS kind, id, payload, created_at, updated_at, NULL AS expires_at FROM iam_roles
		WHERE EXISTS (SELECT 1 FROM target)
	`, tokenHash, r.store.NowArg())
	if err != nil {
		return nil, time.Time{}, errx.Internal("lookup session", err)
	}
	defer func() { _ = rows.Close() }()

	var foundUser bool
	var uID string
	var uRec user.UserRecord
	var uCreated, uUpdated, expiresAt time.Time
	roles := make(map[string]*user.Role)
	for rows.Next() {
		var kind, rowID string
		var payload []byte
		var cAt, uAt time.Time
		var expPtr *time.Time
		if err := rows.Scan(&kind, &rowID, &payload, db.ScanTime(&cAt), db.ScanTime(&uAt), db.ScanNullTime(&expPtr)); err != nil {
			return nil, time.Time{}, errx.Internal("scan session user", err)
		}
		if kind == "u" {
			rec, err := user.OpenRecord[user.UserRecord](r.secrets, user.TableUsers, rowID, payload)
			if err != nil {
				return nil, time.Time{}, errx.Internal("decrypt session user", err)
			}
			if expPtr != nil {
				expiresAt = *expPtr
			}
			foundUser, uID, uRec, uCreated, uUpdated = true, rowID, rec, cAt, uAt
		} else {
			rec, err := user.OpenRecord[user.RoleRecord](r.secrets, user.TableRoles, rowID, payload)
			if err != nil {
				return nil, time.Time{}, errx.Internal("decrypt role", err)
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
		return nil, time.Time{}, errx.Internal("iterate session user", err)
	}
	if !foundUser || !uRec.Enabled {
		return nil, time.Time{}, nil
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
	if rec.TOTPSecret != "" {
		secret, err = r.secrets.Open(rec.TOTPSecret)
		if err != nil {
			return "", false, nil, errx.Internal("decrypt totp secret", err)
		}
	}
	hashes := rec.TOTPRecoveryHashes
	if hashes == nil {
		hashes = []string{}
	}
	return secret, rec.TOTPEnabled, hashes, nil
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

func (r *Repository) CreateAuthFlow(ctx context.Context, f AuthFlow) error {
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

func (r *Repository) ConsumeAuthFlow(ctx context.Context, tokenHash string, kinds ...string) (*AuthFlow, error) {
	ph := make([]string, len(kinds))
	args := make([]any, 0, len(kinds)+2)
	args = append(args, tokenHash)
	for i, k := range kinds {
		ph[i] = "?"
		args = append(args, k)
	}
	args = append(args, r.store.NowArg())

	var f AuthFlow
	err := r.store.QueryRow(ctx, `
		DELETE FROM auth_flows
		WHERE token_hash = ? AND kind IN (`+strings.Join(ph, ",")+`) AND expires_at > ?
		RETURNING token_hash, kind, user_id, provider_id, code_verifier, expires_at
	`, args...).Scan(
		&f.TokenHash, &f.Kind, &f.UserID, &f.ProviderID, &f.CodeVerifier, db.ScanTime(&f.ExpiresAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, nil
	}
	if err != nil {
		return nil, errx.Internal("consume auth flow", err)
	}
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
	if err := rows.Err(); err != nil {
		return nil, errx.Internal("iterate public oidc providers", err)
	}
	sort.Slice(out, func(i, j int) bool { return out[i].Name < out[j].Name })
	return out, nil
}

func (r *Repository) GetOIDCProviderBySlug(ctx context.Context, slug string) (*user.OIDCProvider, string, error) {
	cond, args := db.MatchIn("slug_idx", r.secrets.BlindIndexes(user.IdxDomainOIDCSlug, slug))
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
	var clientSecret string
	if rec.ClientSecret != "" {
		clientSecret, err = r.secrets.Open(rec.ClientSecret)
		if err != nil {
			return nil, "", errx.Internal("decrypt oidc provider secret", err)
		}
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
		HasClientSecret: clientSecret != "",
		Scopes:          rec.Scopes,
		Enabled:         rec.Enabled,
		CreatedAt:       createdAt,
		UpdatedAt:       updatedAt,
	}
	return p, clientSecret, nil
}

func (r *Repository) LinkUserIdentity(ctx context.Context, userID, providerID, subject, email, name string) error {
	subIndexes := r.secrets.BlindIndexes(user.IdxDomainOIDCSub, providerID+":"+subject)
	cond, args := db.MatchIn("subject_idx", subIndexes)
	qArgs := append([]any{providerID, userID}, args...)
	rows, err := r.store.Query(ctx, `
		SELECT id, user_id FROM iam_user_identities
		WHERE provider_id = ? AND (user_id = ? OR `+cond+`)
	`, qArgs...)
	if err != nil {
		return errx.Internal("check identity link", err)
	}
	var id string
	for rows.Next() {
		var rowID, rowUserID string
		if err := rows.Scan(&rowID, &rowUserID); err != nil {
			_ = rows.Close()
			return errx.Internal("scan identity link", err)
		}
		if rowUserID != userID {
			_ = rows.Close()
			return errx.Conflict("identity_already_linked", "this external account is already linked to another user", nil)
		}
		id = rowID
	}
	if err := rows.Err(); err != nil {
		_ = rows.Close()
		return errx.Internal("iterate identity link", err)
	}
	_ = rows.Close()
	if id == "" {
		id = errx.NewUUIDv7()
	}

	rec := user.UserIdentityRecord{
		Subject:       subject,
		ExternalEmail: email,
		ExternalName:  name,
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
	cond, args := db.MatchIn("ui.subject_idx", subIndexes)
	qArgs := append([]any{providerID}, args...)
	rows, err := r.store.Query(ctx, `
		WITH target AS (
			SELECT ui.id AS ident_id, u.id, u.payload, u.created_at, u.updated_at
			FROM iam_user_identities ui
			JOIN iam_users u ON u.id = ui.user_id
			WHERE ui.provider_id = ? AND `+cond+`
		)
		SELECT 'u' AS kind, ident_id, id, payload, created_at, updated_at FROM target
		UNION ALL
		SELECT 'r' AS kind, '' AS ident_id, id, payload, created_at, updated_at FROM iam_roles
		WHERE EXISTS (SELECT 1 FROM target)
	`, qArgs...)
	if err != nil {
		return nil, "", errx.Internal("lookup identity", err)
	}
	defer func() { _ = rows.Close() }()

	var foundUser bool
	var identityID, uID string
	var uRec user.UserRecord
	var uCreated, uUpdated time.Time
	roles := make(map[string]*user.Role)
	for rows.Next() {
		var kind, iID, rowID string
		var payload []byte
		var cAt, uAt time.Time
		if err := rows.Scan(&kind, &iID, &rowID, &payload, db.ScanTime(&cAt), db.ScanTime(&uAt)); err != nil {
			return nil, "", errx.Internal("scan identity user", err)
		}
		if kind == "u" {
			rec, err := user.OpenRecord[user.UserRecord](r.secrets, user.TableUsers, rowID, payload)
			if err != nil {
				return nil, "", errx.Internal("decrypt identity user", err)
			}
			foundUser, identityID, uID, uRec, uCreated, uUpdated = true, iID, rowID, rec, cAt, uAt
		} else {
			rec, err := user.OpenRecord[user.RoleRecord](r.secrets, user.TableRoles, rowID, payload)
			if err != nil {
				return nil, "", errx.Internal("decrypt role", err)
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
		return nil, "", errx.Internal("iterate identity user", err)
	}
	if !foundUser {
		return nil, "", nil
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
	return &u, identityID, nil
}

func (r *Repository) TouchIdentityLogin(ctx context.Context, identityID string) {
	_, _ = r.store.Exec(ctx, `UPDATE iam_user_identities SET last_login_at = ? WHERE id = ?`, r.store.NowArg(), identityID)
}

func (r *Repository) CreateAPIToken(ctx context.Context, id, name, apiKey, secretHash string, level int, permissions []string, createdBy string, expiresAt *time.Time) (*APIToken, error) {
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
	return &APIToken{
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

func (r *Repository) ListAPITokens(ctx context.Context) ([]APIToken, error) {
	rows, err := r.store.Query(ctx, `SELECT id, payload, last_used_at, created_at FROM iam_api_tokens`)
	if err != nil {
		return nil, errx.Internal("list api tokens", err)
	}
	defer func() { _ = rows.Close() }()

	out := []APIToken{}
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
		out = append(out, APIToken{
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
	if err := rows.Err(); err != nil {
		return nil, errx.Internal("iterate api tokens", err)
	}
	sort.Slice(out, func(i, j int) bool {
		if out[i].Level != out[j].Level {
			return out[i].Level < out[j].Level
		}
		return out[i].CreatedAt.After(out[j].CreatedAt)
	})
	return out, nil
}

func (r *Repository) GetAPITokenByID(ctx context.Context, id string) (*APIToken, error) {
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
	return &APIToken{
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

func (r *Repository) FindValidAPITokenByKey(ctx context.Context, apiKey string) (*APIToken, string, error) {
	cond, args := db.MatchIn("key_idx", r.secrets.BlindIndexes(user.IdxDomainAPIKey, apiKey))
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
	return &APIToken{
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
