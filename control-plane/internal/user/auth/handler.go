package auth

import (
	"crypto/subtle"
	"fmt"
	"net/http"
	"net/url"
	"os"
	"strconv"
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
	ua := c.Request.UserAgent()
	if len(ua) > 256 {
		ua = ua[:256]
	}
	res, err := h.svc.Login(c.Request.Context(), req.Username, req.Password, c.ClientIP(), ua)
	if err != nil {
		errx.Write(c, err)
		return
	}
	if res.MFARequired {
		c.JSON(http.StatusOK, gin.H{
			"mfa_required": true,
			"mfa_token":    res.MFAToken,
		})
		return
	}
	sess := res.Session
	c.Set(middleware.ActorIDContextKey, sess.Actor.ID)
	c.Set(middleware.ActorNameContextKey, sess.Actor.Username)
	c.SetSameSite(http.SameSiteLaxMode)
	c.SetCookie(user.SessionCookieName, sess.Cookie, int(h.svc.opts.SessionTTL.Seconds()), "/", "", h.svc.opts.CookieSecure, true)
	secs := max(int64(time.Until(sess.ExpiresAt).Seconds()), 0)
	c.Header(user.SessionExpiresInHeader, strconv.FormatInt(secs, 10))
	c.JSON(http.StatusOK, gin.H{"user": sess.Actor})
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
	ua := c.Request.UserAgent()
	if len(ua) > 256 {
		ua = ua[:256]
	}
	sess, err := h.svc.VerifyMFA(c.Request.Context(), req.MFAToken, req.Code, c.ClientIP(), ua)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.Set(middleware.ActorIDContextKey, sess.Actor.ID)
	c.Set(middleware.ActorNameContextKey, sess.Actor.Username)
	c.SetSameSite(http.SameSiteLaxMode)
	c.SetCookie(user.SessionCookieName, sess.Cookie, int(h.svc.opts.SessionTTL.Seconds()), "/", "", h.svc.opts.CookieSecure, true)
	secs := max(int64(time.Until(sess.ExpiresAt).Seconds()), 0)
	c.Header(user.SessionExpiresInHeader, strconv.FormatInt(secs, 10))
	c.JSON(http.StatusOK, gin.H{"user": sess.Actor})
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
	newExpiresAt, err := h.svc.RefreshSession(c.Request.Context(), actor, cookie)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.SetSameSite(http.SameSiteLaxMode)
	c.SetCookie(user.SessionCookieName, cookie, int(h.svc.opts.SessionTTL.Seconds()), "/", "", h.svc.opts.CookieSecure, true)
	secs := max(int64(time.Until(newExpiresAt).Seconds()), 0)
	c.Header(user.SessionExpiresInHeader, strconv.FormatInt(secs, 10))
	c.JSON(http.StatusOK, gin.H{
		"expires_in": int64(h.svc.opts.SessionTTL.Seconds()),
		"expires_at": newExpiresAt.UTC().Format(time.RFC3339),
	})
}

func (h *Handler) Logout(c *gin.Context) {
	if cookie, err := c.Cookie(user.SessionCookieName); err == nil && cookie != "" {
		h.svc.Logout(c.Request.Context(), cookie)
	}
	c.SetCookie(user.SessionCookieName, "", -1, "/", "", h.svc.opts.CookieSecure, true)
	c.Status(http.StatusNoContent)
}

func (h *Handler) Me(c *gin.Context) {
	c.JSON(http.StatusOK, gin.H{"user": user.ActorFromContext(c)})
}

