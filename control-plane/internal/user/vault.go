package user

import (
	"context"
	"crypto/rand"
	"database/sql"
	"encoding/binary"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
)

const (
	TableRoles          = "iam_roles"
	TableUsers          = "iam_users"
	TableUsersAvatar    = "iam_users_avatar"
	TableAPITokens      = "iam_api_tokens"
	TableOIDCProviders  = "iam_oidc_providers"
	TableSessions       = "iam_sessions"
	TableUserIdentities = "iam_user_identities"

	IdxDomainRole     = "role"
	IdxDomainUser     = "user"
	IdxDomainAPIKey   = "apikey"
	IdxDomainOIDCSlug = "oidc_slug"
	IdxDomainOIDCSub  = "oidc_sub"
)

type RoleRecord struct {
	Name        string   `json:"n"`
	Description string   `json:"d,omitempty"`
	Level       int      `json:"l"`
	IsSystem    bool     `json:"s,omitempty"`
	Permissions []string `json:"p,omitempty"`
}

type UserRecord struct {
	Username           string   `json:"u"`
	PasswordHash       string   `json:"ph"`
	RoleID             string   `json:"rid,omitempty"`
	Enabled            bool     `json:"en"`
	MustChangePassword bool     `json:"mc,omitempty"`
	FirstName          string   `json:"fn,omitempty"`
	LastName           string   `json:"ln,omitempty"`
	Email              string   `json:"em,omitempty"`
	Phone              string   `json:"mo,omitempty"`
	Department         string   `json:"dp,omitempty"`
	Bio                string   `json:"bi,omitempty"`
	AvatarMime         string   `json:"am,omitempty"`
	AvatarETag         string   `json:"ae,omitempty"`
	TOTPSecret         string   `json:"ts,omitempty"`
	TOTPEnabled        bool     `json:"te,omitempty"`
	TOTPRecoveryHashes []string `json:"tr,omitempty"`
}

type APITokenRecord struct {
	Name        string     `json:"n"`
	APIKey      string     `json:"k"`
	SecretHash  string     `json:"sh"`
	Level       int        `json:"l"`
	Permissions []string   `json:"p,omitempty"`
	CreatedBy   string     `json:"cb,omitempty"`
	ExpiresAt   *time.Time `json:"ex,omitempty"`
}

type OIDCProviderRecord struct {
	Slug         string `json:"s"`
	Name         string `json:"n"`
	ProviderType string `json:"pt"`
	IssuerURL    string `json:"iu,omitempty"`
	AuthURL      string `json:"au,omitempty"`
	TokenURL     string `json:"tu,omitempty"`
	UserInfoURL  string `json:"uu,omitempty"`
	ClientID     string `json:"ci"`
	ClientSecret string `json:"cs,omitempty"`
	Scopes       string `json:"sc,omitempty"`
	Enabled      bool   `json:"en"`
}

type SessionRecord struct {
	RemoteIP  string `json:"ip,omitempty"`
	UserAgent string `json:"ua,omitempty"`
}

type UserIdentityRecord struct {
	Subject       string `json:"sub"`
	ExternalEmail string `json:"em,omitempty"`
	ExternalName  string `json:"nm,omitempty"`
}

func AAD(table, id string) []byte {
	return []byte(table + ":" + id)
}

func SealRecord[T any](box *secretbox.Box, table, id string, rec T) ([]byte, error) {
	if box == nil || !box.Enabled() {
		return nil, errors.New("VELDA_CP_SECRET_KEY is required")
	}
	raw, err := json.Marshal(rec)
	if err != nil {
		return nil, err
	}
	return box.SealBlob(raw, AAD(table, id))
}

func OpenRecord[T any](box *secretbox.Box, table, id string, blob []byte) (T, error) {
	var rec T
	if box == nil || !box.Enabled() {
		return rec, errors.New("VELDA_CP_SECRET_KEY is required")
	}
	plain, err := box.OpenBlob(blob, AAD(table, id))
	if err != nil {
		return rec, err
	}
	if err := json.Unmarshal(plain, &rec); err != nil {
		return rec, err
	}
	return rec, nil
}

func MatchIndexSQL(col string, indexes []string) (string, []any) {
	if len(indexes) == 0 {
		return "1 = 0", nil
	}
	if len(indexes) == 1 {
		return col + " = ?", []any{indexes[0]}
	}
	qs := make([]string, len(indexes))
	args := make([]any, len(indexes))
	for i, idx := range indexes {
		qs[i] = "?"
		args[i] = idx
	}
	return col + " IN (" + strings.Join(qs, ",") + ")", args
}

