package auth

import (
	"crypto/rand"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/hex"
	"fmt"
	"os"
	"strings"
	"time"

	"golang.org/x/crypto/bcrypt"
)

const (
	SessionCookieName = "velda_session"
	ActorContextKey   = "velda_actor"
)

type Actor struct {
	ID                 string   `json:"id"`
	Username           string   `json:"username"`
	FirstName          string   `json:"first_name"`
	LastName           string   `json:"last_name"`
	Email              string   `json:"email"`
	Phone              string   `json:"phone"`
	Department         string   `json:"department"`
	Bio                string   `json:"bio"`
	HasAvatar          bool     `json:"has_avatar"`
	AvatarETag         string   `json:"avatar_etag,omitempty"`
	TOTPEnabled        bool     `json:"totp_enabled"`
	Role               string   `json:"role"`
	Permissions        []string `json:"permissions"`
	MustChangePassword bool     `json:"must_change_password"`
	AuthType           string   `json:"auth_type"`
}

func (a Actor) HasPermission(perm string) bool {
	if a.Role == "admin" || a.AuthType == "admin_token" {
		return true
	}
	return permissionsSatisfy(a.Permissions, perm)
}

func permissionsSatisfy(perms []string, want string) bool {
	aliases := legacyPermissionAliases[want]
	for _, p := range perms {
		if p == "*" || p == want {
			return true
		}
		for _, a := range aliases {
			if p == a {
				return true
			}
		}
	}
	return false
}

var legacyPermissionAliases = map[string][]string{
	"listeners:read":                  {"config:read"},
	"listeners:write":                 {"config:write"},
	"upstreams:read":                  {"config:read"},
	"upstreams:write":                 {"config:write"},
	"routes:read":                     {"config:read"},
	"routes:write":                    {"config:write"},
	"plugins:read":                    {"config:read"},
	"plugins:write":                   {"config:write"},
	"etp:read":                        {"config:read"},
	"etp:write":                       {"config:write"},
	"tls:read":                        {"config:read"},
	"tls:write":                       {"config:write"},
	"config:export":                   {"config:read"},
	"config:validate":                 {"config:read"},
	"config:import":                   {"config:write"},
	"changes:read":                    {"config:read"},
	"changes:commit":                  {"change:create"},
	"changes:pr:create":               {"change:create"},
	"changes:pr:comment":              {"config:read", "change:create", "change:review"},
	"changes:pr:review":               {"change:review"},
	"changes:pr:merge":                {"change:merge"},
	"releases:read":                   {"release:read"},
	"releases:rollback":               {"release:rollback"},
	"observability:metrics:read":      {"obs:read"},
	"observability:logs:read":         {"obs:read"},
	"observability:traces:read":       {"obs:read"},
	"observability:connections:read":  {"obs:read"},
	"observability:connections:write": {"obs:write"},
	"users:read":                      {"users:manage"},
	"users:create":                    {"users:write", "users:manage"},
	"users:update":                    {"users:write", "users:manage"},
	"users:delete":                    {"users:write", "users:manage"},
	"roles:read":                      {"roles:manage"},
	"roles:create":                    {"roles:write", "roles:manage"},
	"roles:update":                    {"roles:write", "roles:manage"},
	"roles:delete":                    {"roles:write", "roles:manage"},
	"tokens:create":                   {"tokens:write", "users:manage"},
	"tokens:delete":                   {"tokens:write", "users:manage"},
	"oidc:read":                       {"roles:manage", "users:manage"},
	"oidc:write":                      {"roles:manage", "users:manage"},
}

type User struct {
	ID                 string    `json:"id"`
	Username           string    `json:"username"`
	FirstName          string    `json:"first_name"`
	LastName           string    `json:"last_name"`
	Email              string    `json:"email"`
	Phone              string    `json:"phone"`
	Department         string    `json:"department"`
	Bio                string    `json:"bio"`
	HasAvatar          bool      `json:"has_avatar"`
	AvatarETag         string    `json:"avatar_etag,omitempty"`
	TOTPEnabled        bool      `json:"totp_enabled"`
	Role               string    `json:"role"`
	Roles              []string  `json:"roles"`
	Permissions        []string  `json:"permissions"`
	Enabled            bool      `json:"enabled"`
	MustChangePassword bool      `json:"must_change_password"`
	CreatedAt          time.Time `json:"created_at"`
	UpdatedAt          time.Time `json:"updated_at"`
}

