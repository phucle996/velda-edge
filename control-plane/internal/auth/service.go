package auth

import (
	"context"
	"log"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/jackc/pgx/v5"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
)

type Service struct {
	repo    *Repository
	opts    Options
	cache   *authCache
	loginRL *LoginRateLimiter
	secrets *secretbox.Box
}

func NewService(repo *Repository, opts Options) *Service {
	if opts.SessionTTL <= 0 {
		opts.SessionTTL = DefaultSessionTTL
	}
	box := opts.Secrets
	if box == nil {
		box = secretbox.New("")
	}
	svc := &Service{
		repo:    repo,
		opts:    opts,
		cache:   newAuthCache(),
		secrets: box,
	}
	if !opts.DisableLoginRateLimit {
		svc.loginRL = NewLoginRateLimiter(10, time.Minute)
	}
	return svc
}

func (s *Service) Close() {
	if s.loginRL != nil {
		s.loginRL.Stop()
	}
}

func (s *Service) StartInvalidationListener(ctx context.Context) {
	if s.repo == nil || !s.repo.store.IsPostgres() {
		return
	}
	go func() {
		for {
			if ctx.Err() != nil {
				return
			}
			if err := s.listenLoop(ctx); err != nil && ctx.Err() == nil {
				log.Printf("[Auth] PG LISTEN error (reconnecting in 2s): %v", err)
				select {
				case <-time.After(2 * time.Second):
				case <-ctx.Done():
					return
				}
			}
		}
	}()
}

func (s *Service) listenLoop(ctx context.Context) error {
	conn, err := pgx.Connect(ctx, s.repo.store.DSN)
	if err != nil {
		return err
	}
	defer func() { _ = conn.Close(context.Background()) }()

	if _, err := conn.Exec(ctx, "LISTEN "+db.AuthNotifyChannel); err != nil {
		return err
	}
	s.cache.clearSessions()
	s.cache.clearTokens()

	for {
		n, err := conn.WaitForNotification(ctx)
		if err != nil {
			return err
		}
		s.cache.applyInvalidation(n.Payload)
	}
}

func (s *Service) invalidate(ctx context.Context, event string) {
	s.cache.applyInvalidation(event)
	if s.repo != nil && s.repo.store.IsPostgres() {
		_, _ = s.repo.store.Exec(ctx, "SELECT pg_notify(?, ?)", db.AuthNotifyChannel, event)
	}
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
	_, err = s.repo.CreateUser(ctx, errx.NewID("usr"), user, hash, "admin", mustChange)
	return err
}

func (s *Service) AuthenticateAdmin(c *gin.Context) (*Actor, error) {
	now := time.Now()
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
			hash := hashSessionToken(tok)
			if cached, ok := s.cache.getToken(hash, now); ok {
				return &Actor{
					ID:          cached.id,
					Username:    "token:" + cached.name,
					Role:        cached.role,
					Permissions: cached.permissions,
					AuthType:    "api_token",
				}, nil
			}
			if apiTok, err := s.repo.FindValidAPIToken(c.Request.Context(), hash); err == nil && apiTok != nil {
				s.cache.putToken(hash, apiTok, now)
				return &Actor{
					ID:          apiTok.ID,
					Username:    "token:" + apiTok.Name,
					Role:        apiTok.Role,
					Permissions: apiTok.Permissions,
					AuthType:    "api_token",
				}, nil
			}
		}
	}

	cookie, err := c.Cookie(SessionCookieName)
	if err != nil || strings.TrimSpace(cookie) == "" {
		return nil, errx.Unauthorized("unauthorized", "authentication required")
	}
	hash := hashSessionToken(cookie)
	if actor, expiresAt, ok := s.cache.getSession(hash, now); ok {
		setSessionExpiresHeader(c, expiresAt, now)
		return &actor, nil
	}
	if s.repo == nil {
		return nil, errx.Unauthorized("session_expired", "session is invalid or expired")
	}
	u, expiresAt, err := s.repo.GetSessionUser(c.Request.Context(), hash)
	if err != nil {
		return nil, err
	}
	if u == nil {
		return nil, errx.Unauthorized("session_expired", "session is invalid or expired")
	}
	actor := actorFromUser(u)
	s.cache.putSession(hash, actor, expiresAt, now)
	setSessionExpiresHeader(c, expiresAt, now)
	return &actor, nil
}

