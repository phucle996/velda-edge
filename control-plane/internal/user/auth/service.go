package auth

import (
	"context"
	"crypto/subtle"
	"log"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

type Options struct {
	SessionTTL            time.Duration
	CookieSecure          bool
	Secrets               *secretbox.Box
	DisableLoginRateLimit bool
}

type Service struct {
	repo    *Repository
	opts    Options
	cache   *authCache
	loginRL *LoginRateLimiter
	secrets *secretbox.Box
}

func NewService(repo *Repository, opts Options) *Service {
	if opts.SessionTTL <= 0 {
		opts.SessionTTL = user.DefaultSessionTTL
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
	if s.repo.store.Pool == nil {
		return nil
	}
	conn, err := s.repo.store.Pool.Acquire(ctx)
	if err != nil {
		return err
	}
	defer conn.Release()

	if _, err := conn.Exec(ctx, "LISTEN "+db.AuthNotifyChannel); err != nil {
		return err
	}
	s.cache.clearSessions()
	s.cache.clearTokens()

	for {
		n, err := conn.Conn().WaitForNotification(ctx)
		if err != nil {
			return err
		}
		s.cache.applyInvalidation(n.Payload)
	}
}

func (s *Service) Invalidate(ctx context.Context, event string) {
	s.cache.applyInvalidation(event)
	if s.repo != nil && s.repo.store.IsPostgres() {
		_, _ = s.repo.store.Exec(ctx, "SELECT pg_notify(?, ?)", db.AuthNotifyChannel, event)
	}
}

func (s *Service) Bootstrap(ctx context.Context, defaultUser, defaultPassword string) error {
	if err := s.repo.EnsureAdminRole(ctx); err != nil {
		return err
	}
	count, err := s.repo.CountUsers(ctx)
	if err != nil {
		return err
	}
	if count > 0 {
		return nil
	}
	username := strings.TrimSpace(defaultUser)
	if username == "" {
		username = "admin"
	}
	pass := defaultPassword
	mustChange := false
	if pass == "" {
		pass = "velda-admin"
		mustChange = true
		log.Printf("[Auth] bootstrapped default admin user=%q (must change password on first login)", username)
	}
	hash, err := user.HashPassword(pass)
	if err != nil {
		return err
	}
	return s.repo.CreateBootstrapUser(ctx, errx.NewID("usr"), username, hash, "admin", mustChange)
}

func (s *Service) authenticateAPIToken(c *gin.Context, apiKey, apiSecret string, now time.Time) (*user.Actor, error) {
	if apiKey == "" || apiSecret == "" || s.repo == nil {
		return nil, errx.Unauthorized("invalid_api_credentials", "valid X-Velda-Api-Key and X-Velda-Api-Secret headers are required")
	}
	secretHash := user.HashToken(apiSecret)
	if cached, ok := s.cache.getToken(apiKey, now); ok {
		if subtle.ConstantTimeCompare([]byte(cached.secretHash), []byte(secretHash)) != 1 || cached.level < 1 {
			return nil, errx.Unauthorized("invalid_api_credentials", "invalid API key or secret")
		}
		lvl := cached.level
		return &user.Actor{
			ID:          cached.id,
			Username:    "apikey:" + cached.name,
			RoleLevel:   &lvl,
			Permissions: cached.permissions,
			AuthType:    "api_token",
		}, nil
	}
	apiTok, storedHash, err := s.repo.FindValidAPITokenByKey(c.Request.Context(), apiKey)
	if err != nil || apiTok == nil || apiTok.Level < 1 || subtle.ConstantTimeCompare([]byte(storedHash), []byte(secretHash)) != 1 {
		return nil, errx.Unauthorized("invalid_api_credentials", "invalid API key or secret")
	}
	s.cache.putToken(apiTok, storedHash, now)
	s.repo.TouchAPITokenUsage(c.Request.Context(), apiTok.ID)
	lvl := apiTok.Level
	return &user.Actor{
		ID:          apiTok.ID,
		Username:    "apikey:" + apiTok.Name,
		RoleLevel:   &lvl,
		Permissions: apiTok.Permissions,
		AuthType:    "api_token",
	}, nil
}

func (s *Service) AuthenticateAdmin(c *gin.Context) (*user.Actor, error) {
	now := time.Now()
	if apiKey, apiSecret, provided := extractAPICredentials(c); provided {
		return s.authenticateAPIToken(c, apiKey, apiSecret, now)
	}

	cookie, err := c.Cookie(user.SessionCookieName)
	if err != nil || strings.TrimSpace(cookie) == "" {
		return nil, errx.Unauthorized("unauthorized", "authentication required")
	}
	hash := user.HashToken(cookie)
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
	actor := user.ActorFromUser(u)
	s.cache.putSession(hash, actor, expiresAt, now)
	setSessionExpiresHeader(c, expiresAt, now)
	return &actor, nil
}

func (s *Service) verifySecondFactor(ctx context.Context, userID, code string) error {
	sealed, enabled, hashes, err := s.repo.GetTOTPState(ctx, userID)
	if err != nil {
		return err
	}
	if !enabled {
		return errx.Validation("totp_not_enabled", "2FA is not enabled for this account")
	}
	secret, err := s.secrets.Open(sealed)
	if err != nil {
		return errx.Internal("decrypt totp secret", err)
	}
	if user.VerifyTOTPCode(secret, code, time.Now()) {
		return nil
	}
	remaining, ok := user.ConsumeRecoveryCode(hashes, code)
	if !ok {
		return errx.Unauthorized("invalid_totp", "invalid 2FA code or recovery code")
	}
	return s.repo.UpdateTOTPRecoveryHashes(ctx, userID, remaining)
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
			errx.Write(c, errx.Forbidden("password_change_required", "you must change the bootstrap password before performing other actions"))
			c.Abort()
			return
		}
		c.Set(user.ActorContextKey, *actor)
		c.Set(middleware.ActorIDContextKey, actor.ID)
		c.Set(middleware.ActorNameContextKey, actor.Username)
		c.Next()
	}
}

