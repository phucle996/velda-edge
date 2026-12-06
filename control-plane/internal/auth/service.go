package auth

import (
	"context"
	"log"
	"strings"
	"sync"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/httpx"
)

type Service struct {
	repo *Repository
	opts Options
}

func NewService(repo *Repository, opts Options) *Service {
	if opts.SessionTTL <= 0 {
		opts.SessionTTL = 24 * time.Hour
	}
	return &Service{repo: repo, opts: opts}
}

func (s *Service) Bootstrap(ctx context.Context, defaultUser, defaultPassword string) error {
	if err := s.repo.EnsureSystemRoles(ctx); err != nil {
		return err
	}
	count, err := s.repo.CountUsers(ctx)
	if err != nil {
		return err
	}
	if count > 0 {
		return nil
	}
	user := strings.TrimSpace(defaultUser)
	if user == "" {
		user = "admin"
	}
	pass := defaultPassword
	mustChange := false
	if pass == "" {
		pass = "velda-admin"
		mustChange = true
		log.Printf("[Auth] bootstrapped default admin user=%q (must change password on first login)", user)
	}
	hash, err := hashPassword(pass)
	if err != nil {
		return err
	}
	_, err = s.repo.CreateUser(ctx, httpx.NewID("usr"), user, hash, "admin", mustChange)
	return err
}

func (s *Service) AuthenticateAdmin(c *gin.Context) (*Actor, error) {
	if tok := extractBearerToken(c); tok != "" {
		if s.opts.AdminToken != "" && constantTimeEquals(tok, s.opts.AdminToken) {
			return &Actor{
				ID:          "admin-token",
				Username:    "admin-token",
				Role:        "admin",
				Permissions: []string{"*"},
				AuthType:    "admin_token",
			}, nil
		}
		if s.repo != nil {
			if apiTok, err := s.repo.FindValidAPIToken(c.Request.Context(), hashSessionToken(tok), "admin"); err == nil && apiTok != nil {
				return &Actor{
					ID:          apiTok.ID,
					Username:    "token:" + apiTok.Name,
					Role:        "admin",
					Permissions: []string{"*"},
					AuthType:    "admin_token",
				}, nil
			}
		}
	}

	cookie, err := c.Cookie(SessionCookieName)
	if err != nil || strings.TrimSpace(cookie) == "" {
		return nil, httpx.Unauthorized("unauthorized", "authentication required")
	}
	u, err := s.repo.GetSessionUser(c.Request.Context(), hashSessionToken(cookie))
	if err != nil {
		return nil, err
	}
	if u == nil {
		return nil, httpx.Unauthorized("session_expired", "session is invalid or expired")
	}
	return &Actor{
		ID:                 u.ID,
		Username:           u.Username,
		Role:               u.Role,
		Permissions:        u.Permissions,
		MustChangePassword: u.MustChangePassword,
		AuthType:           "session",
	}, nil
}

func (s *Service) AdminMiddleware() gin.HandlerFunc {
	return func(c *gin.Context) {
		actor, err := s.AuthenticateAdmin(c)
		if err != nil {
			httpx.WriteError(c, err)
			c.Abort()
			return
		}
		if actor.MustChangePassword && !isPasswordChangeAllowedPath(c.Request.URL.Path) {
			httpx.WriteError(c, httpx.Forbidden("password_change_required", "must change initial password before accessing API"))
			c.Abort()
			return
		}
		c.Set(ActorContextKey, *actor)
		c.Next()
	}
}