func BuildUserFromRecord(id string, rec UserRecord, createdAt, updatedAt time.Time, ro *Role) User {
	u := User{
		ID:                 id,
		Username:           rec.Username,
		FirstName:          rec.FirstName,
		LastName:           rec.LastName,
		Email:              rec.Email,
		Phone:              rec.Phone,
		Department:         rec.Department,
		Bio:                rec.Bio,
		HasAvatar:          rec.AvatarETag != "",
		AvatarETag:         rec.AvatarETag,
		TOTPEnabled:        rec.TOTPEnabled,
		Roles:              []string{},
		Permissions:        []string{},
		Enabled:            rec.Enabled,
		MustChangePassword: rec.MustChangePassword,
		CreatedAt:          createdAt,
		UpdatedAt:          updatedAt,
	}
	if ro != nil {
		lvl := ro.Level
		u.Role = ro.Name
		u.RoleLevel = &lvl
		u.Roles = []string{ro.Name}
		if len(ro.Permissions) > 0 {
			u.Permissions = append([]string(nil), ro.Permissions...)
		}
	}
	return u
}

func LoadRoleByID(ctx context.Context, store *db.Store, box *secretbox.Box, roleID string) (*Role, error) {
	if roleID == "" {
		return nil, nil
	}
	var payload []byte
	var createdAt, updatedAt time.Time
	err := store.QueryRow(ctx, `
		SELECT payload, created_at, updated_at FROM iam_roles WHERE id = ?
	`, roleID).Scan(&payload, db.ScanTime(&createdAt), db.ScanTime(&updatedAt))
	if errors.Is(err, sql.ErrNoRows) {
		return nil, nil
	}
	if err != nil {
		return nil, errx.Internal("load role", err)
	}
	rec, err := OpenRecord[RoleRecord](box, TableRoles, roleID, payload)
	if err != nil {
		return nil, errx.Internal("decrypt role", err)
	}
	perms := rec.Permissions
	if perms == nil {
		perms = []string{}
	}
	return &Role{
		ID:          roleID,
		Name:        rec.Name,
		Description: rec.Description,
		Level:       rec.Level,
		IsSystem:    rec.IsSystem,
		Permissions: perms,
		CreatedAt:   createdAt,
		UpdatedAt:   updatedAt,
	}, nil
}

func LoadAllRoles(ctx context.Context, store *db.Store, box *secretbox.Box) (map[string]*Role, error) {
	rows, err := store.Query(ctx, `SELECT id, payload, created_at, updated_at FROM iam_roles`)
	if err != nil {
		return nil, errx.Internal("list roles", err)
	}
	defer func() { _ = rows.Close() }()

	out := make(map[string]*Role)
	for rows.Next() {
		var id string
		var payload []byte
		var createdAt, updatedAt time.Time
		if err := rows.Scan(&id, &payload, db.ScanTime(&createdAt), db.ScanTime(&updatedAt)); err != nil {
			return nil, errx.Internal("scan role", err)
		}
		rec, err := OpenRecord[RoleRecord](box, TableRoles, id, payload)
		if err != nil {
			return nil, errx.Internal("decrypt role", err)
		}
		perms := rec.Permissions
		if perms == nil {
			perms = []string{}
		}
		out[id] = &Role{
			ID:          id,
			Name:        rec.Name,
			Description: rec.Description,
			Level:       rec.Level,
			IsSystem:    rec.IsSystem,
			Permissions: perms,
			CreatedAt:   createdAt,
			UpdatedAt:   updatedAt,
		}
	}
	return out, nil
}

func cryptoShuffle[T any](items []T) {
	var buf [8]byte
	for i := len(items) - 1; i > 0; i-- {
		_, _ = rand.Read(buf[:])
		j := int(binary.LittleEndian.Uint64(buf[:]) % uint64(i+1))
		items[i], items[j] = items[j], items[i]
	}
}

