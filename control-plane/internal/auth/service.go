package auth

import (
	"context"
	"log"
	"net/http"
	"strings"
	"sync"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/httpx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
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

func RegisterRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set) {
	h := &handler{svc: svc}
	authGrp := v1.Group("/auth")
	{
		authGrp.POST("/login", mw.LoginRateLimit, h.login)
		authGrp.POST("/logout", mw.Admin, h.logout)
		authGrp.GET("/me", mw.Admin, h.me)
		authGrp.POST("/change-password", mw.Admin, h.changePassword)
	}

	users := v1.Group("/users", mw.Admin, mw.Perm("users:manage"))
	{
		users.GET("", h.listUsers)
		users.POST("", mw.Audit, h.createUser)
		users.PUT("/:id", mw.Audit, h.updateUser)
		users.POST("/:id/reset-password", mw.Audit, h.resetUserPassword)
		users.DELETE("/:id", mw.Audit, h.deleteUser)
	}

	roles := v1.Group("/roles", mw.Admin, mw.Perm("roles:manage"))
	{
		roles.GET("", h.listRoles)
		roles.GET("/permissions", h.listPermissions)
		roles.POST("", mw.Audit, h.createRole)
		roles.PUT("/:id", mw.Audit, h.updateRole)
		roles.DELETE("/:id", mw.Audit, h.deleteRole)
	}

	tokens := v1.Group("/auth/tokens", mw.Admin, mw.Perm("users:manage"))
	{
		tokens.GET("", h.listTokens)
		tokens.POST("", mw.Audit, h.createToken)
		tokens.DELETE("/:id", mw.Audit, h.deleteToken)
	}
}

type handler struct {
	svc *Service
}

func (h *handler) login(c *gin.Context) {
	var req struct {
		Username string `json:"username"`
		Password string `json:"password"`
	}
	if err := httpx.BindJSON(c, &req); err != nil {
		httpx.WriteError(c, err)
		return
	}
	req.Username = strings.TrimSpace(req.Username)
	u, passHash, err := h.svc.repo.FindUserByUsername(c.Request.Context(), req.Username)
	if err != nil {
		httpx.WriteError(c, err)
		return
	}
	if u == nil || !u.Enabled || !verifyPassword(passHash, req.Password) {
		httpx.WriteError(c, httpx.Unauthorized("invalid_credentials", "invalid username or password"))
		return
	}

	plain, tokenHash, err := newSessionToken()
	if err != nil {
		httpx.WriteError(c, httpx.Internal("generate session token", err))
		return
	}
	expiresAt := time.Now().Add(h.svc.opts.SessionTTL)
	if err := h.svc.repo.CreateSession(c.Request.Context(), tokenHash, u.ID, expiresAt); err != nil {
		httpx.WriteError(c, err)
		return
	}

	c.SetSameSite(http.SameSiteLaxMode)
	c.SetCookie(SessionCookieName, plain, int(h.svc.opts.SessionTTL.Seconds()), "/", "", h.svc.opts.CookieSecure, true)
	c.JSON(http.StatusOK, gin.H{
		"user": Actor{
			ID:                 u.ID,
			Username:           u.Username,
			Role:               u.Role,
			Permissions:        u.Permissions,
			MustChangePassword: u.MustChangePassword,
			AuthType:           "session",
		},
	})
}

func (h *handler) logout(c *gin.Context) {
	if cookie, err := c.Cookie(SessionCookieName); err == nil && cookie != "" {
		_ = h.svc.repo.DeleteSession(c.Request.Context(), hashSessionToken(cookie))
	}
	c.SetCookie(SessionCookieName, "", -1, "/", "", h.svc.opts.CookieSecure, true)
	c.Status(http.StatusNoContent)
}

func (h *handler) me(c *gin.Context) {
	c.JSON(http.StatusOK, gin.H{"user": ActorFromContext(c)})
}

func (h *handler) changePassword(c *gin.Context) {
	actor := ActorFromContext(c)
	if actor.AuthType != "session" {
		httpx.WriteError(c, httpx.Validation("session_required", "password change requires a user session"))
		return
	}
	var req struct {
		CurrentPassword string `json:"current_password"`
		NewPassword     string `json:"new_password"`
	}
	if err := httpx.BindJSON(c, &req); err != nil {
		httpx.WriteError(c, err)
		return
	}
	if len(req.NewPassword) < 8 {
		httpx.WriteError(c, httpx.Validation("weak_password", "new password must be at least 8 characters"))
		return
	}
	u, passHash, err := h.svc.repo.FindUserByUsername(c.Request.Context(), actor.Username)
	if err != nil || u == nil {
		httpx.WriteError(c, httpx.Unauthorized("unauthorized", "user not found"))
		return
	}
	if !verifyPassword(passHash, req.CurrentPassword) {
		httpx.WriteError(c, httpx.Unauthorized("invalid_password", "current password is incorrect"))
		return
	}
	newHash, err := hashPassword(req.NewPassword)
	if err != nil {
		httpx.WriteError(c, httpx.Internal("hash password", err))
		return
	}
	f := false
	if _, err := h.svc.repo.UpdateUser(c.Request.Context(), u.ID, nil, nil, &newHash, &f); err != nil {
		httpx.WriteError(c, err)
		return
	}
	c.Status(http.StatusNoContent)
}

