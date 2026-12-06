package auth

import (
	"context"
	"io"
	"net/http"
	"net/url"
	"strings"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

const maxAvatarBytes = 64 << 10

func (h *Handler) VerifyMFA(c *gin.Context) {
	var req struct {
		MFAToken string `json:"mfa_token"`
		Code     string `json:"code"`
	}
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.MFAToken = strings.TrimSpace(req.MFAToken)
	if req.MFAToken == "" {
		errx.Write(c, errx.Unauthorized("invalid_mfa_token", "MFA session has expired; sign in again"))
		return
	}
	flow, err := h.svc.repo.ConsumeAuthFlow(c.Request.Context(), hashSessionToken(req.MFAToken), "mfa")
	if err != nil {
		errx.Write(c, err)
		return
	}
	if flow == nil {
		errx.Write(c, errx.Unauthorized("invalid_mfa_token", "MFA session has expired; sign in again"))
		return
	}
	u, err := h.svc.repo.GetUser(c.Request.Context(), flow.UserID)
	if err != nil || u == nil || !u.Enabled {
		errx.Write(c, errx.Unauthorized("unauthorized", "account unavailable"))
		return
	}
	if err := h.verifyUserSecondFactor(c.Request.Context(), u.ID, req.Code); err != nil {
		// Re-issue the MFA challenge on wrong code so the user can retry without re-entering password.
		_ = h.svc.repo.CreateAuthFlow(c.Request.Context(), *flow)
		errx.Write(c, err)
		return
	}
	h.completeSessionLogin(c, u)
}

func (h *Handler) verifyUserSecondFactor(ctx context.Context, userID, code string) error {
	sealed, enabled, hashes, err := h.svc.repo.GetTOTPState(ctx, userID)
	if err != nil {
		return err
	}
	if !enabled {
		return errx.Validation("totp_not_enabled", "2FA is not enabled for this account")
	}
	secret, err := h.svc.secrets.Open(sealed)
	if err != nil {
		return errx.Internal("decrypt totp secret", err)
	}
	if verifyTOTPCode(secret, code, time.Now()) {
		return nil
	}
	remaining, ok := consumeRecoveryCode(hashes, code)
	if !ok {
		return errx.Unauthorized("invalid_totp", "invalid 2FA code or recovery code")
	}
	return h.svc.repo.UpdateTOTPRecoveryHashes(ctx, userID, remaining)
}

func (h *Handler) UpdateMyProfile(c *gin.Context) {
	actor := ActorFromContext(c)
	if actor.AuthType != "session" {
		errx.Write(c, errx.Validation("session_required", "profile update requires a user session"))
		return
	}
	var req ProfileUpdate
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.FirstName = strings.TrimSpace(req.FirstName)
	req.LastName = strings.TrimSpace(req.LastName)
	req.Email = strings.TrimSpace(req.Email)
	req.Phone = strings.TrimSpace(req.Phone)
	req.Department = strings.TrimSpace(req.Department)
	req.Bio = strings.TrimSpace(req.Bio)

	if len(req.FirstName) > 80 || len(req.LastName) > 80 {
		errx.Write(c, errx.Validation("invalid_name", "first/last name must be at most 80 characters"))
		return
	}
	if len(req.Email) > 160 || (req.Email != "" && !strings.Contains(req.Email, "@")) {
		errx.Write(c, errx.Validation("invalid_email", "email address is invalid"))
		return
	}
	if len(req.Phone) > 40 || len(req.Department) > 100 || len(req.Bio) > 500 {
		errx.Write(c, errx.Validation("invalid_profile", "profile field exceeds maximum length"))
		return
	}

	u, err := h.svc.repo.UpdateProfile(c.Request.Context(), actor.ID, req)
	if err != nil {
		errx.Write(c, err)
		return
	}
	h.svc.invalidate(c.Request.Context(), "user:"+actor.ID)
	c.JSON(http.StatusOK, gin.H{"user": actorFromUser(u)})
}

func (h *Handler) UploadMyAvatar(c *gin.Context) {
	actor := ActorFromContext(c)
	if actor.AuthType != "session" {
		errx.Write(c, errx.Validation("session_required", "avatar upload requires a user session"))
		return
	}
	data, err := io.ReadAll(io.LimitReader(c.Request.Body, maxAvatarBytes+1))
	if err != nil || len(data) == 0 {
		errx.Write(c, errx.Validation("invalid_avatar", "empty avatar payload"))
		return
	}
	if len(data) > maxAvatarBytes {
		errx.Write(c, errx.Validation("avatar_too_large", "avatar must be at most 64 KiB"))
		return
	}
	mime := http.DetectContentType(data)
	switch mime {
	case "image/png", "image/jpeg", "image/webp":
	default:
		errx.Write(c, errx.Validation("unsupported_avatar_type", "avatar must be PNG, JPEG, or WebP"))
		return
	}
	etag, err := h.svc.repo.SetAvatar(c.Request.Context(), actor.ID, data, mime)
	if err != nil {
		errx.Write(c, err)
		return
	}
	h.svc.invalidate(c.Request.Context(), "user:"+actor.ID)
	c.JSON(http.StatusOK, gin.H{"has_avatar": true, "avatar_etag": etag})
}

func (h *Handler) DeleteMyAvatar(c *gin.Context) {
	actor := ActorFromContext(c)
	if actor.AuthType != "session" {
		errx.Write(c, errx.Validation("session_required", "avatar removal requires a user session"))
		return
	}
	if err := h.svc.repo.ClearAvatar(c.Request.Context(), actor.ID); err != nil {
		errx.Write(c, err)
		return
	}
	h.svc.invalidate(c.Request.Context(), "user:"+actor.ID)
	c.Status(http.StatusNoContent)
}

func (h *Handler) GetMyAvatar(c *gin.Context) {
	actor := ActorFromContext(c)
	data, mime, etag, err := h.svc.repo.GetAvatar(c.Request.Context(), actor.ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	quoted := `"` + etag + `"`
	c.Header("ETag", quoted)
	c.Header("Cache-Control", "private, max-age=300")
	if strings.TrimSpace(c.GetHeader("If-None-Match")) == quoted {
		c.Status(http.StatusNotModified)
		return
	}
	c.Data(http.StatusOK, mime, data)
}

func (h *Handler) ListMySessions(c *gin.Context) {
	actor := ActorFromContext(c)
	if actor.AuthType != "session" {
		c.JSON(http.StatusOK, gin.H{"items": []SessionInfo{}, "total": 0})
		return
	}
	var currentHash string
	if cookie, err := c.Cookie(SessionCookieName); err == nil && cookie != "" {
		currentHash = hashSessionToken(cookie)
	}
	items, err := h.svc.repo.ListUserSessions(c.Request.Context(), actor.ID, currentHash)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *Handler) RevokeMySession(c *gin.Context) {
	actor := ActorFromContext(c)
	if actor.AuthType != "session" {
		errx.Write(c, errx.Validation("session_required", "session management requires a user session"))
		return
	}
	tokHash, err := h.svc.repo.DeleteUserSessionByID(c.Request.Context(), actor.ID, c.Param("id"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	h.svc.invalidate(c.Request.Context(), "session:"+tokHash)
	c.Status(http.StatusNoContent)
}

func (h *Handler) RevokeOtherSessions(c *gin.Context) {
	actor := ActorFromContext(c)
	if actor.AuthType != "session" {
		errx.Write(c, errx.Validation("session_required", "session management requires a user session"))
		return
	}
	cookie, err := c.Cookie(SessionCookieName)
	if err != nil || cookie == "" {
		errx.Write(c, errx.Unauthorized("unauthorized", "missing session cookie"))
		return
	}
	revoked, err := h.svc.repo.DeleteOtherSessions(c.Request.Context(), actor.ID, hashSessionToken(cookie))
	if err != nil {
		errx.Write(c, err)
		return
	}
	for _, rh := range revoked {
		h.svc.invalidate(c.Request.Context(), "session:"+rh)
	}
	c.JSON(http.StatusOK, gin.H{"revoked": len(revoked)})
}

func (h *Handler) Get2FAStatus(c *gin.Context) {
	actor := ActorFromContext(c)
	if actor.AuthType != "session" {
		c.JSON(http.StatusOK, gin.H{"enabled": false, "recovery_codes_remaining": 0})
		return
	}
	_, enabled, hashes, err := h.svc.repo.GetTOTPState(c.Request.Context(), actor.ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{
		"enabled":                  enabled,
		"recovery_codes_remaining": len(hashes),
	})
}

func (h *Handler) Start2FASetup(c *gin.Context) {
	actor := ActorFromContext(c)
	if actor.AuthType != "session" {
		errx.Write(c, errx.Validation("session_required", "2FA setup requires a user session"))
		return
	}
	_, enabled, _, err := h.svc.repo.GetTOTPState(c.Request.Context(), actor.ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	if enabled {
		errx.Write(c, errx.Conflict("totp_already_enabled", "2FA is already enabled on this account", nil))
		return
	}
	secret, err := generateTOTPSecret()
	if err != nil {
		errx.Write(c, errx.Internal("generate totp secret", err))
		return
	}
	sealed, err := h.svc.secrets.Seal(secret)
	if err != nil {
		errx.Write(c, errx.Internal("encrypt totp secret", err))
		return
	}
	if err := h.svc.repo.SetPendingTOTPSecret(c.Request.Context(), actor.ID, sealed); err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{
		"secret":      secret,
		"otpauth_uri": buildOTPAuthURI("Velda Edge", actor.Username, secret),
	})
}

func (h *Handler) Confirm2FA(c *gin.Context) {
	actor := ActorFromContext(c)
	if actor.AuthType != "session" {
		errx.Write(c, errx.Validation("session_required", "2FA setup requires a user session"))
		return
	}
	var req struct {
		Code string `json:"code"`
	}
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	sealed, enabled, _, err := h.svc.repo.GetTOTPState(c.Request.Context(), actor.ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	if enabled {
		errx.Write(c, errx.Conflict("totp_already_enabled", "2FA is already enabled", nil))
		return
	}
	if sealed == "" {
		errx.Write(c, errx.Validation("totp_setup_required", "start 2FA setup first"))
		return
	}
	secret, err := h.svc.secrets.Open(sealed)
	if err != nil {
		errx.Write(c, errx.Internal("decrypt pending totp secret", err))
		return
	}
	if !verifyTOTPCode(secret, req.Code, time.Now()) {
		errx.Write(c, errx.Validation("invalid_totp", "verification code is invalid"))
		return
	}
	plainCodes, hashes, err := generateRecoveryCodes(8)
	if err != nil {
		errx.Write(c, errx.Internal("generate recovery codes", err))
		return
	}
	if err := h.svc.repo.EnableTOTP(c.Request.Context(), actor.ID, sealed, hashes); err != nil {
		errx.Write(c, err)
		return
	}
	h.svc.invalidate(c.Request.Context(), "user:"+actor.ID)
	c.JSON(http.StatusOK, gin.H{
		"enabled":        true,
		"recovery_codes": plainCodes,
	})
}

func (h *Handler) Disable2FA(c *gin.Context) {
	actor := ActorFromContext(c)
	if actor.AuthType != "session" {
		errx.Write(c, errx.Validation("session_required", "2FA management requires a user session"))
		return
	}
	var req struct {
		CurrentPassword string `json:"current_password"`
		Code            string `json:"code"`
	}
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	u, passHash, err := h.svc.repo.FindUserByUsername(c.Request.Context(), actor.Username)
	if err != nil || u == nil || !verifyPassword(passHash, req.CurrentPassword) {
		errx.Write(c, errx.Unauthorized("invalid_password", "current password is incorrect"))
		return
	}
	if err := h.verifyUserSecondFactor(c.Request.Context(), u.ID, req.Code); err != nil {
		errx.Write(c, err)
		return
	}
	if err := h.svc.repo.DisableTOTP(c.Request.Context(), u.ID); err != nil {
		errx.Write(c, err)
		return
	}
	h.svc.invalidate(c.Request.Context(), "user:"+u.ID)
	c.Status(http.StatusNoContent)
}

func (h *Handler) RegenerateRecoveryCodes(c *gin.Context) {
	actor := ActorFromContext(c)
	if actor.AuthType != "session" {
		errx.Write(c, errx.Validation("session_required", "2FA management requires a user session"))
		return
	}
	var req struct {
		CurrentPassword string `json:"current_password"`
		Code            string `json:"code"`
	}
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	u, passHash, err := h.svc.repo.FindUserByUsername(c.Request.Context(), actor.Username)
	if err != nil || u == nil || !verifyPassword(passHash, req.CurrentPassword) {
		errx.Write(c, errx.Unauthorized("invalid_password", "current password is incorrect"))
		return
	}
	if err := h.verifyUserSecondFactor(c.Request.Context(), u.ID, req.Code); err != nil {
		errx.Write(c, err)
		return
	}
	plainCodes, hashes, err := generateRecoveryCodes(8)
	if err != nil {
		errx.Write(c, errx.Internal("generate recovery codes", err))
		return
	}
	if err := h.svc.repo.UpdateTOTPRecoveryHashes(c.Request.Context(), u.ID, hashes); err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"recovery_codes": plainCodes})
}

func (h *Handler) ResetUser2FA(c *gin.Context) {
	targetID := c.Param("id")
	target, err := h.svc.repo.GetUser(c.Request.Context(), targetID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	if target.Username == "admin" {
		errx.Write(c, errx.Forbidden("protected_admin_forbidden", "the system admin 2FA cannot be reset from the Users table"))
		return
	}
	if err := h.svc.repo.DisableTOTP(c.Request.Context(), targetID); err != nil {
		errx.Write(c, err)
		return
	}
	h.svc.invalidate(c.Request.Context(), "user:"+targetID)
	c.Status(http.StatusNoContent)
}

func (h *Handler) ListPublicOIDCProviders(c *gin.Context) {
	items, err := h.svc.repo.ListPublicOIDCProviders(c.Request.Context())
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *Handler) ListOIDCProviders(c *gin.Context) {
	items, err := h.svc.repo.ListOIDCProviders(c.Request.Context())
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *Handler) CreateOIDCProvider(c *gin.Context) {
	var req struct {
		Slug         string `json:"slug"`
		Name         string `json:"name"`
		ProviderType string `json:"provider_type"`
		IssuerURL    string `json:"issuer_url"`
		AuthURL      string `json:"auth_url"`
		TokenURL     string `json:"token_url"`
		UserInfoURL  string `json:"userinfo_url"`
		ClientID     string `json:"client_id"`
		ClientSecret string `json:"client_secret"`
		Scopes       string `json:"scopes"`
		Enabled      *bool  `json:"enabled"`
	}
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.Slug = strings.ToLower(strings.TrimSpace(req.Slug))
	if err := errx.ValidateSlugID(req.Slug); err != nil {
		errx.Write(c, err)
		return
	}
	req.Name = strings.TrimSpace(req.Name)
	req.ClientID = strings.TrimSpace(req.ClientID)
	if len(req.Name) < 2 || len(req.Name) > 80 || req.ClientID == "" {
		errx.Write(c, errx.Validation("invalid_provider", "provider name (2..80 chars) and client_id are required"))
		return
	}
	pType := strings.ToLower(strings.TrimSpace(req.ProviderType))
	if pType == "" {
		pType = "oidc"
	}
	switch pType {
	case "oidc", "google", "github", "custom":
	default:
		errx.Write(c, errx.Validation("invalid_provider_type", "provider_type must be oidc, google, github, or custom"))
		return
	}
	if pType != "github" && strings.TrimSpace(req.IssuerURL) == "" && (strings.TrimSpace(req.AuthURL) == "" || strings.TrimSpace(req.TokenURL) == "") {
		errx.Write(c, errx.Validation("missing_endpoints", "issuer_url or explicit auth_url + token_url are required"))
		return
	}
	scopes := strings.TrimSpace(req.Scopes)
	if scopes == "" {
		if pType == "github" {
			scopes = "read:user user:email"
		} else {
			scopes = "openid profile email"
		}
	}
	enabled := true
	if req.Enabled != nil {
		enabled = *req.Enabled
	}
	sealed, err := h.svc.secrets.Seal(strings.TrimSpace(req.ClientSecret))
	if err != nil {
		errx.Write(c, errx.Internal("encrypt client secret", err))
		return
	}
	out, err := h.svc.repo.CreateOIDCProvider(c.Request.Context(), OIDCProvider{
		Slug:         req.Slug,
		Name:         req.Name,
		ProviderType: pType,
		IssuerURL:    strings.TrimSpace(req.IssuerURL),
		AuthURL:      strings.TrimSpace(req.AuthURL),
		TokenURL:     strings.TrimSpace(req.TokenURL),
		UserInfoURL:  strings.TrimSpace(req.UserInfoURL),
		ClientID:     req.ClientID,
		Scopes:       scopes,
		Enabled:      enabled,
	}, sealed)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusCreated, out)
}

func (h *Handler) UpdateOIDCProvider(c *gin.Context) {
	var req struct {
		Name         string  `json:"name"`
		ProviderType string  `json:"provider_type"`
		IssuerURL    string  `json:"issuer_url"`
		AuthURL      string  `json:"auth_url"`
		TokenURL     string  `json:"token_url"`
		UserInfoURL  string  `json:"userinfo_url"`
		ClientID     string  `json:"client_id"`
		ClientSecret *string `json:"client_secret"`
		Scopes       string  `json:"scopes"`
		Enabled      bool    `json:"enabled"`
	}
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.Name = strings.TrimSpace(req.Name)
	req.ClientID = strings.TrimSpace(req.ClientID)
	if len(req.Name) < 2 || len(req.Name) > 80 || req.ClientID == "" {
		errx.Write(c, errx.Validation("invalid_provider", "provider name and client_id are required"))
		return
	}
	pType := strings.ToLower(strings.TrimSpace(req.ProviderType))
	if pType == "" {
		pType = "oidc"
	}
	scopes := strings.TrimSpace(req.Scopes)
	if scopes == "" {
		scopes = "openid profile email"
	}
	var sealedPtr *string
	if req.ClientSecret != nil && strings.TrimSpace(*req.ClientSecret) != "" {
		sealed, err := h.svc.secrets.Seal(strings.TrimSpace(*req.ClientSecret))
		if err != nil {
			errx.Write(c, errx.Internal("encrypt client secret", err))
			return
		}
		sealedPtr = &sealed
	}
	out, err := h.svc.repo.UpdateOIDCProvider(c.Request.Context(), c.Param("id"), OIDCProvider{
		Name:         req.Name,
		ProviderType: pType,
		IssuerURL:    strings.TrimSpace(req.IssuerURL),
		AuthURL:      strings.TrimSpace(req.AuthURL),
		TokenURL:     strings.TrimSpace(req.TokenURL),
		UserInfoURL:  strings.TrimSpace(req.UserInfoURL),
		ClientID:     req.ClientID,
		Scopes:       scopes,
		Enabled:      req.Enabled,
	}, sealedPtr)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, out)
}

func (h *Handler) DeleteOIDCProvider(c *gin.Context) {
	if err := h.svc.repo.DeleteOIDCProvider(c.Request.Context(), c.Param("id")); err != nil {
		errx.Write(c, err)
		return
	}
	c.Status(http.StatusNoContent)
}

func (h *Handler) ListMyIdentities(c *gin.Context) {
	actor := ActorFromContext(c)
	providers, err := h.svc.repo.ListPublicOIDCProviders(c.Request.Context())
	if err != nil {
		errx.Write(c, err)
		return
	}
	var identities []UserIdentity
	if actor.AuthType == "session" {
		identities, err = h.svc.repo.ListUserIdentities(c.Request.Context(), actor.ID)
		if err != nil {
			errx.Write(c, err)
			return
		}
	} else {
		identities = []UserIdentity{}
	}
	c.JSON(http.StatusOK, gin.H{"providers": providers, "identities": identities})
}

func (h *Handler) UnlinkMyIdentity(c *gin.Context) {
	actor := ActorFromContext(c)
	if actor.AuthType != "session" {
		errx.Write(c, errx.Validation("session_required", "identity unlinking requires a user session"))
		return
	}
	if err := h.svc.repo.UnlinkUserIdentity(c.Request.Context(), actor.ID, c.Param("id")); err != nil {
		errx.Write(c, err)
		return
	}
	c.Status(http.StatusNoContent)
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
	actor := ActorFromContext(c)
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
	statePlain, stateHash, err := newSessionToken()
	if err != nil {
		h.redirectOIDCError(c, kind, "failed to initialize OAuth2 state")
		return
	}
	verifier, challenge, err := generatePKCE()
	if err != nil {
		h.redirectOIDCError(c, kind, "failed to initialize PKCE challenge")
		return
	}
	if err := h.svc.repo.CreateAuthFlow(c.Request.Context(), authFlow{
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

	stateHash := hashSessionToken(state)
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

	plain, tokenHash, err := newSessionToken()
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
	c.SetCookie(SessionCookieName, plain, int(h.svc.opts.SessionTTL.Seconds()), "/", "", h.svc.opts.CookieSecure, true)
	c.Redirect(http.StatusFound, "/")
}

func (h *Handler) redirectOIDCError(c *gin.Context, kind, msg string) {
	if kind == "oidc_link" {
		c.Redirect(http.StatusFound, "/account?tab=oauth2&oidc_error="+url.QueryEscape(msg))
		return
	}
	c.Redirect(http.StatusFound, "/?auth_error="+url.QueryEscape(msg))
}