type ProfileUpdate struct {
	FirstName  string `json:"first_name"`
	LastName   string `json:"last_name"`
	Email      string `json:"email"`
	Phone      string `json:"phone"`
	Department string `json:"department"`
	Bio        string `json:"bio"`
}

type SessionInfo struct {
	ID        string    `json:"id"`
	RemoteIP  string    `json:"remote_ip"`
	UserAgent string    `json:"user_agent"`
	Current   bool      `json:"current"`
	CreatedAt time.Time `json:"created_at"`
	ExpiresAt time.Time `json:"expires_at"`
}

type OIDCProvider struct {
	ID              string    `json:"id"`
	Slug            string    `json:"slug"`
	Name            string    `json:"name"`
	ProviderType    string    `json:"provider_type"`
	IssuerURL       string    `json:"issuer_url"`
	AuthURL         string    `json:"auth_url"`
	TokenURL        string    `json:"token_url"`
	UserInfoURL     string    `json:"userinfo_url"`
	ClientID        string    `json:"client_id"`
	HasClientSecret bool      `json:"has_client_secret"`
	Scopes          string    `json:"scopes"`
	Enabled         bool      `json:"enabled"`
	CreatedAt       time.Time `json:"created_at"`
	UpdatedAt       time.Time `json:"updated_at"`
}

