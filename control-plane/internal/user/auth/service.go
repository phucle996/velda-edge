package auth

import (
	"context"
	"crypto/rand"
	"crypto/subtle"
	"encoding/base64"
	"log"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

const (
	maxLoginRateLimitIPs = 16384
	dummyBcryptHash      = "$2a$10$N9qo8uLOickgx2ZMRZoMyeIjZAgcfl7p92ldGxad68LJZdL17lhWy"
)

type Options struct {
	SessionTTL            time.Duration
	CookieSecure          bool
	DisableLoginRateLimit bool
}

type Service struct {
	repo    *Repository
	opts    Options
	cache   *authCache
	loginRL *LoginRateLimiter
}

type LoginResult struct {
	MFARequired bool
	MFAToken    string
	Session     *SessionResult
}

type SessionResult struct {
	Cookie    string
	ExpiresAt time.Time
	Actor     user.Actor
}

type OIDCCallbackResult struct {
	FlowKind     string
	ProviderName string
	MFARequired  bool
	MFAToken     string
	Session      *SessionResult
	ErrMsg       string
}

type CreatedToken struct {
	Token     *APIToken
	APIKey    string
	APISecret string
}

func NewService(repo *Repository, opts Options) *Service {
	if opts.SessionTTL <= 0 {
		opts.SessionTTL = user.DefaultSessionTTL
	}
	svc := &Service{
		repo:  repo,
		opts:  opts,
		cache: newAuthCache(),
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
	if s.repo == nil || !s.repo.IsPostgres() {
		return
	}
	go func() {
		for {
			if ctx.Err() != nil {
				return
			}
			err := s.repo.ListenInvalidations(ctx, func() {
				s.cache.clearSessions()
				s.cache.clearTokens()
			}, s.cache.applyInvalidation)
			if err != nil && ctx.Err() == nil {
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

func (s *Service) Invalidate(ctx context.Context, event string) {
	s.cache.applyInvalidation(event)
	if s.repo != nil {
		s.repo.NotifyInvalidation(ctx, event)
	}
}

func (s *Service) Bootstrap(ctx context.Context, defaultUser, defaultPassword string) error {
	adminRoleID, err := s.repo.EnsureAdminRole(ctx)
	if err != nil {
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
		var raw [24]byte
		if _, err := rand.Read(raw[:]); err != nil {
			return err
		}
		pass = base64.RawURLEncoding.EncodeToString(raw[:])
		mustChange = true
		log.Printf("[Auth] bootstrapped admin user=%q with one-time password=%s (must change password on first login)", username, pass)
	}
	hash, err := user.HashPassword(pass)
	if err != nil {
		return err
	}
	return s.repo.CreateBootstrapUser(ctx, errx.NewUUIDv7(), username, hash, adminRoleID, mustChange)
}

func (s *Service) Login(ctx context.Context, username, password, clientIP, userAgent string) (*LoginResult, error) {
	u, passHash, err := s.repo.FindUserByUsername(ctx, username)
	if err != nil {
		return nil, err
	}
	if u == nil || !u.Enabled {
		_ = user.VerifyPassword(dummyBcryptHash, password)
		return nil, errx.Unauthorized("invalid_credentials", "invalid username or password")
	}
	if !user.VerifyPassword(passHash, password) {
		return nil, errx.Unauthorized("invalid_credentials", "invalid username or password")
	}
	if u.TOTPEnabled {
		plain, flowHash, err := user.NewToken()
		if err != nil {
			return nil, errx.Internal("generate mfa challenge", err)
		}
		if err := s.repo.CreateAuthFlow(ctx, AuthFlow{
			TokenHash: flowHash,
			Kind:      "mfa",
			UserID:    u.ID,
			ExpiresAt: time.Now().Add(5 * time.Minute),
		}); err != nil {
			return nil, err
		}
		return &LoginResult{MFARequired: true, MFAToken: plain}, nil
	}
	plain, tokenHash, err := user.NewToken()
	if err != nil {
		return nil, errx.Internal("generate session token", err)
	}
	expiresAt := time.Now().Add(s.opts.SessionTTL)
	if err := s.repo.CreateSession(ctx, tokenHash, u.ID, clientIP, userAgent, expiresAt); err != nil {
		return nil, err
	}
	return &LoginResult{
		Session: &SessionResult{
			Cookie:    plain,
			ExpiresAt: expiresAt,
			Actor:     user.ActorFromUser(u),
		},
	}, nil
}

func (s *Service) VerifyMFA(ctx context.Context, mfaToken, code, clientIP, userAgent string) (*SessionResult, error) {
	flow, err := s.repo.ConsumeAuthFlow(ctx, user.HashToken(mfaToken), "mfa")
	if err != nil {
		return nil, err
	}
	if flow == nil {
		return nil, errx.Unauthorized("invalid_mfa_token", "MFA session has expired; sign in again")
	}
	u, err := s.repo.GetUserByID(ctx, flow.UserID)
	if err != nil || u == nil || !u.Enabled {
		return nil, errx.Unauthorized("unauthorized", "account unavailable")
	}
	secret, enabled, hashes, err := s.repo.GetTOTPState(ctx, u.ID)
	if err != nil {
		_ = s.repo.CreateAuthFlow(ctx, *flow)
		return nil, err
	}
	if !enabled {
		_ = s.repo.CreateAuthFlow(ctx, *flow)
		return nil, errx.Validation("totp_not_enabled", "2FA is not enabled for this account")
	}
	if !user.VerifyTOTPCode(secret, code, time.Now()) {
		remaining, ok := user.ConsumeRecoveryCode(hashes, code)
		if !ok {
			attempts, _ := strconv.Atoi(flow.CodeVerifier)
			attempts++
			if attempts >= 5 {
				return nil, errx.Unauthorized("mfa_locked", "too many failed 2FA attempts; sign in again")
			}
			flow.CodeVerifier = strconv.Itoa(attempts)
			_ = s.repo.CreateAuthFlow(ctx, *flow)
			return nil, errx.Unauthorized("invalid_totp", "invalid 2FA code or recovery code")
		}
		if err := s.repo.UpdateTOTPRecoveryHashes(ctx, u.ID, remaining); err != nil {
			_ = s.repo.CreateAuthFlow(ctx, *flow)
			return nil, err
		}
	}
	plain, tokenHash, err := user.NewToken()
	if err != nil {
		return nil, errx.Internal("generate session token", err)
	}
	expiresAt := time.Now().Add(s.opts.SessionTTL)
	if err := s.repo.CreateSession(ctx, tokenHash, u.ID, clientIP, userAgent, expiresAt); err != nil {
		return nil, err
	}
	return &SessionResult{
		Cookie:    plain,
		ExpiresAt: expiresAt,
		Actor:     user.ActorFromUser(u),
	}, nil
}

func (s *Service) RefreshSession(ctx context.Context, actor user.Actor, cookie string) (time.Time, error) {
	tokenHash := user.HashToken(cookie)
	now := time.Now()
	newExpiresAt := now.Add(s.opts.SessionTTL)
	extended, err := s.repo.ExtendSession(ctx, tokenHash, newExpiresAt)
	if err != nil {
		return time.Time{}, err
	}
	if !extended {
		s.Invalidate(ctx, "session:"+tokenHash)
		return time.Time{}, errx.Unauthorized("session_expired", "session is invalid or expired")
	}
	s.Invalidate(ctx, "session:"+tokenHash)
	s.cache.putSession(tokenHash, actor, newExpiresAt, now)
	return newExpiresAt, nil
}

func (s *Service) Logout(ctx context.Context, cookie string) {
	if cookie == "" {
		return
	}
	hash := user.HashToken(cookie)
	_ = s.repo.DeleteSession(ctx, hash)
	s.Invalidate(ctx, "session:"+hash)
}

func (s *Service) ListPublicOIDCProviders(ctx context.Context) ([]user.PublicOIDCProvider, error) {
	return s.repo.ListPublicOIDCProviders(ctx)
}

func (s *Service) StartOIDCFlow(ctx context.Context, slug, kind, userID, callbackURL string) (string, string, error) {
	p, _, err := s.repo.GetOIDCProviderBySlug(ctx, slug)
	if err != nil || p == nil || !p.Enabled {
		return "", "", errx.Validation("oidc_unavailable", "OIDC provider is unavailable or disabled")
	}
	ep, err := resolveOIDCEndpoints(ctx, *p)
	if err != nil {
		return "", "", err
	}
	statePlain, stateHash, err := user.NewToken()
	if err != nil {
		return "", "", errx.Internal("failed to initialize OAuth2 state", err)
	}
	verifier, challenge, err := generatePKCE()
	if err != nil {
		return "", "", errx.Internal("failed to initialize PKCE challenge", err)
	}
	var nonceRaw [16]byte
	if _, err := rand.Read(nonceRaw[:]); err != nil {
		return "", "", errx.Internal("failed to initialize OIDC nonce", err)
	}
	nonce := base64.RawURLEncoding.EncodeToString(nonceRaw[:])
	if err := s.repo.CreateAuthFlow(ctx, AuthFlow{
		TokenHash:    stateHash,
		Kind:         kind,
		UserID:       userID,
		ProviderID:   p.ID,
		CodeVerifier: verifier + ":" + nonce,
		ExpiresAt:    time.Now().Add(10 * time.Minute),
	}); err != nil {
		return "", "", errx.Internal("failed to persist OAuth2 state", err)
	}

	q := url.Values{}
	q.Set("response_type", "code")
	q.Set("client_id", p.ClientID)
	q.Set("redirect_uri", callbackURL)
	q.Set("scope", p.Scopes)
	q.Set("state", statePlain)
	if p.ProviderType != "github" {
		q.Set("code_challenge", challenge)
		q.Set("code_challenge_method", "S256")
		q.Set("nonce", nonce)
	}
	sep := "?"
	if strings.Contains(ep.AuthURL, "?") {
		sep = "&"
	}
	return ep.AuthURL + sep + q.Encode(), statePlain, nil
}

func (s *Service) CompleteOIDCCallback(ctx context.Context, slug, state, code, callbackURL, clientIP, userAgent string) OIDCCallbackResult {
	stateHash := user.HashToken(state)
	flow, err := s.repo.ConsumeAuthFlow(ctx, stateHash, "oidc_link", "oidc_login")
	if err != nil || flow == nil {
		return OIDCCallbackResult{FlowKind: "oidc_login", ErrMsg: "OAuth2 state expired or already used; try again"}
	}
	p, clientSecret, err := s.repo.GetOIDCProviderBySlug(ctx, slug)
	if err != nil || p == nil || !p.Enabled || p.ID != flow.ProviderID {
		return OIDCCallbackResult{FlowKind: flow.Kind, ErrMsg: "OIDC provider mismatch or disabled"}
	}
	ep, err := resolveOIDCEndpoints(ctx, *p)
	if err != nil {
		return OIDCCallbackResult{FlowKind: flow.Kind, ErrMsg: err.Error()}
	}
	verifier, nonce, _ := strings.Cut(flow.CodeVerifier, ":")
	if p.ProviderType == "github" {
		verifier = ""
		nonce = ""
	}
	ident, err := exchangeOIDCCode(ctx, *p, clientSecret, ep, code, callbackURL, verifier, nonce)
	if err != nil {
		return OIDCCallbackResult{FlowKind: flow.Kind, ErrMsg: err.Error()}
	}
	if flow.Kind == "oidc_link" {
		if err := s.repo.LinkUserIdentity(ctx, flow.UserID, p.ID, ident.Subject, strings.TrimSpace(ident.Email), strings.TrimSpace(ident.Name)); err != nil {
			return OIDCCallbackResult{FlowKind: flow.Kind, ErrMsg: err.Error()}
		}
		return OIDCCallbackResult{FlowKind: flow.Kind, ProviderName: p.Name}
	}

	u, identityID, err := s.repo.FindUserByIdentity(ctx, p.ID, ident.Subject)
	if err != nil {
		return OIDCCallbackResult{FlowKind: flow.Kind, ErrMsg: "failed looking up linked account"}
	}
	if u == nil {
		return OIDCCallbackResult{FlowKind: flow.Kind, ErrMsg: "No Velda account is linked to this " + p.Name + " identity. Sign in with password and connect it in My Account -> OAuth2."}
	}
	if !u.Enabled {
		return OIDCCallbackResult{FlowKind: flow.Kind, ErrMsg: "This Velda account is disabled"}
	}
	if u.TOTPEnabled {
		mfaPlain, mfaHash, err := user.NewToken()
		if err != nil {
			return OIDCCallbackResult{FlowKind: flow.Kind, ErrMsg: "failed to initialize 2FA challenge"}
		}
		if err := s.repo.CreateAuthFlow(ctx, AuthFlow{
			TokenHash: mfaHash,
			Kind:      "mfa",
			UserID:    u.ID,
			ExpiresAt: time.Now().Add(5 * time.Minute),
		}); err != nil {
			return OIDCCallbackResult{FlowKind: flow.Kind, ErrMsg: "failed to persist 2FA challenge"}
		}
		s.repo.TouchIdentityLogin(ctx, identityID)
		return OIDCCallbackResult{
			FlowKind:     flow.Kind,
			ProviderName: p.Name,
			MFARequired:  true,
			MFAToken:     mfaPlain,
		}
	}
	plain, tokenHash, err := user.NewToken()
	if err != nil {
		return OIDCCallbackResult{FlowKind: flow.Kind, ErrMsg: "failed to create session"}
	}
	expiresAt := time.Now().Add(s.opts.SessionTTL)
	if err := s.repo.CreateSession(ctx, tokenHash, u.ID, clientIP, userAgent, expiresAt); err != nil {
		return OIDCCallbackResult{FlowKind: flow.Kind, ErrMsg: "failed to persist session"}
	}
	s.repo.TouchIdentityLogin(ctx, identityID)
	return OIDCCallbackResult{
		FlowKind:     flow.Kind,
		ProviderName: p.Name,
		Session: &SessionResult{
			Cookie:    plain,
			ExpiresAt: expiresAt,
			Actor:     user.ActorFromUser(u),
		},
	}
}

func (s *Service) ListTokens(ctx context.Context, actor user.Actor) ([]APIToken, error) {
	items, err := s.repo.ListAPITokens(ctx)
	if err != nil {
		return nil, err
	}
	visible := make([]APIToken, 0, len(items))
	for _, tok := range items {
		if actor.CanManageLevel(tok.Level) {
			tok.Manageable = true
			visible = append(visible, tok)
		}
	}
	return visible, nil
}

func (s *Service) CreateToken(ctx context.Context, actor user.Actor, name string, perms []string, expiresInDays int) (*CreatedToken, error) {
	tokLevel := actor.EffectiveLevel() + 1
	if tokLevel < 1 || tokLevel > user.MaxRoleLevel {
		return nil, errx.Forbidden("forbidden", "insufficient permissions")
	}
	for _, p := range perms {
		if !actor.HasPermission(p) {
			return nil, errx.Forbidden("privilege_escalation", "cannot grant permission "+strconv.Quote(p)+" that you do not hold")
		}
	}
	apiKey, err := user.NewAPIKey()
	if err != nil {
		return nil, errx.Internal("generate api key", err)
	}
	apiSecret, secretHash, err := user.NewAPISecret()
	if err != nil {
		return nil, errx.Internal("generate api secret", err)
	}
	var exp *time.Time
	if expiresInDays > 0 {
		t := time.Now().UTC().Add(time.Duration(expiresInDays) * 24 * time.Hour)
		exp = &t
	}
	tok, err := s.repo.CreateAPIToken(ctx, errx.NewUUIDv7(), name, apiKey, secretHash, tokLevel, perms, actor.Username, exp)
	if err != nil {
		return nil, err
	}
	return &CreatedToken{Token: tok, APIKey: apiKey, APISecret: apiSecret}, nil
}

func (s *Service) DeleteToken(ctx context.Context, actor user.Actor, id string) error {
	tok, err := s.repo.GetAPITokenByID(ctx, id)
	if err != nil {
		return err
	}
	if !actor.CanManageLevel(tok.Level) {
		return errx.NotFound("api_token_not_found", "api token not found")
	}
	apiKey, err := s.repo.DeleteAPIToken(ctx, tok.ID)
	if err != nil {
		return err
	}
	s.Invalidate(ctx, "token:"+apiKey)
	return nil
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
	apiKey := strings.TrimSpace(c.GetHeader(user.HeaderAPIKey))
	apiSecret := strings.TrimSpace(c.GetHeader(user.HeaderAPISecret))
	if apiKey != "" || apiSecret != "" {
		return s.authenticateAPIToken(c, apiKey, apiSecret, now)
	}

	cookie, err := c.Cookie(user.SessionCookieName)
	if err != nil || strings.TrimSpace(cookie) == "" {
		return nil, errx.Unauthorized("unauthorized", "authentication required")
	}
	hash := user.HashToken(cookie)
	if actor, expiresAt, ok := s.cache.getSession(hash, now); ok {
		secs := max(int64(expiresAt.Sub(now).Seconds()), 0)
		c.Header(user.SessionExpiresInHeader, strconv.FormatInt(secs, 10))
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
	secs := max(int64(expiresAt.Sub(now).Seconds()), 0)
	c.Header(user.SessionExpiresInHeader, strconv.FormatInt(secs, 10))
	return &actor, nil
}

func verifyCookieOrigin(c *gin.Context) error {
	switch c.Request.Method {
	case http.MethodGet, http.MethodHead, http.MethodOptions:
		return nil
	}
	reqHost := strings.ToLower(strings.TrimSpace(c.Request.Host))
	if reqHost == "" {
		return nil
	}
	if origin := strings.TrimSpace(c.GetHeader("Origin")); origin != "" {
		u, err := url.Parse(origin)
		if err != nil || !strings.EqualFold(u.Host, reqHost) {
			return errx.Forbidden("csrf_origin_mismatch", "cross-origin mutating request denied")
		}
		return nil
	}
	if ref := strings.TrimSpace(c.GetHeader("Referer")); ref != "" {
		u, err := url.Parse(ref)
		if err != nil || !strings.EqualFold(u.Host, reqHost) {
			return errx.Forbidden("csrf_origin_mismatch", "cross-origin mutating request denied")
		}
	}
	return nil
}

func (s *Service) AdminMiddleware() gin.HandlerFunc {
	return func(c *gin.Context) {
		actor, err := s.AuthenticateAdmin(c)
		if err != nil {
			errx.Write(c, err)
			c.Abort()
			return
		}
		if actor.AuthType == "session" {
			if err := verifyCookieOrigin(c); err != nil {
				errx.Write(c, err)
				c.Abort()
				return
			}
		}
		path := c.Request.URL.Path
		if actor.MustChangePassword && path != "/api/v1/auth/me" && path != "/api/v1/auth/logout" && path != "/api/v1/auth/change-password" {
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
		apiKey := strings.TrimSpace(c.GetHeader(user.HeaderAPIKey))
		apiSecret := strings.TrimSpace(c.GetHeader(user.HeaderAPISecret))
		if apiKey == "" && apiSecret == "" {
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
		c.Set(user.ActorContextKey, *actor)
		c.Set(middleware.ActorIDContextKey, actor.ID)
		c.Set(middleware.ActorNameContextKey, actor.Username)
		c.Next()
	}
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
				cutoff := time.Now().Add(-rl.window)
				rl.mu.Lock()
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
				rl.mu.Unlock()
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
		if _, exists := rl.attempts[ip]; !exists && len(rl.attempts) >= maxLoginRateLimitIPs {
			for k, v := range rl.attempts {
				if len(v) == 0 || !v[len(v)-1].After(cutoff) {
					delete(rl.attempts, k)
				}
			}
			if len(rl.attempts) >= maxLoginRateLimitIPs {
				rl.mu.Unlock()
				errx.Write(c, errx.TooManyRequests("too_many_login_attempts", "too many login attempts, try again later"))
				c.Abort()
				return
			}
		}
		rl.attempts[ip] = append(kept, now)
		rl.mu.Unlock()
		c.Next()
	}
}