func setSessionExpiresHeader(c *gin.Context, expiresAt, now time.Time) {
	secs := int64(expiresAt.Sub(now).Seconds())
	if secs < 0 {
		secs = 0
	}
	c.Header(SessionExpiresInHeader, strconv.FormatInt(secs, 10))
}

func actorFromUser(u *User) Actor {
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

func (s *Service) AdminMiddleware() gin.HandlerFunc {
	return func(c *gin.Context) {
		actor, err := s.AuthenticateAdmin(c)
		if err != nil {
			errx.Write(c, err)
			c.Abort()
			return
		}
		if actor.MustChangePassword && !isPasswordChangeAllowedPath(c.Request.URL.Path) {
			errx.Write(c, errx.Forbidden("password_change_required", "must change initial password before accessing API"))
			c.Abort()
			return
		}
		c.Set(ActorContextKey, *actor)
		c.Set(middleware.ActorIDContextKey, actor.ID)
		c.Set(middleware.ActorNameContextKey, actor.Username)
		c.Next()
	}
}

func (s *Service) SyncMiddleware() gin.HandlerFunc {
	return func(c *gin.Context) {
		now := time.Now()
		tok := extractBearerToken(c)
		if tok == "" {
			tok = strings.TrimSpace(c.GetHeader("X-Velda-Sync-Token"))
		}
		if s.opts.SyncToken != "" && constantTimeEquals(tok, s.opts.SyncToken) {
			setSyncActor(c, "sync-client", "sync-client", "sync-agent", []string{"releases:read"}, "sync_token")
			c.Next()
			return
		}
		if tok != "" && s.repo != nil {
			hash := hashSessionToken(tok)
			if cached, ok := s.cache.getToken(hash, now); ok {
				actor := Actor{
					ID:          cached.id,
					Username:    "token:" + cached.name,
					Role:        cached.role,
					Permissions: cached.permissions,
					AuthType:    "api_token",
				}
				if !actor.HasPermission("releases:read") {
					errx.Write(c, errx.Forbidden("forbidden", "token missing required permission: releases:read"))
					c.Abort()
					return
				}
				setSyncActor(c, actor.ID, actor.Username, actor.Role, actor.Permissions, actor.AuthType)
				c.Next()
				return
			}
			if apiTok, err := s.repo.FindValidAPIToken(c.Request.Context(), hash); err == nil && apiTok != nil {
				s.cache.putToken(hash, apiTok, now)
				actor := Actor{
					ID:          apiTok.ID,
					Username:    "token:" + apiTok.Name,
					Role:        apiTok.Role,
					Permissions: apiTok.Permissions,
					AuthType:    "api_token",
				}
				if !actor.HasPermission("releases:read") {
					errx.Write(c, errx.Forbidden("forbidden", "token missing required permission: releases:read"))
					c.Abort()
					return
				}
				setSyncActor(c, actor.ID, actor.Username, actor.Role, actor.Permissions, actor.AuthType)
				c.Next()
				return
			}
		}
		if tok == "" && s.opts.SyncToken == "" {
			setSyncActor(c, "sync-client", "sync-client", "sync-agent", []string{"releases:read"}, "sync_token")
			c.Next()
			return
		}
		errx.Write(c, errx.Unauthorized("invalid_sync_token", "valid sync bearer token is required"))
		c.Abort()
	}
}

func setSyncActor(c *gin.Context, id, username, role string, perms []string, authType string) {
	c.Set(ActorContextKey, Actor{ID: id, Username: username, Role: role, Permissions: perms, AuthType: authType})
	c.Set(middleware.ActorIDContextKey, id)
	c.Set(middleware.ActorNameContextKey, username)
}

func (s *Service) RequirePermissions(perms ...string) gin.HandlerFunc {
	return func(c *gin.Context) {
		actor := ActorFromContext(c)
		for _, p := range perms {
			if !actor.HasPermission(p) {
				errx.Write(c, errx.Forbidden("forbidden", "missing required permission: "+p))
				c.Abort()
				return
			}
		}
		c.Next()
	}
}

func (s *Service) requireAnyPermission(perms ...string) gin.HandlerFunc {
	return func(c *gin.Context) {
		actor := ActorFromContext(c)
		for _, p := range perms {
			if actor.HasPermission(p) {
				c.Next()
				return
			}
		}
		errx.Write(c, errx.Forbidden("forbidden", "missing required permission: "+strings.Join(perms, " or ")))
		c.Abort()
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
			errx.Write(c, errx.TooManyRequests("too_many_login_attempts", "too many login attempts, try again later"))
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