type PublicOIDCProvider struct {
	ID           string `json:"id"`
	Slug         string `json:"slug"`
	Name         string `json:"name"`
	ProviderType string `json:"provider_type"`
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

type authFlow struct {
	TokenHash    string
	Kind         string
	UserID       string
	ProviderID   string
	CodeVerifier string
	ExpiresAt    time.Time
}

type Role struct {
	ID          string    `json:"id"`
	Name        string    `json:"name"`
	Description string    `json:"description"`
	IsSystem    bool      `json:"is_system"`
	Permissions []string  `json:"permissions"`
	CreatedAt   time.Time `json:"created_at"`
	UpdatedAt   time.Time `json:"updated_at"`
}

type APIToken struct {
	ID          string     `json:"id"`
	Name        string     `json:"name"`
	Role        string     `json:"role"`
	Permissions []string   `json:"permissions"`
	Prefix      string     `json:"prefix"`
	CreatedBy   string     `json:"created_by"`
	ExpiresAt   *time.Time `json:"expires_at,omitempty"`
	LastUsedAt  *time.Time `json:"last_used_at,omitempty"`
	CreatedAt   time.Time  `json:"created_at"`
}

type Options struct {
	SessionTTL            time.Duration
	CookieSecure          bool
	AdminToken            string
	SyncToken             string
	SecretKey             string
	DisableLoginRateLimit bool
}

var AllPermissions = []string{
	"listeners:read",
	"listeners:write",
	"upstreams:read",
	"upstreams:write",
	"routes:read",
	"routes:write",
	"plugins:read",
	"plugins:write",
	"etp:read",
	"etp:write",
	"tls:read",
	"tls:write",
	"config:export",
	"config:import",
	"config:validate",
	"changes:read",
	"changes:commit",
	"changes:pr:create",
	"changes:pr:comment",
	"changes:pr:review",
	"changes:pr:merge",
	"releases:read",
	"releases:rollback",
	"observability:metrics:read",
	"observability:logs:read",
	"observability:traces:read",
	"observability:connections:read",
	"observability:connections:write",
	"audit:read",
	"users:read",
	"users:create",
	"users:update",
	"users:delete",
	"roles:read",
	"roles:create",
	"roles:update",
	"roles:delete",
	"tokens:create",
	"tokens:delete",
	"oidc:read",
	"oidc:write",
}

var SystemRoleDescriptions = map[string]string{
	"admin":      "Full administrative access to all control plane resources",
	"operator":   "Manage gateway config, PR lifecycle, releases, observability, and audit logs",
	"editor":     "Edit gateway config, author commits/PRs, and read observability signals",
	"reviewer":   "Review PRs, inspect gateway config, audit logs, and observability signals",
	"viewer":     "Read-only access to gateway config, releases, and observability signals",
	"sync-agent": "Data Plane velda-sync snapshot pull (releases:read)",
}

var SystemRoles = map[string][]string{
	"admin": {"*"},
	"operator": {
		"listeners:read", "listeners:write",
		"upstreams:read", "upstreams:write",
		"routes:read", "routes:write",
		"plugins:read", "plugins:write",
		"etp:read", "etp:write",
		"tls:read", "tls:write",
		"config:export", "config:import", "config:validate",
		"changes:read", "changes:commit", "changes:pr:create", "changes:pr:comment", "changes:pr:review", "changes:pr:merge",
		"releases:read", "releases:rollback",
		"observability:metrics:read", "observability:logs:read", "observability:traces:read",
		"observability:connections:read", "observability:connections:write",
		"audit:read",
	},
	"editor": {
		"listeners:read", "listeners:write",
		"upstreams:read", "upstreams:write",
		"routes:read", "routes:write",
		"plugins:read", "plugins:write",
		"etp:read", "etp:write",
		"tls:read", "tls:write",
		"config:export", "config:import", "config:validate",
		"changes:read", "changes:commit", "changes:pr:create", "changes:pr:comment",
		"releases:read",
		"observability:metrics:read", "observability:logs:read", "observability:traces:read",
		"observability:connections:read",
	},
	"reviewer": {
		"listeners:read", "upstreams:read", "routes:read", "plugins:read", "etp:read", "tls:read",
		"config:export", "config:validate",
		"changes:read", "changes:pr:comment", "changes:pr:review",
		"releases:read",
		"observability:metrics:read", "observability:logs:read", "observability:traces:read",
		"observability:connections:read",
		"audit:read",
	},
	"viewer": {
		"listeners:read", "upstreams:read", "routes:read", "plugins:read", "etp:read", "tls:read",
		"config:export",
		"changes:read",
		"releases:read",
		"observability:metrics:read", "observability:logs:read", "observability:traces:read",
		"observability:connections:read",
	},
	"sync-agent": {"releases:read"},
}

func LoadStaticToken(inline, filePath string) (string, error) {
	if p := strings.TrimSpace(filePath); p != "" {
		raw, err := os.ReadFile(p)
		if err != nil {
			return "", fmt.Errorf("read token file %q: %w", p, err)
		}
		return strings.TrimSpace(string(raw)), nil
	}
	return strings.TrimSpace(inline), nil
}

func hashPassword(plain string) (string, error) {
	h, err := bcrypt.GenerateFromPassword([]byte(plain), bcrypt.DefaultCost)
	if err != nil {
		return "", err
	}
	return string(h), nil
}

func verifyPassword(hash, plain string) bool {
	return bcrypt.CompareHashAndPassword([]byte(hash), []byte(plain)) == nil
}

func newSessionToken() (plain string, tokenHash string, err error) {
	var buf [32]byte
	if _, err = rand.Read(buf[:]); err != nil {
		return "", "", err
	}
	plain = hex.EncodeToString(buf[:])
	sum := sha256.Sum256([]byte(plain))
	tokenHash = hex.EncodeToString(sum[:])
	return plain, tokenHash, nil
}

func hashSessionToken(plain string) string {
	sum := sha256.Sum256([]byte(plain))
	return hex.EncodeToString(sum[:])
}

func constantTimeEquals(a, b string) bool {
	if len(a) == 0 || len(a) != len(b) {
		return false
	}
	return subtle.ConstantTimeCompare([]byte(a), []byte(b)) == 1
}
