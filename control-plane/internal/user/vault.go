package user

import (
	"crypto/rand"
	"encoding/binary"
	"encoding/json"
	"errors"
	"strings"
	"time"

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

func RoleFromRecord(id string, rec RoleRecord, createdAt, updatedAt time.Time) Role {
	perms := rec.Permissions
	if perms == nil {
		perms = []string{}
	}
	return Role{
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

func Shuffle[T any](items []T) {
	var buf [8]byte
	for i := len(items) - 1; i > 0; i-- {
		_, _ = rand.Read(buf[:])
		j := int(binary.LittleEndian.Uint64(buf[:]) % uint64(i+1))
		items[i], items[j] = items[j], items[i]
	}
}

func DefaultRoleRecords() []RoleRecord {
	return []RoleRecord{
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
}
