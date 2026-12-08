package user

import (
	"context"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"strings"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"golang.org/x/crypto/bcrypt"
)

const (
	SessionCookieName      = "velda_session"
	ActorContextKey        = "velda_actor"
	SessionExpiresInHeader = "X-Session-Expires-In"
	DefaultSessionTTL      = 30 * time.Minute
	maxBodyBytes           = 4 << 20
)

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
	Permissions        []string `json:"permissions"`
	MustChangePassword bool     `json:"must_change_password"`
	AuthType           string   `json:"auth_type"`
}

func (a Actor) HasPermission(perm string) bool {
	if a.Role == "admin" {
		return true
	}
	for _, p := range a.Permissions {
		if p == "*" || p == perm {
			return true
		}
	}
	return false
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

type AuthFlow struct {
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

func DecodeJSON(c *gin.Context, dst any) error {
	raw, err := io.ReadAll(io.LimitReader(c.Request.Body, maxBodyBytes+1))
	if err != nil {
		return errx.Validation("invalid_body", "failed to read request body")
	}
	if len(raw) > maxBodyBytes {
		return errx.Validation("body_too_large", "request body exceeds 4 MiB limit")
	}
	dec := json.NewDecoder(strings.NewReader(string(raw)))
	dec.DisallowUnknownFields()
	if err := dec.Decode(dst); err != nil {
		return errx.Validation("invalid_json", fmt.Sprintf("invalid JSON payload: %v", err))
	}
	if err := dec.Decode(&struct{}{}); err != io.EOF {
		return errx.Validation("invalid_json", "unexpected trailing tokens in JSON payload")
	}
	return nil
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