func SeedDefaultRoles(ctx context.Context, store *db.Store, box *secretbox.Box) error {
	if box == nil || !box.Enabled() {
		return errors.New("VELDA_CP_SECRET_KEY is required")
	}
	var count int64
	if err := store.QueryRow(ctx, `SELECT COUNT(*) FROM iam_roles`).Scan(&count); err != nil {
		return fmt.Errorf("count iam_roles: %w", err)
	}
	if count > 0 {
		return nil
	}

	defaults := []RoleRecord{
		{
			Name:        "admin",
			Description: "Full administrative access to all control plane resources",
			Level:       RootLevel,
			IsSystem:    true,
			Permissions: append([]string(nil), AllPermissions...),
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
				"listeners:read", "upstreams:read", "routes:read", "plugins:read", "etp:read", "tls:read",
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
				"listeners:read", "upstreams:read", "routes:read", "plugins:read", "etp:read", "tls:read",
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

	cryptoShuffle(defaults)
	tx, err := store.Begin(ctx)
	if err != nil {
		return fmt.Errorf("begin seed iam_roles: %w", err)
	}
	defer func() { _ = tx.Rollback() }()

	for _, rec := range defaults {
		id := errx.NewUUIDv7()
		blob, err := SealRecord(box, TableRoles, id, rec)
		if err != nil {
			return fmt.Errorf("seal default role %q: %w", rec.Name, err)
		}
		nameIdx := box.BlindIndex(IdxDomainRole, rec.Name)
		if _, err := tx.Exec(ctx, `
			INSERT INTO iam_roles (id, name_idx, payload)
			VALUES (?, ?, ?)
			ON CONFLICT (name_idx) DO NOTHING
		`, id, nameIdx, blob); err != nil {
			return fmt.Errorf("insert default role %q: %w", rec.Name, err)
		}
	}
	return tx.Commit()
}

type RekeyIAMStats struct {
	Roles          int
	Users          int
	APITokens      int
	OIDCProviders  int
	Sessions       int
	UserIdentities int
}

func RekeyIAM(ctx context.Context, tx *db.Tx, box *secretbox.Box) (RekeyIAMStats, error) {
	var stats RekeyIAMStats
	if box == nil || !box.Enabled() {
		return stats, errors.New("VELDA_CP_SECRET_KEY is required")
	}

	type idBlob struct {
		id         string
		idx        string
		extraID    string
		payload    []byte
		avatarBlob []byte
	}

	var roleRows []idBlob
	if rows, err := tx.Query(ctx, `SELECT id, name_idx, payload FROM iam_roles`); err != nil {
		return stats, err
	} else {
		for rows.Next() {
			var r idBlob
			if err := rows.Scan(&r.id, &r.idx, &r.payload); err != nil {
				_ = rows.Close()
				return stats, err
			}
			roleRows = append(roleRows, r)
		}
		_ = rows.Close()
	}
	for _, r := range roleRows {
		rec, err := OpenRecord[RoleRecord](box, TableRoles, r.id, r.payload)
		if err != nil {
			return stats, fmt.Errorf("open iam_roles %s: %w", r.id, err)
		}
		nextBlob, blobChanged, err := box.ReSealBlob(r.payload, AAD(TableRoles, r.id))
		if err != nil {
			return stats, fmt.Errorf("reseal iam_roles %s: %w", r.id, err)
		}
		nextIdx := box.BlindIndex(IdxDomainRole, rec.Name)
		if blobChanged || nextIdx != r.idx {
			if _, err := tx.Exec(ctx, `UPDATE iam_roles SET name_idx = ?, payload = ? WHERE id = ?`, nextIdx, nextBlob, r.id); err != nil {
				return stats, err
			}
			stats.Roles++
		}
	}

	var userRows []idBlob
	if rows, err := tx.Query(ctx, `SELECT id, username_idx, payload, avatar_payload FROM iam_users`); err != nil {
		return stats, err
	} else {
		for rows.Next() {
			var r idBlob
			if err := rows.Scan(&r.id, &r.idx, &r.payload, &r.avatarBlob); err != nil {
				_ = rows.Close()
				return stats, err
			}
			userRows = append(userRows, r)
		}
		_ = rows.Close()
	}
	for _, r := range userRows {
		rec, err := OpenRecord[UserRecord](box, TableUsers, r.id, r.payload)
		if err != nil {
			return stats, fmt.Errorf("open iam_users %s: %w", r.id, err)
		}
		nextBlob, blobChanged, err := box.ReSealBlob(r.payload, AAD(TableUsers, r.id))
		if err != nil {
			return stats, fmt.Errorf("reseal iam_users %s: %w", r.id, err)
		}
		nextAvatar := r.avatarBlob
		avatarChanged := false
		if len(r.avatarBlob) > 0 {
			nextAvatar, avatarChanged, err = box.ReSealBlob(r.avatarBlob, AAD(TableUsersAvatar, r.id))
			if err != nil {
				return stats, fmt.Errorf("reseal iam_users avatar %s: %w", r.id, err)
			}
		}
		nextIdx := box.BlindIndex(IdxDomainUser, rec.Username)
		if blobChanged || avatarChanged || nextIdx != r.idx {
			if _, err := tx.Exec(ctx, `UPDATE iam_users SET username_idx = ?, payload = ?, avatar_payload = ? WHERE id = ?`, nextIdx, nextBlob, nextAvatar, r.id); err != nil {
				return stats, err
			}
			stats.Users++
		}
	}

	var tokenRows []idBlob
	if rows, err := tx.Query(ctx, `SELECT id, key_idx, payload FROM iam_api_tokens`); err != nil {
		return stats, err
	} else {
		for rows.Next() {
			var r idBlob
			if err := rows.Scan(&r.id, &r.idx, &r.payload); err != nil {
				_ = rows.Close()
				return stats, err
			}
			tokenRows = append(tokenRows, r)
		}
		_ = rows.Close()
	}
	for _, r := range tokenRows {
		rec, err := OpenRecord[APITokenRecord](box, TableAPITokens, r.id, r.payload)
		if err != nil {
			return stats, fmt.Errorf("open iam_api_tokens %s: %w", r.id, err)
		}
		nextBlob, blobChanged, err := box.ReSealBlob(r.payload, AAD(TableAPITokens, r.id))
		if err != nil {
			return stats, fmt.Errorf("reseal iam_api_tokens %s: %w", r.id, err)
		}
		nextIdx := box.BlindIndex(IdxDomainAPIKey, rec.APIKey)
		if blobChanged || nextIdx != r.idx {
			if _, err := tx.Exec(ctx, `UPDATE iam_api_tokens SET key_idx = ?, payload = ? WHERE id = ?`, nextIdx, nextBlob, r.id); err != nil {
				return stats, err
			}
			stats.APITokens++
		}
	}

	var oidcRows []idBlob
	if rows, err := tx.Query(ctx, `SELECT id, slug_idx, payload FROM iam_oidc_providers`); err != nil {
		return stats, err
	} else {
		for rows.Next() {
			var r idBlob
			if err := rows.Scan(&r.id, &r.idx, &r.payload); err != nil {
				_ = rows.Close()
				return stats, err
			}
			oidcRows = append(oidcRows, r)
		}
		_ = rows.Close()
	}
	for _, r := range oidcRows {
		rec, err := OpenRecord[OIDCProviderRecord](box, TableOIDCProviders, r.id, r.payload)
		if err != nil {
			return stats, fmt.Errorf("open iam_oidc_providers %s: %w", r.id, err)
		}
		nextBlob, blobChanged, err := box.ReSealBlob(r.payload, AAD(TableOIDCProviders, r.id))
		if err != nil {
			return stats, fmt.Errorf("reseal iam_oidc_providers %s: %w", r.id, err)
		}
		nextIdx := box.BlindIndex(IdxDomainOIDCSlug, rec.Slug)
		if blobChanged || nextIdx != r.idx {
			if _, err := tx.Exec(ctx, `UPDATE iam_oidc_providers SET slug_idx = ?, payload = ? WHERE id = ?`, nextIdx, nextBlob, r.id); err != nil {
				return stats, err
			}
			stats.OIDCProviders++
		}
	}

	var sessRows []idBlob
	if rows, err := tx.Query(ctx, `SELECT id, token_hash, payload FROM iam_sessions`); err != nil {
		return stats, err
	} else {
		for rows.Next() {
			var r idBlob
			if err := rows.Scan(&r.id, &r.idx, &r.payload); err != nil {
				_ = rows.Close()
				return stats, err
			}
			sessRows = append(sessRows, r)
		}
		_ = rows.Close()
	}
	for _, r := range sessRows {
		nextBlob, blobChanged, err := box.ReSealBlob(r.payload, AAD(TableSessions, r.id))
		if err != nil {
			return stats, fmt.Errorf("reseal iam_sessions %s: %w", r.id, err)
		}
		if blobChanged {
			if _, err := tx.Exec(ctx, `UPDATE iam_sessions SET payload = ? WHERE token_hash = ?`, nextBlob, r.idx); err != nil {
				return stats, err
			}
			stats.Sessions++
		}
	}

	var identRows []idBlob
	if rows, err := tx.Query(ctx, `SELECT id, provider_id, subject_idx, payload FROM iam_user_identities`); err != nil {
		return stats, err
	} else {
		for rows.Next() {
			var r idBlob
			if err := rows.Scan(&r.id, &r.extraID, &r.idx, &r.payload); err != nil {
				_ = rows.Close()
				return stats, err
			}
			identRows = append(identRows, r)
		}
		_ = rows.Close()
	}
	for _, r := range identRows {
		rec, err := OpenRecord[UserIdentityRecord](box, TableUserIdentities, r.id, r.payload)
		if err != nil {
			return stats, fmt.Errorf("open iam_user_identities %s: %w", r.id, err)
		}
		nextBlob, blobChanged, err := box.ReSealBlob(r.payload, AAD(TableUserIdentities, r.id))
		if err != nil {
			return stats, fmt.Errorf("reseal iam_user_identities %s: %w", r.id, err)
		}
		nextIdx := box.BlindIndex(IdxDomainOIDCSub, r.extraID+":"+rec.Subject)
		if blobChanged || nextIdx != r.idx {
			if _, err := tx.Exec(ctx, `UPDATE iam_user_identities SET subject_idx = ?, payload = ? WHERE id = ?`, nextIdx, nextBlob, r.id); err != nil {
				return stats, err
			}
			stats.UserIdentities++
		}
	}

	return stats, nil
}