func (h *handler) listUsers(c *gin.Context) {
	items, err := h.svc.repo.ListUsers(c.Request.Context())
	if err != nil {
		httpx.WriteError(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *handler) createUser(c *gin.Context) {
	var req struct {
		Username           string `json:"username"`
		Password           string `json:"password"`
		Role               string `json:"role"`
		MustChangePassword bool   `json:"must_change_password"`
	}
	if err := httpx.BindJSON(c, &req); err != nil {
		httpx.WriteError(c, err)
		return
	}
	req.Username = strings.TrimSpace(req.Username)
	if len(req.Username) < 2 || len(req.Username) > 64 {
		httpx.WriteError(c, httpx.Validation("invalid_username", "username must be 2..64 characters"))
		return
	}
	if len(req.Password) < 8 {
		httpx.WriteError(c, httpx.Validation("weak_password", "password must be at least 8 characters"))
		return
	}
	req.Role = strings.TrimSpace(req.Role)
	if req.Role == "" {
		req.Role = "viewer"
	}
	hash, err := hashPassword(req.Password)
	if err != nil {
		httpx.WriteError(c, httpx.Internal("hash password", err))
		return
	}
	u, err := h.svc.repo.CreateUser(c.Request.Context(), httpx.NewID("usr"), req.Username, hash, req.Role, req.MustChangePassword)
	if err != nil {
		httpx.WriteError(c, err)
		return
	}
	c.JSON(http.StatusCreated, u)
}

func (h *handler) updateUser(c *gin.Context) {
	var req struct {
		Role               *string `json:"role"`
		Enabled            *bool   `json:"enabled"`
		Password           *string `json:"password"`
		MustChangePassword *bool   `json:"must_change_password"`
	}
	if err := httpx.BindJSON(c, &req); err != nil {
		httpx.WriteError(c, err)
		return
	}
	var passHash *string
	if req.Password != nil && *req.Password != "" {
		if len(*req.Password) < 8 {
			httpx.WriteError(c, httpx.Validation("weak_password", "password must be at least 8 characters"))
			return
		}
		hashed, err := hashPassword(*req.Password)
		if err != nil {
			httpx.WriteError(c, httpx.Internal("hash password", err))
			return
		}
		passHash = &hashed
	}
	actor := ActorFromContext(c)
	targetID := c.Param("id")
	if actor.ID == targetID && req.Enabled != nil && !*req.Enabled {
		httpx.WriteError(c, httpx.Validation("self_lockout_forbidden", "cannot disable your own account"))
		return
	}
	u, err := h.svc.repo.UpdateUser(c.Request.Context(), targetID, req.Role, req.Enabled, passHash, req.MustChangePassword)
	if err != nil {
		httpx.WriteError(c, err)
		return
	}
	c.JSON(http.StatusOK, u)
}

func (h *handler) deleteUser(c *gin.Context) {
	actor := ActorFromContext(c)
	if actor.ID == c.Param("id") {
		httpx.WriteError(c, httpx.Validation("self_lockout_forbidden", "cannot delete your own account"))
		return
	}
	if err := h.svc.repo.DeleteUser(c.Request.Context(), c.Param("id")); err != nil {
		httpx.WriteError(c, err)
		return
	}
	c.Status(http.StatusNoContent)
}

func (h *handler) resetUserPassword(c *gin.Context) {
	var req struct {
		Password           string `json:"password"`
		MustChangePassword bool   `json:"must_change_password"`
	}
	if err := httpx.BindJSON(c, &req); err != nil {
		httpx.WriteError(c, err)
		return
	}
	if len(req.Password) < 8 {
		httpx.WriteError(c, httpx.Validation("weak_password", "password must be at least 8 characters"))
		return
	}
	hash, err := hashPassword(req.Password)
	if err != nil {
		httpx.WriteError(c, httpx.Internal("hash password", err))
		return
	}
	u, err := h.svc.repo.UpdateUser(c.Request.Context(), c.Param("id"), nil, nil, &hash, &req.MustChangePassword)
	if err != nil {
		httpx.WriteError(c, err)
		return
	}
	c.JSON(http.StatusOK, u)
}

func (h *handler) listRoles(c *gin.Context) {
	items, err := h.svc.repo.ListRoles(c.Request.Context())
	if err != nil {
		httpx.WriteError(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *handler) listPermissions(c *gin.Context) {
	c.JSON(http.StatusOK, gin.H{"items": AllPermissions})
}

func (h *handler) createRole(c *gin.Context) {
	var req struct {
		Name        string   `json:"name"`
		Description string   `json:"description"`
		Permissions []string `json:"permissions"`
	}
	if err := httpx.BindJSON(c, &req); err != nil {
		httpx.WriteError(c, err)
		return
	}
	req.Name = strings.TrimSpace(req.Name)
	if err := httpx.ValidateSlugID(req.Name); err != nil {
		httpx.WriteError(c, err)
		return
	}
	ro, err := h.svc.repo.UpsertRole(c.Request.Context(), "role_"+req.Name, req.Name, strings.TrimSpace(req.Description), req.Permissions)
	if err != nil {
		httpx.WriteError(c, err)
		return
	}
	c.JSON(http.StatusCreated, ro)
}

func (h *handler) updateRole(c *gin.Context) {
	var req struct {
		Name        string   `json:"name"`
		Description string   `json:"description"`
		Permissions []string `json:"permissions"`
	}
	if err := httpx.BindJSON(c, &req); err != nil {
		httpx.WriteError(c, err)
		return
	}
	req.Name = strings.TrimSpace(req.Name)
	if err := httpx.ValidateSlugID(req.Name); err != nil {
		httpx.WriteError(c, err)
		return
	}
	ro, err := h.svc.repo.UpsertRole(c.Request.Context(), c.Param("id"), req.Name, strings.TrimSpace(req.Description), req.Permissions)
	if err != nil {
		httpx.WriteError(c, err)
		return
	}
	c.JSON(http.StatusOK, ro)
}

func (h *handler) deleteRole(c *gin.Context) {
	if err := h.svc.repo.DeleteRole(c.Request.Context(), c.Param("id")); err != nil {
		httpx.WriteError(c, err)
		return
	}
	c.Status(http.StatusNoContent)
}

func (h *handler) listTokens(c *gin.Context) {
	items, err := h.svc.repo.ListAPITokens(c.Request.Context())
	if err != nil {
		httpx.WriteError(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *handler) createToken(c *gin.Context) {
	var req struct {
		Name          string `json:"name"`
		Scope         string `json:"scope"`
		ExpiresInDays int    `json:"expires_in_days"`
	}
	if err := httpx.BindJSON(c, &req); err != nil {
		httpx.WriteError(c, err)
		return
	}
	req.Name = strings.TrimSpace(req.Name)
	if len(req.Name) < 2 || len(req.Name) > 64 {
		httpx.WriteError(c, httpx.Validation("invalid_name", "token name must be 2..64 characters"))
		return
	}
	req.Scope = strings.ToLower(strings.TrimSpace(req.Scope))
	if req.Scope != "sync" && req.Scope != "admin" {
		httpx.WriteError(c, httpx.Validation("invalid_scope", "token scope must be 'sync' or 'admin'"))
		return
	}
	plainRaw, _, err := newSessionToken()
	if err != nil {
		httpx.WriteError(c, httpx.Internal("generate api token", err))
		return
	}
	plain := "vld_" + req.Scope + "_" + plainRaw
	prefix := plain[:16]
	tokenHash := hashSessionToken(plain)
	var exp *time.Time
	if req.ExpiresInDays > 0 {
		t := time.Now().UTC().Add(time.Duration(req.ExpiresInDays) * 24 * time.Hour)
		exp = &t
	}
	actor := ActorFromContext(c)
	tok, err := h.svc.repo.CreateAPIToken(c.Request.Context(), httpx.NewID("tok"), req.Name, req.Scope, prefix, tokenHash, actor.Username, exp)
	if err != nil {
		httpx.WriteError(c, err)
		return
	}
	c.JSON(http.StatusCreated, gin.H{
		"token": tok,
		"plain": plain,
	})
}

func (h *handler) deleteToken(c *gin.Context) {
	if err := h.svc.repo.DeleteAPIToken(c.Request.Context(), c.Param("id")); err != nil {
		httpx.WriteError(c, err)
		return
	}
	c.Status(http.StatusNoContent)
}
