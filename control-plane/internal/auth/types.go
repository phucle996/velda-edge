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
	Role               string   `json:"role"`
	Permissions        []string `json:"permissions"`
	MustChangePassword bool     `json:"must_change_password"`
	AuthType           string   `json:"auth_type"` // "session", "admin_token", "sync_token"
}

func (a Actor) HasPermission(perm string) bool {
	if a.Role == "admin" || a.AuthType == "admin_token" {
		return true
	}
	for _, p := range a.Permissions {
		if p == "*" || p == perm {
			return true
		}
	}
	return false
}

type User struct {
	ID                 string    `json:"id"`
	Username           string    `json:"username"`
	Role               string    `json:"role"`
	Roles              []string  `json:"roles"`
	Permissions        []string  `json:"permissions"`
	Enabled            bool      `json:"enabled"`
	MustChangePassword bool      `json:"must_change_password"`
	CreatedAt          time.Time `json:"created_at"`
	UpdatedAt          time.Time `json:"updated_at"`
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
	ID         string     `json:"id"`
	Name       string     `json:"name"`
	Scope      string     `json:"scope"` // "admin" or "sync"
	Prefix     string     `json:"prefix"`
	CreatedBy  string     `json:"created_by"`
	ExpiresAt  *time.Time `json:"expires_at,omitempty"`
	LastUsedAt *time.Time `json:"last_used_at,omitempty"`
	CreatedAt  time.Time  `json:"created_at"`
}

type Options struct {
	SessionTTL            time.Duration
	CookieSecure          bool
	AdminToken            string
	SyncToken             string
	DisableLoginRateLimit bool
}

var AllPermissions = []string{
	"config:read",
	"config:write",
	"change:create",
	"change:review",
	"change:merge",
	"release:read",
	"release:rollback",
	"obs:read",
	"obs:write",
	"audit:read",
	"users:manage",
	"roles:manage",
}

var SystemRoles = map[string][]string{
	"admin":    {"*"},
	"operator": {"config:read", "config:write", "change:create", "change:review", "change:merge", "release:read", "release:rollback", "obs:read", "obs:write", "audit:read"},
	"editor":   {"config:read", "config:write", "change:create", "release:read", "obs:read"},
	"reviewer": {"config:read", "change:review", "release:read", "obs:read", "audit:read"},
	"viewer":   {"config:read", "release:read", "obs:read"},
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
