package account

import (
	"io"
	"net/http"
	"strings"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

const maxAvatarBytes = 64 << 10

type Handler struct {
	svc *Service
}

func NewHandler(svc *Service) *Handler {
	return &Handler{svc: svc}
}

func (h *Handler) UpdateMyProfile(c *gin.Context) {
	actor := user.ActorFromContext(c)
	if actor.AuthType != "session" {
		errx.Write(c, errx.Validation("session_required", "profile update requires a user session"))
		return
	}
	var req user.ProfileUpdate
	if err := user.DecodeJSON(c, &req); err != nil {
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
	c.JSON(http.StatusOK, gin.H{"user": user.ActorFromUser(u)})
}

func (h *Handler) UploadMyAvatar(c *gin.Context) {
	actor := user.ActorFromContext(c)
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
	actor := user.ActorFromContext(c)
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
	actor := user.ActorFromContext(c)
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

func (h *Handler) ChangePassword(c *gin.Context) {
	actor := user.ActorFromContext(c)
	if actor.AuthType != "session" {
		errx.Write(c, errx.Validation("session_required", "password change requires a user session"))
		return
	}
	var req struct {
		CurrentPassword string `json:"current_password"`
		NewPassword     string `json:"new_password"`
	}
	if err := user.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	if len(req.NewPassword) < 8 {
		errx.Write(c, errx.Validation("weak_password", "new password must be at least 8 characters"))
		return
	}
	userID, passHash, err := h.svc.repo.FindPasswordByUsername(c.Request.Context(), actor.Username)
	if err != nil || userID == "" {
		errx.Write(c, errx.Unauthorized("unauthorized", "user not found"))
		return
	}
	if !user.VerifyPassword(passHash, req.CurrentPassword) {
		errx.Write(c, errx.Unauthorized("invalid_password", "current password is incorrect"))
		return
	}
	newHash, err := user.HashPassword(req.NewPassword)
	if err != nil {
		errx.Write(c, errx.Internal("hash password", err))
		return
	}
	if err := h.svc.repo.UpdatePassword(c.Request.Context(), userID, newHash); err != nil {
		errx.Write(c, err)
		return
	}
	if cookie, err := c.Cookie(user.SessionCookieName); err == nil && cookie != "" {
		keepHash := user.HashToken(cookie)
		if revoked, err := h.svc.repo.DeleteOtherSessions(c.Request.Context(), userID, keepHash); err == nil {
			for _, rh := range revoked {
				h.svc.invalidate(c.Request.Context(), "session:"+rh)
			}
		}
	}
	h.svc.invalidate(c.Request.Context(), "user:"+userID)
	c.Status(http.StatusNoContent)
}

func (h *Handler) ListMySessions(c *gin.Context) {
	actor := user.ActorFromContext(c)
	if actor.AuthType != "session" {
		c.JSON(http.StatusOK, gin.H{"items": []user.SessionInfo{}, "total": 0})
		return
	}
	var currentHash string
	if cookie, err := c.Cookie(user.SessionCookieName); err == nil && cookie != "" {
		currentHash = user.HashToken(cookie)
	}
	items, err := h.svc.repo.ListUserSessions(c.Request.Context(), actor.ID, currentHash)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *Handler) RevokeMySession(c *gin.Context) {
	actor := user.ActorFromContext(c)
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
	actor := user.ActorFromContext(c)
	if actor.AuthType != "session" {
		errx.Write(c, errx.Validation("session_required", "session management requires a user session"))
		return
	}
	cookie, err := c.Cookie(user.SessionCookieName)
	if err != nil || cookie == "" {
		errx.Write(c, errx.Unauthorized("unauthorized", "missing session cookie"))
		return
	}
	revoked, err := h.svc.repo.DeleteOtherSessions(c.Request.Context(), actor.ID, user.HashToken(cookie))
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
	actor := user.ActorFromContext(c)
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
	actor := user.ActorFromContext(c)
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
	secret, err := user.GenerateTOTPSecret()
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
		"otpauth_uri": user.BuildOTPAuthURI("Velda Edge", actor.Username, secret),
	})
}

func (h *Handler) Confirm2FA(c *gin.Context) {
	actor := user.ActorFromContext(c)
	if actor.AuthType != "session" {
		errx.Write(c, errx.Validation("session_required", "2FA setup requires a user session"))
		return
	}
	var req struct {
		Code string `json:"code"`
	}
	if err := user.DecodeJSON(c, &req); err != nil {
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
	if !user.VerifyTOTPCode(secret, req.Code, time.Now()) {
		errx.Write(c, errx.Validation("invalid_totp", "verification code is invalid"))
		return
	}
	plainCodes, hashes, err := user.GenerateRecoveryCodes(8)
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
	actor := user.ActorFromContext(c)
	if actor.AuthType != "session" {
		errx.Write(c, errx.Validation("session_required", "2FA management requires a user session"))
		return
	}
	var req struct {
		CurrentPassword string `json:"current_password"`
		Code            string `json:"code"`
	}
	if err := user.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	userID, passHash, err := h.svc.repo.FindPasswordByUsername(c.Request.Context(), actor.Username)
	if err != nil || userID == "" || !user.VerifyPassword(passHash, req.CurrentPassword) {
		errx.Write(c, errx.Unauthorized("invalid_password", "current password is incorrect"))
		return
	}
	if err := h.svc.verifySecondFactor(c.Request.Context(), userID, req.Code); err != nil {
		errx.Write(c, err)
		return
	}
	if err := h.svc.repo.DisableTOTP(c.Request.Context(), userID); err != nil {
		errx.Write(c, err)
		return
	}
	h.svc.invalidate(c.Request.Context(), "user:"+userID)
	c.Status(http.StatusNoContent)
}

func (h *Handler) RegenerateRecoveryCodes(c *gin.Context) {
	actor := user.ActorFromContext(c)
	if actor.AuthType != "session" {
		errx.Write(c, errx.Validation("session_required", "2FA management requires a user session"))
		return
	}
	var req struct {
		CurrentPassword string `json:"current_password"`
		Code            string `json:"code"`
	}
	if err := user.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	userID, passHash, err := h.svc.repo.FindPasswordByUsername(c.Request.Context(), actor.Username)
	if err != nil || userID == "" || !user.VerifyPassword(passHash, req.CurrentPassword) {
		errx.Write(c, errx.Unauthorized("invalid_password", "current password is incorrect"))
		return
	}
	if err := h.svc.verifySecondFactor(c.Request.Context(), userID, req.Code); err != nil {
		errx.Write(c, err)
		return
	}
	plainCodes, hashes, err := user.GenerateRecoveryCodes(8)
	if err != nil {
		errx.Write(c, errx.Internal("generate recovery codes", err))
		return
	}
	if err := h.svc.repo.UpdateTOTPRecoveryHashes(c.Request.Context(), userID, hashes); err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"recovery_codes": plainCodes})
}

func (h *Handler) ListMyIdentities(c *gin.Context) {
	actor := user.ActorFromContext(c)
	providers, err := h.svc.repo.ListPublicOIDCProviders(c.Request.Context())
	if err != nil {
		errx.Write(c, err)
		return
	}
	var identities []user.UserIdentity
	if actor.AuthType == "session" {
		identities, err = h.svc.repo.ListUserIdentities(c.Request.Context(), actor.ID)
		if err != nil {
			errx.Write(c, err)
			return
		}
	} else {
		identities = []user.UserIdentity{}
	}
	c.JSON(http.StatusOK, gin.H{"providers": providers, "identities": identities})
}

func (h *Handler) UnlinkMyIdentity(c *gin.Context) {
	actor := user.ActorFromContext(c)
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