func (s *Service) SyncMiddleware() gin.HandlerFunc {
	return func(c *gin.Context) {
		apiKey, apiSecret, provided := extractAPICredentials(c)
		if !provided {
			errx.Write(c, errx.Unauthorized("invalid_sync_token", "valid X-Velda-Api-Key and X-Velda-Api-Secret headers with releases:sync permission are required"))
			c.Abort()
			return
		}
		actor, err := s.authenticateAPIToken(c, apiKey, apiSecret, time.Now())
		if err != nil {
			errx.Write(c, errx.Unauthorized("invalid_sync_token", "valid X-Velda-Api-Key and X-Velda-Api-Secret headers with releases:sync permission are required"))
			c.Abort()
			return
		}
		if !actor.HasPermission("releases:sync") {
			errx.Write(c, errx.Forbidden("forbidden", "API token missing required permission: releases:sync"))
			c.Abort()
			return
		}
		setSyncActor(c, *actor)
		c.Next()
	}
}

func setSyncActor(c *gin.Context, actor user.Actor) {
	c.Set(user.ActorContextKey, actor)
	c.Set(middleware.ActorIDContextKey, actor.ID)
	c.Set(middleware.ActorNameContextKey, actor.Username)
}

func (s *Service) RequirePermissions(perms ...string) gin.HandlerFunc {
	return func(c *gin.Context) {
		actor := user.ActorFromContext(c)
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

func (s *Service) RequireAnyPermission(perms ...string) gin.HandlerFunc {
	return func(c *gin.Context) {
		actor := user.ActorFromContext(c)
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

func setSessionExpiresHeader(c *gin.Context, expiresAt, now time.Time) {
	secs := int64(expiresAt.Sub(now).Seconds())
	if secs < 0 {
		secs = 0
	}
	c.Header(user.SessionExpiresInHeader, strconv.FormatInt(secs, 10))
}

func extractAPICredentials(c *gin.Context) (apiKey, apiSecret string, provided bool) {
	apiKey = strings.TrimSpace(c.GetHeader(user.HeaderAPIKey))
	apiSecret = strings.TrimSpace(c.GetHeader(user.HeaderAPISecret))
	return apiKey, apiSecret, apiKey != "" || apiSecret != ""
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