func (s *Service) SyncMiddleware() gin.HandlerFunc {
	return func(c *gin.Context) {
		tok := extractBearerToken(c)
		if tok == "" {
			tok = strings.TrimSpace(c.GetHeader("X-Velda-Sync-Token"))
		}
		if s.opts.SyncToken != "" && constantTimeEquals(tok, s.opts.SyncToken) {
			c.Set(ActorContextKey, Actor{ID: "sync-client", Username: "sync-client", Role: "sync", AuthType: "sync_token"})
			c.Next()
			return
		}
		if tok != "" && s.repo != nil {
			if apiTok, err := s.repo.FindValidAPIToken(c.Request.Context(), hashSessionToken(tok), "sync"); err == nil && apiTok != nil {
				c.Set(ActorContextKey, Actor{ID: apiTok.ID, Username: "sync:" + apiTok.Name, Role: "sync", AuthType: "sync_token"})
				c.Next()
				return
			}
		}
		if s.opts.SyncToken == "" {
			c.Set(ActorContextKey, Actor{ID: "sync-client", Username: "sync-client", Role: "sync", AuthType: "sync_token"})
			c.Next()
			return
		}
		httpx.WriteError(c, httpx.Unauthorized("invalid_sync_token", "valid sync bearer token is required"))
		c.Abort()
	}
}

func (s *Service) RequirePermissions(perms ...string) gin.HandlerFunc {
	return func(c *gin.Context) {
		actor := ActorFromContext(c)
		for _, p := range perms {
			if !actor.HasPermission(p) {
				httpx.WriteError(c, httpx.Forbidden("forbidden", "missing required permission: "+p))
				c.Abort()
				return
			}
		}
		c.Next()
	}
}

func ActorFromContext(c *gin.Context) Actor {
	if raw, ok := c.Get(ActorContextKey); ok {
		if a, ok := raw.(Actor); ok {
			return a
		}
	}
	return Actor{}
}

func extractBearerToken(c *gin.Context) string {
	authz := strings.TrimSpace(c.GetHeader("Authorization"))
	if len(authz) > 7 && strings.EqualFold(authz[:7], "Bearer ") {
		return strings.TrimSpace(authz[7:])
	}
	return ""
}

func isPasswordChangeAllowedPath(path string) bool {
	return path == "/api/v1/auth/me" || path == "/api/v1/auth/logout" || path == "/api/v1/auth/change-password"
}

type LoginRateLimiter struct {
	mu       sync.Mutex
	attempts map[string][]time.Time
	limit    int
	window   time.Duration
	stopCh   chan struct{}
}

func NewLoginRateLimiter(limit int, window time.Duration) *LoginRateLimiter {
	rl := &LoginRateLimiter{
		attempts: make(map[string][]time.Time),
		limit:    limit,
		window:   window,
		stopCh:   make(chan struct{}),
	}
	go func() {
		ticker := time.NewTicker(window)
		defer ticker.Stop()
		for {
			select {
			case <-ticker.C:
				rl.prune()
			case <-rl.stopCh:
				return
			}
		}
	}()
	return rl
}

func (rl *LoginRateLimiter) Stop() {
	close(rl.stopCh)
}

func (rl *LoginRateLimiter) Middleware() gin.HandlerFunc {
	return func(c *gin.Context) {
		ip := c.ClientIP()
		now := time.Now()
		cutoff := now.Add(-rl.window)

		rl.mu.Lock()
		list := rl.attempts[ip]
		kept := list[:0]
		for _, t := range list {
			if t.After(cutoff) {
				kept = append(kept, t)
			}
		}
		if len(kept) >= rl.limit {
			rl.attempts[ip] = kept
			rl.mu.Unlock()
			httpx.WriteError(c, httpx.TooManyRequests("too_many_login_attempts", "too many login attempts, try again later"))
			c.Abort()
			return
		}
		rl.attempts[ip] = append(kept, now)
		rl.mu.Unlock()
		c.Next()
	}
}

func (rl *LoginRateLimiter) prune() {
	cutoff := time.Now().Add(-rl.window)
	rl.mu.Lock()
	defer rl.mu.Unlock()
	for ip, list := range rl.attempts {
		kept := list[:0]
		for _, t := range list {
			if t.After(cutoff) {
				kept = append(kept, t)
			}
		}
		if len(kept) == 0 {
			delete(rl.attempts, ip)
		} else {
			rl.attempts[ip] = kept
		}
	}
}
