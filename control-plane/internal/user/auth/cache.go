package auth

import (
	"strings"
	"sync"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/user"
)

const authCacheTTL = 60 * time.Second

type cachedSession struct {
	actor            user.Actor
	cachedUntil      time.Time
	sessionExpiresAt time.Time
}

type cachedToken struct {
	id             string
	name           string
	apiKey         string
	secretHash     string
	level          int
	permissions    []string
	cachedUntil    time.Time
	tokenExpiresAt *time.Time
}

type authCache struct {
	mu       sync.RWMutex
	sessions map[string]cachedSession
	tokens   map[string]cachedToken
}

func newAuthCache() *authCache {
	return &authCache{
		sessions: make(map[string]cachedSession),
		tokens:   make(map[string]cachedToken),
	}
}

func (c *authCache) getSession(tokenHash string, now time.Time) (user.Actor, time.Time, bool) {
	c.mu.RLock()
	entry, ok := c.sessions[tokenHash]
	c.mu.RUnlock()
	if !ok || !now.Before(entry.cachedUntil) || !now.Before(entry.sessionExpiresAt) {
		return user.Actor{}, time.Time{}, false
	}
	return entry.actor, entry.sessionExpiresAt, true
}

func (c *authCache) putSession(tokenHash string, actor user.Actor, sessionExpiresAt, now time.Time) {
	until := now.Add(authCacheTTL)
	if sessionExpiresAt.Before(until) {
		until = sessionExpiresAt
	}
	if !until.After(now) {
		return
	}
	c.mu.Lock()
	c.sessions[tokenHash] = cachedSession{
		actor:            actor,
		cachedUntil:      until,
		sessionExpiresAt: sessionExpiresAt,
	}
	c.mu.Unlock()
}

func (c *authCache) deleteSession(tokenHash string) {
	c.mu.Lock()
	delete(c.sessions, tokenHash)
	c.mu.Unlock()
}

func (c *authCache) deleteSessionsByUser(userID string) {
	c.mu.Lock()
	for hash, entry := range c.sessions {
		if entry.actor.ID == userID {
			delete(c.sessions, hash)
		}
	}
	c.mu.Unlock()
}

func (c *authCache) clearSessions() {
	c.mu.Lock()
	clear(c.sessions)
	c.mu.Unlock()
}

func (c *authCache) getToken(apiKey string, now time.Time) (cachedToken, bool) {
	c.mu.RLock()
	entry, ok := c.tokens[apiKey]
	c.mu.RUnlock()
	if !ok || !now.Before(entry.cachedUntil) {
		return cachedToken{}, false
	}
	if entry.tokenExpiresAt != nil && !now.Before(*entry.tokenExpiresAt) {
		return cachedToken{}, false
	}
	return entry, true
}

func (c *authCache) putToken(tok *user.APIToken, secretHash string, now time.Time) {
	until := now.Add(authCacheTTL)
	if tok.ExpiresAt != nil && tok.ExpiresAt.Before(until) {
		until = *tok.ExpiresAt
	}
	if !until.After(now) {
		return
	}
	perms := make([]string, len(tok.Permissions))
	copy(perms, tok.Permissions)
	c.mu.Lock()
	c.tokens[tok.APIKey] = cachedToken{
		id:             tok.ID,
		name:           tok.Name,
		apiKey:         tok.APIKey,
		secretHash:     secretHash,
		level:          tok.Level,
		permissions:    perms,
		cachedUntil:    until,
		tokenExpiresAt: tok.ExpiresAt,
	}
	c.mu.Unlock()
}

func (c *authCache) deleteToken(apiKey string) {
	c.mu.Lock()
	delete(c.tokens, apiKey)
	c.mu.Unlock()
}

func (c *authCache) clearTokens() {
	c.mu.Lock()
	clear(c.tokens)
	c.mu.Unlock()
}

func (c *authCache) applyInvalidation(event string) {
	switch {
	case strings.HasPrefix(event, "session:"):
		c.deleteSession(strings.TrimPrefix(event, "session:"))
	case strings.HasPrefix(event, "user:"):
		c.deleteSessionsByUser(strings.TrimPrefix(event, "user:"))
	case strings.HasPrefix(event, "role:"):
		c.clearSessions()
	case strings.HasPrefix(event, "token:"):
		key := strings.TrimPrefix(event, "token:")
		if key == "" || key == "*" {
			c.clearTokens()
		} else {
			c.deleteToken(key)
		}
	default:
		c.clearSessions()
		c.clearTokens()
	}
}