func (h *Handler) ListPublicOIDCProviders(c *gin.Context) {
	items, err := h.svc.ListPublicOIDCProviders(c.Request.Context())
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

const oidcStateCookieName = "velda_oidc_state"

func oidcCallbackURL(c *gin.Context, slug string) (string, error) {
	if pub := strings.TrimRight(strings.TrimSpace(os.Getenv("VELDA_PUBLIC_URL")), "/"); pub != "" {
		return pub + "/api/v1/auth/oidc/" + url.PathEscape(slug) + "/callback", nil
	}
	host := strings.TrimSpace(c.Request.Host)
	if host == "" || strings.ContainsAny(host, " \t\r\n/@\\") {
		return "", errx.Validation("invalid_host", "invalid request Host header")
	}
	scheme := "http"
	if c.Request.TLS != nil {
		scheme = "https"
	} else if xf := strings.ToLower(strings.TrimSpace(c.GetHeader("X-Forwarded-Proto"))); xf == "https" {
		scheme = "https"
	}
	return scheme + "://" + host + "/api/v1/auth/oidc/" + url.PathEscape(slug) + "/callback", nil
}

func (h *Handler) StartOIDCLogin(c *gin.Context) {
	slug := strings.ToLower(strings.TrimSpace(c.Param("slug")))
	callbackURL, err := oidcCallbackURL(c, slug)
	if err != nil {
		c.Redirect(http.StatusFound, "/?auth_error="+url.QueryEscape(err.Error()))
		return
	}
	authURL, statePlain, err := h.svc.StartOIDCFlow(c.Request.Context(), slug, "oidc_login", "", callbackURL)
	if err != nil {
		c.Redirect(http.StatusFound, "/?auth_error="+url.QueryEscape(err.Error()))
		return
	}
	c.SetSameSite(http.SameSiteLaxMode)
	c.SetCookie(oidcStateCookieName, statePlain, 600, "/api/v1/auth/oidc", "", h.svc.opts.CookieSecure, true)
	c.Redirect(http.StatusFound, authURL)
}

func (h *Handler) StartOIDCLink(c *gin.Context) {
	actor := user.ActorFromContext(c)
	if actor.AuthType != "session" {
		c.Redirect(http.StatusFound, "/account?tab=oauth2&oidc_error="+url.QueryEscape("active user session required to link OAuth2 account"))
		return
	}
	slug := strings.ToLower(strings.TrimSpace(c.Param("slug")))
	callbackURL, err := oidcCallbackURL(c, slug)
	if err != nil {
		c.Redirect(http.StatusFound, "/account?tab=oauth2&oidc_error="+url.QueryEscape(err.Error()))
		return
	}
	authURL, statePlain, err := h.svc.StartOIDCFlow(c.Request.Context(), slug, "oidc_link", actor.ID, callbackURL)
	if err != nil {
		c.Redirect(http.StatusFound, "/account?tab=oauth2&oidc_error="+url.QueryEscape(err.Error()))
		return
	}
	c.SetSameSite(http.SameSiteLaxMode)
	c.SetCookie(oidcStateCookieName, statePlain, 600, "/api/v1/auth/oidc", "", h.svc.opts.CookieSecure, true)
	c.Redirect(http.StatusFound, authURL)
}

func (h *Handler) OIDCCallback(c *gin.Context) {
	slug := strings.ToLower(strings.TrimSpace(c.Param("slug")))
	state := strings.TrimSpace(c.Query("state"))
	code := strings.TrimSpace(c.Query("code"))
	cookieState, cookieErr := c.Cookie(oidcStateCookieName)
	c.SetSameSite(http.SameSiteLaxMode)
	c.SetCookie(oidcStateCookieName, "", -1, "/api/v1/auth/oidc", "", h.svc.opts.CookieSecure, true)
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
	if cookieErr != nil || subtle.ConstantTimeCompare([]byte(cookieState), []byte(state)) != 1 {
		c.Redirect(http.StatusFound, "/?auth_error="+url.QueryEscape("OAuth2 state verification failed; try signing in again"))
		return
	}
	callbackURL, err := oidcCallbackURL(c, slug)
	if err != nil {
		c.Redirect(http.StatusFound, "/?auth_error="+url.QueryEscape(err.Error()))
		return
	}
	ua := c.Request.UserAgent()
	if len(ua) > 256 {
		ua = ua[:256]
	}

	res := h.svc.CompleteOIDCCallback(c.Request.Context(), slug, state, code, callbackURL, c.ClientIP(), ua)
	if res.ErrMsg != "" {
		if res.FlowKind == "oidc_link" {
			c.Redirect(http.StatusFound, "/account?tab=oauth2&oidc_error="+url.QueryEscape(res.ErrMsg))
			return
		}
		c.Redirect(http.StatusFound, "/?auth_error="+url.QueryEscape(res.ErrMsg))
		return
	}
	if res.FlowKind == "oidc_link" {
		c.Redirect(http.StatusFound, "/account?tab=oauth2&linked="+url.QueryEscape(res.ProviderName))
		return
	}
	if res.MFARequired {
		c.Header("Cache-Control", "no-store")
		c.Redirect(http.StatusFound, "/login#mfa_token="+url.QueryEscape(res.MFAToken))
		return
	}
	c.Set(middleware.ActorIDContextKey, res.Session.Actor.ID)
	c.Set(middleware.ActorNameContextKey, res.Session.Actor.Username)
	c.SetSameSite(http.SameSiteLaxMode)
	c.SetCookie(user.SessionCookieName, res.Session.Cookie, int(h.svc.opts.SessionTTL.Seconds()), "/", "", h.svc.opts.CookieSecure, true)
	c.Redirect(http.StatusFound, "/")
}

func (h *Handler) ListTokens(c *gin.Context) {
	visible, err := h.svc.ListTokens(c.Request.Context(), user.ActorFromContext(c))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": visible, "total": len(visible)})
}

func (h *Handler) CreateToken(c *gin.Context) {
	var req struct {
		Name          string   `json:"name"`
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
		seen[p] = struct{}{}
		perms = append(perms, p)
	}
	if len(perms) == 0 {
		errx.Write(c, errx.Validation("empty_permissions", "select at least one permission for the API token"))
		return
	}

	created, err := h.svc.CreateToken(c.Request.Context(), user.ActorFromContext(c), req.Name, perms, req.ExpiresInDays)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusCreated, gin.H{
		"token":      created.Token,
		"api_key":    created.APIKey,
		"api_secret": created.APISecret,
	})
}

func (h *Handler) DeleteToken(c *gin.Context) {
	if err := h.svc.DeleteToken(c.Request.Context(), user.ActorFromContext(c), c.Param("id")); err != nil {
		errx.Write(c, err)
		return
	}
	c.Status(http.StatusNoContent)
}
