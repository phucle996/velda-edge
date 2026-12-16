package user

import (
	"context"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"time"

	"github.com/gin-gonic/gin"
	"golang.org/x/crypto/bcrypt"
)

const (
	SessionCookieName      = "velda_session"
	ActorContextKey        = "velda_actor"
	SessionExpiresInHeader = "X-Session-Expires-In"
	HeaderAPIKey           = "X-Velda-Api-Key"
	HeaderAPISecret        = "X-Velda-Api-Secret"
	DefaultSessionTTL      = 30 * time.Minute

	RootLevel     = 0
	MaxRoleLevel  = 1000
	UnrankedLevel = 1_000_000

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

type Invalidator interface {
	Invalidate(ctx context.Context, event string)
}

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
	RoleLevel          *int     `json:"-"`
	Permissions        []string `json:"permissions"`
	MustChangePassword bool     `json:"must_change_password"`
	AuthType           string   `json:"auth_type"`
}

func (a Actor) EffectiveLevel() int {
	if a.RoleLevel == nil {
		return UnrankedLevel
	}
	return *a.RoleLevel
}

func (a Actor) CanManageLevel(targetLevel int) bool {
	return targetLevel > a.EffectiveLevel()
}

func (a Actor) HasPermission(perm string) bool {
	for _, p := range a.Permissions {
		if p == perm {
			return true
		}
	}
	return false
}

func (a Actor) HasAllPermissions(perms []string) bool {
	for _, p := range perms {
		if !a.HasPermission(p) {
			return false
		}
	}
	return true
}

func (a Actor) IsAdmin() bool {
	if len(a.Permissions) < len(AllPermissions) {
		return false
	}
	for _, p := range AllPermissions {
		if !a.HasPermission(p) {
			return false
		}
	}
	return len(AllPermissions) > 0
}

func ActorFromContext(c *gin.Context) Actor {
	if raw, ok := c.Get(ActorContextKey); ok {
		if a, ok := raw.(Actor); ok {
			return a
		}
	}
	return Actor{}
}

func ActorFromUser(u *User) Actor {
	var lvl *int
	if u.RoleLevel != nil {
		v := *u.RoleLevel
		lvl = &v
	}
	return Actor{
		ID:                 u.ID,
		Username:           u.Username,
		FirstName:          u.FirstName,
		LastName:           u.LastName,
		Email:              u.Email,
		Phone:              u.Phone,
		Department:         u.Department,
		Bio:                u.Bio,
		HasAvatar:          u.HasAvatar,
		AvatarETag:         u.AvatarETag,
		TOTPEnabled:        u.TOTPEnabled,
		Role:               u.Role,
		RoleLevel:          lvl,
		Permissions:        u.Permissions,
		MustChangePassword: u.MustChangePassword,
		AuthType:           "session",
	}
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
	RoleLevel          *int      `json:"-"`
	Permissions        []string  `json:"permissions,omitempty"`
	Manageable         bool      `json:"manageable,omitempty"`
	Enabled            bool      `json:"enabled"`
	MustChangePassword bool      `json:"must_change_password"`
	CreatedAt          time.Time `json:"created_at"`
	UpdatedAt          time.Time `json:"updated_at"`
}

func (u User) EffectiveLevel() int {
	if u.RoleLevel == nil {
		return UnrankedLevel
	}
	return *u.RoleLevel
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

type Role struct {
	ID          string    `json:"id"`
	Name        string    `json:"name"`
	Description string    `json:"description"`
	Level       int       `json:"-"`
	IsSystem    bool      `json:"is_system"`
	Assignable  bool      `json:"assignable,omitempty"`
	Permissions []string  `json:"permissions,omitempty"`
	CreatedAt   time.Time `json:"created_at"`
	UpdatedAt   time.Time `json:"updated_at"`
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
	"containers:read",
	"containers:write",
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
	"releases:sync",
	"releases:rollback",
	"observability:metrics:read",
	"observability:logs:read",
	"observability:traces:read",
	"observability:connections:read",
	"observability:connections:write",
	"observability:alerts:read",
	"observability:alerts:write",
	"audit:read",
	"users:read",
	"users:create",
	"users:update",
	"users:delete",
	"roles:read",
	"roles:create",
	"roles:update",
	"roles:delete",
	"roles:assign",
	"tokens:create",
	"tokens:delete",
	"oidc:read",
	"oidc:write",
}

func IsKnownPermission(perm string) bool {
	for _, p := range AllPermissions {
		if p == perm {
			return true
		}
	}
	return false
}

func NewAPIKey() (string, error) {
	var buf [12]byte
	if _, err := rand.Read(buf[:]); err != nil {
		return "", err
	}
	return "vda_" + hex.EncodeToString(buf[:]), nil
}

func NewAPISecret() (plain string, secretHash string, err error) {
	raw, _, err := NewToken()
	if err != nil {
		return "", "", err
	}
	plain = "vda_" + raw
	return plain, HashToken(plain), nil
}

func HashPassword(plain string) (string, error) {
	h, err := bcrypt.GenerateFromPassword([]byte(plain), bcrypt.DefaultCost)
	if err != nil {
		return "", err
	}
	return string(h), nil
}

func VerifyPassword(hash, plain string) bool {
	return bcrypt.CompareHashAndPassword([]byte(hash), []byte(plain)) == nil
}

func NewToken() (plain string, tokenHash string, err error) {
	var buf [32]byte
	if _, err = rand.Read(buf[:]); err != nil {
		return "", "", err
	}
	plain = hex.EncodeToString(buf[:])
	sum := sha256.Sum256([]byte(plain))
	tokenHash = hex.EncodeToString(sum[:])
	return plain, tokenHash, nil
}

func HashToken(plain string) string {
	sum := sha256.Sum256([]byte(plain))
	return hex.EncodeToString(sum[:])
}
