package auth

import (
	"fmt"
	"net/http"
	"net/url"
	"strings"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

type Handler struct {
	svc *Service
}

func NewHandler(svc *Service) *Handler {
	return &Handler{svc: svc}
}

func (h *Handler) Login(c *gin.Context) {
	var req struct {
		Username string `json:"username"`
		Password string `json:"password"`
	}
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.Username = strings.TrimSpace(req.Username)
	u, passHash, err := h.svc.repo.FindUserByUsername(c.Request.Context(), req.Username)
	if err != nil {
		errx.Write(c, err)
		return
	}
	if u == nil || !u.Enabled || !user.VerifyPassword(passHash, req.Password) {
		errx.Write(c, errx.Unauthorized("invalid_credentials", "invalid username or password"))
		return
	}

	if u.TOTPEnabled {
		plain, flowHash, err := user.NewToken()
		if err != nil {
			errx.Write(c, errx.Internal("generate mfa challenge", err))
			return
		}
		if err := h.svc.repo.CreateAuthFlow(c.Request.Context(), user.AuthFlow{
			TokenHash: flowHash,
			Kind:      "mfa",
			UserID:    u.ID,
			ExpiresAt: time.Now().Add(5 * time.Minute),
		}); err != nil {
			errx.Write(c, err)
			return
		}
		c.JSON(http.StatusOK, gin.H{
			"mfa_required": true,
			"mfa_token":    plain,
		})
		return
	}

	h.completeSessionLogin(c, u)
}

func (h *Handler) VerifyMFA(c *gin.Context) {
	var req struct {
		MFAToken string `json:"mfa_token"`
		Code     string `json:"code"`
	}
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.MFAToken = strings.TrimSpace(req.MFAToken)
	if req.MFAToken == "" {
		errx.Write(c, errx.Unauthorized("invalid_mfa_token", "MFA session has expired; sign in again"))
		return
	}
	flow, err := h.svc.repo.ConsumeAuthFlow(c.Request.Context(), user.HashToken(req.MFAToken), "mfa")
	if err != nil {
		errx.Write(c, err)
		return
	}
	if flow == nil {
		errx.Write(c, errx.Unauthorized("invalid_mfa_token", "MFA session has expired; sign in again"))
		return
	}
	u, err := h.svc.repo.GetUserByID(c.Request.Context(), flow.UserID)
	if err != nil || u == nil || !u.Enabled {
		errx.Write(c, errx.Unauthorized("unauthorized", "account unavailable"))
		return
	}
	if err := h.svc.verifySecondFactor(c.Request.Context(), u.ID, req.Code); err != nil {
		_ = h.svc.repo.CreateAuthFlow(c.Request.Context(), *flow)
		errx.Write(c, err)
		return
	}
	h.completeSessionLogin(c, u)
}

func (h *Handler) completeSessionLogin(c *gin.Context, u *user.User) {
	plain, tokenHash, err := user.NewToken()
	if err != nil {
		errx.Write(c, errx.Internal("generate session token", err))
		return
	}
	expiresAt := time.Now().Add(h.svc.opts.SessionTTL)
	if err := h.svc.repo.CreateSession(c.Request.Context(), tokenHash, u.ID, c.ClientIP(), c.Request.UserAgent(), expiresAt); err != nil {
		errx.Write(c, err)
		return
	}

	c.Set(middleware.ActorIDContextKey, u.ID)
	c.Set(middleware.ActorNameContextKey, u.Username)
	c.SetSameSite(http.SameSiteLaxMode)
	c.SetCookie(user.SessionCookieName, plain, int(h.svc.opts.SessionTTL.Seconds()), "/", "", h.svc.opts.CookieSecure, true)
	setSessionExpiresHeader(c, expiresAt, time.Now())
	c.JSON(http.StatusOK, gin.H{"user": user.ActorFromUser(u)})
}

func (h *Handler) RefreshSession(c *gin.Context) {
	actor := user.ActorFromContext(c)
	if actor.AuthType != "session" {
		errx.Write(c, errx.Validation("session_required", "session refresh requires a user session"))
		return
	}
	cookie, err := c.Cookie(user.SessionCookieName)
	if err != nil || strings.TrimSpace(cookie) == "" {
		errx.Write(c, errx.Unauthorized("session_expired", "session is invalid or expired"))
		return
	}
	tokenHash := user.HashToken(cookie)
	now := time.Now()
	newExpiresAt := now.Add(h.svc.opts.SessionTTL)
	extended, err := h.svc.repo.ExtendSession(c.Request.Context(), tokenHash, newExpiresAt)
	if err != nil {
		errx.Write(c, err)
		return
	}
	if !extended {
		h.svc.Invalidate(c.Request.Context(), "session:"+tokenHash)
		errx.Write(c, errx.Unauthorized("session_expired", "session is invalid or expired"))
		return
	}
	h.svc.Invalidate(c.Request.Context(), "session:"+tokenHash)
	h.svc.cache.putSession(tokenHash, actor, newExpiresAt, now)

	c.SetSameSite(http.SameSiteLaxMode)
	c.SetCookie(user.SessionCookieName, cookie, int(h.svc.opts.SessionTTL.Seconds()), "/", "", h.svc.opts.CookieSecure, true)
	setSessionExpiresHeader(c, newExpiresAt, now)
	c.JSON(http.StatusOK, gin.H{
		"expires_in": int64(h.svc.opts.SessionTTL.Seconds()),
		"expires_at": newExpiresAt.UTC().Format(time.RFC3339),
	})
}

func (h *Handler) Logout(c *gin.Context) {
	if cookie, err := c.Cookie(user.SessionCookieName); err == nil && cookie != "" {
		hash := user.HashToken(cookie)
		_ = h.svc.repo.DeleteSession(c.Request.Context(), hash)
		h.svc.Invalidate(c.Request.Context(), "session:"+hash)
	}
	c.SetCookie(user.SessionCookieName, "", -1, "/", "", h.svc.opts.CookieSecure, true)
	c.Status(http.StatusNoContent)
}

func (h *Handler) Me(c *gin.Context) {
	c.JSON(http.StatusOK, gin.H{"user": user.ActorFromContext(c)})
}

func (h *Handler) ListPublicOIDCProviders(c *gin.Context) {
	items, err := h.svc.repo.ListPublicOIDCProviders(c.Request.Context())
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func buildCallbackURL(c *gin.Context, slug string) string {
	scheme := "http"
	if c.Request.TLS != nil || strings.EqualFold(c.GetHeader("X-Forwarded-Proto"), "https") {
		scheme = "https"
	}
	return scheme + "://" + c.Request.Host + "/api/v1/auth/oidc/" + url.PathEscape(slug) + "/callback"
}

func (h *Handler) StartOIDCLogin(c *gin.Context) {
	h.startOIDCFlow(c, "oidc_login", "")
}

func (h *Handler) StartOIDCLink(c *gin.Context) {
	actor := user.ActorFromContext(c)
	if actor.AuthType != "session" {
		c.Redirect(http.StatusFound, "/account?tab=oauth2&oidc_error="+url.QueryEscape("active user session required to link OAuth2 account"))
		return
	}
	h.startOIDCFlow(c, "oidc_link", actor.ID)
}

func (h *Handler) startOIDCFlow(c *gin.Context, kind, userID string) {
	slug := strings.ToLower(strings.TrimSpace(c.Param("slug")))
	p, _, err := h.svc.repo.GetOIDCProviderBySlug(c.Request.Context(), slug)
	if err != nil || p == nil || !p.Enabled {
		h.redirectOIDCError(c, kind, "OIDC provider is unavailable or disabled")
		return
	}
	ep, err := resolveOIDCEndpoints(c.Request.Context(), *p)
	if err != nil {
		h.redirectOIDCError(c, kind, err.Error())
		return
	}
	statePlain, stateHash, err := user.NewToken()
	if err != nil {
		h.redirectOIDCError(c, kind, "failed to initialize OAuth2 state")
		return
	}
	verifier, challenge, err := generatePKCE()
	if err != nil {
		h.redirectOIDCError(c, kind, "failed to initialize PKCE challenge")
		return
	}
	if err := h.svc.repo.CreateAuthFlow(c.Request.Context(), user.AuthFlow{
		TokenHash:    stateHash,
		Kind:         kind,
		UserID:       userID,
		ProviderID:   p.ID,
		CodeVerifier: verifier,
		ExpiresAt:    time.Now().Add(10 * time.Minute),
	}); err != nil {
		h.redirectOIDCError(c, kind, "failed to persist OAuth2 state")
		return
	}

	q := url.Values{}
	q.Set("response_type", "code")
	q.Set("client_id", p.ClientID)
	q.Set("redirect_uri", buildCallbackURL(c, p.Slug))
	q.Set("scope", p.Scopes)
	q.Set("state", statePlain)
	if p.ProviderType != "github" {
		q.Set("code_challenge", challenge)
		q.Set("code_challenge_method", "S256")
	}

	sep := "?"
	if strings.Contains(ep.AuthURL, "?") {
		sep = "&"
	}
	c.Redirect(http.StatusFound, ep.AuthURL+sep+q.Encode())
}

func (h *Handler) OIDCCallback(c *gin.Context) {
	slug := strings.ToLower(strings.TrimSpace(c.Param("slug")))
	state := strings.TrimSpace(c.Query("state"))
	code := strings.TrimSpace(c.Query("code"))
	if errMsg := strings.TrimSpace(c.Query("error_description")); errMsg != "" {
		c.Redirect(http.StatusFound, "/?auth_error="+url.QueryEscape(errMsg))
		return
	}
	if errCode := strings.TrimSpace(c.Query("error")); errCode != "" {
		c.Redirect(http.StatusFound, "/?auth_error="+url.QueryEscape("OAuth2 authorization failed: "+errCode))
		return
	}
	if state == "" || code == "" {
		c.Redirect(http.StatusFound, "/?auth_error="+url.QueryEscape("missing OAuth2 code or state"))
		return
	}

	stateHash := user.HashToken(state)
	flow, err := h.svc.repo.ConsumeAuthFlow(c.Request.Context(), stateHash, "oidc_link")
	if err == nil && flow == nil {
		flow, err = h.svc.repo.ConsumeAuthFlow(c.Request.Context(), stateHash, "oidc_login")
	}
	if err != nil || flow == nil {
		c.Redirect(http.StatusFound, "/?auth_error="+url.QueryEscape("OAuth2 state expired or already used; try again"))
		return
	}

	p, sealedSecret, err := h.svc.repo.GetOIDCProviderBySlug(c.Request.Context(), slug)
	if err != nil || p == nil || !p.Enabled || p.ID != flow.ProviderID {
		h.redirectOIDCError(c, flow.Kind, "OIDC provider mismatch or disabled")
		return
	}
	clientSecret, err := h.svc.secrets.Open(sealedSecret)
	if err != nil {
		h.redirectOIDCError(c, flow.Kind, "failed to decrypt provider secret")
		return
	}
	ep, err := resolveOIDCEndpoints(c.Request.Context(), *p)
	if err != nil {
		h.redirectOIDCError(c, flow.Kind, err.Error())
		return
	}
	verifier := flow.CodeVerifier
	if p.ProviderType == "github" {
		verifier = ""
	}
	ident, err := exchangeOIDCCode(c.Request.Context(), *p, clientSecret, ep, code, buildCallbackURL(c, p.Slug), verifier)
	if err != nil {
		h.redirectOIDCError(c, flow.Kind, err.Error())
		return
	}

	if flow.Kind == "oidc_link" {
		if err := h.svc.repo.LinkUserIdentity(c.Request.Context(), flow.UserID, p.ID, ident.Subject, ident.Email, ident.Name); err != nil {
			h.redirectOIDCError(c, flow.Kind, err.Error())
			return
		}
		c.Redirect(http.StatusFound, "/account?tab=oauth2&linked="+url.QueryEscape(p.Name))
		return
	}

	u, identityID, err := h.svc.repo.FindUserByIdentity(c.Request.Context(), p.ID, ident.Subject)
	if err != nil {
		h.redirectOIDCError(c, flow.Kind, "failed looking up linked account")
		return
	}
	if u == nil {
		h.redirectOIDCError(c, flow.Kind, "No Velda account is linked to this "+p.Name+" identity. Sign in with password and connect it in My Account -> OAuth2.")
		return
	}
	if !u.Enabled {
		h.redirectOIDCError(c, flow.Kind, "This Velda account is disabled")
		return
	}

	plain, tokenHash, err := user.NewToken()
	if err != nil {
		h.redirectOIDCError(c, flow.Kind, "failed to create session")
		return
	}
	expiresAt := time.Now().Add(h.svc.opts.SessionTTL)
	if err := h.svc.repo.CreateSession(c.Request.Context(), tokenHash, u.ID, c.ClientIP(), c.Request.UserAgent(), expiresAt); err != nil {
		h.redirectOIDCError(c, flow.Kind, "failed to persist session")
		return
	}
	h.svc.repo.TouchIdentityLogin(c.Request.Context(), identityID)
	c.Set(middleware.ActorIDContextKey, u.ID)
	c.Set(middleware.ActorNameContextKey, u.Username)
	c.SetSameSite(http.SameSiteLaxMode)
	c.SetCookie(user.SessionCookieName, plain, int(h.svc.opts.SessionTTL.Seconds()), "/", "", h.svc.opts.CookieSecure, true)
	c.Redirect(http.StatusFound, "/")
}

func (h *Handler) redirectOIDCError(c *gin.Context, kind, msg string) {
	if kind == "oidc_link" {
		c.Redirect(http.StatusFound, "/account?tab=oauth2&oidc_error="+url.QueryEscape(msg))
		return
	}
	c.Redirect(http.StatusFound, "/?auth_error="+url.QueryEscape(msg))
}

func (h *Handler) ListTokens(c *gin.Context) {
	items, err := h.svc.repo.ListAPITokens(c.Request.Context())
	if err != nil {
		errx.Write(c, err)
		return
	}
	actor := user.ActorFromContext(c)
	visible := make([]user.APIToken, 0, len(items))
	for _, tok := range items {
		if actor.CanViewLevel(tok.Level) {
			visible = append(visible, tok)
		}
	}
	c.JSON(http.StatusOK, gin.H{"items": visible, "total": len(visible)})
}

func (h *Handler) CreateToken(c *gin.Context) {
	var req struct {
		Name          string   `json:"name"`
		Level         *int     `json:"level"`
		Permissions   []string `json:"permissions"`
		ExpiresInDays int      `json:"expires_in_days"`
	}
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.Name = strings.TrimSpace(req.Name)
	if len(req.Name) < 2 || len(req.Name) > 64 {
		errx.Write(c, errx.Validation("invalid_name", "token name must be 2..64 characters"))
		return
	}

	actor := user.ActorFromContext(c)
	actorLevel := actor.EffectiveLevel()
	tokLevel := actorLevel + 1
	if req.Level != nil {
		tokLevel = *req.Level
	}
	if tokLevel < 1 || !actor.CanManageLevel(tokLevel) {
		errx.Write(c, errx.Forbidden("insufficient_role_level", fmt.Sprintf("token level must be strictly lower rank (> %d)", actorLevel)))
		return
	}
	if tokLevel > user.MaxRoleLevel {
		errx.Write(c, errx.Validation("invalid_level", fmt.Sprintf("level must be between 1 and %d", user.MaxRoleLevel)))
		return
	}
	seen := make(map[string]struct{}, len(req.Permissions))
	perms := make([]string, 0, len(req.Permissions))
	for _, raw := range req.Permissions {
		p := strings.TrimSpace(raw)
		if p == "" {
			continue
		}
		if _, dup := seen[p]; dup {
			continue
		}
		if !user.IsKnownPermission(p) {
			errx.Write(c, errx.Validation("unknown_permission", fmt.Sprintf("unknown permission %q", p)))
			return
		}
		if !actor.HasPermission(p) {
			errx.Write(c, errx.Forbidden("privilege_escalation", fmt.Sprintf("cannot grant permission %q that you do not hold", p)))
			return
		}
		seen[p] = struct{}{}
		perms = append(perms, p)
	}
	if len(perms) == 0 {
		errx.Write(c, errx.Validation("empty_permissions", "select at least one permission for the API token"))
		return
	}

	apiKey, err := user.NewAPIKey()
	if err != nil {
		errx.Write(c, errx.Internal("generate api key", err))
		return
	}
	apiSecret, secretHash, err := user.NewAPISecret()
	if err != nil {
		errx.Write(c, errx.Internal("generate api secret", err))
		return
	}
	var exp *time.Time
	if req.ExpiresInDays > 0 {
		t := time.Now().UTC().Add(time.Duration(req.ExpiresInDays) * 24 * time.Hour)
		exp = &t
	}
	tok, err := h.svc.repo.CreateAPIToken(c.Request.Context(), errx.NewID("tok"), req.Name, apiKey, secretHash, tokLevel, perms, actor.Username, exp)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusCreated, gin.H{
		"token":      tok,
		"api_key":    apiKey,
		"api_secret": apiSecret,
	})
}

func (h *Handler) DeleteToken(c *gin.Context) {
	actor := user.ActorFromContext(c)
	tok, err := h.svc.repo.GetAPITokenByID(c.Request.Context(), c.Param("id"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	if !actor.CanManageLevel(tok.Level) {
		errx.Write(c, errx.Forbidden("insufficient_role_level", "cannot revoke an API token of equal or higher rank"))
		return
	}
	apiKey, err := h.svc.repo.DeleteAPIToken(c.Request.Context(), tok.ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	h.svc.Invalidate(c.Request.Context(), "token:"+apiKey)
	c.Status(http.StatusNoContent)
}
