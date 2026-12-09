package account

import (
	"io"
	"net/http"
	"strings"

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
	var req struct {
		FirstName  string `json:"first_name"`
		LastName   string `json:"last_name"`
		Email      string `json:"email"`
		Phone      string `json:"phone"`
		Department string `json:"department"`
		Bio        string `json:"bio"`
	}
	if err := errx.DecodeJSON(c, &req); err != nil {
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

	u, err := h.svc.UpdateProfile(c.Request.Context(), actor.ID, req.FirstName, req.LastName, req.Email, req.Phone, req.Department, req.Bio)
	if err != nil {
		errx.Write(c, err)
		return
	}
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
	etag, err := h.svc.UploadAvatar(c.Request.Context(), actor.ID, data, mime)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"has_avatar": true, "avatar_etag": etag})
}

func (h *Handler) DeleteMyAvatar(c *gin.Context) {
	actor := user.ActorFromContext(c)
	if actor.AuthType != "session" {
		errx.Write(c, errx.Validation("session_required", "avatar removal requires a user session"))
		return
	}
	if err := h.svc.ClearAvatar(c.Request.Context(), actor.ID); err != nil {
		errx.Write(c, err)
		return
	}
	c.Status(http.StatusNoContent)
}

func (h *Handler) GetMyAvatar(c *gin.Context) {
	actor := user.ActorFromContext(c)
	data, mime, etag, err := h.svc.GetAvatar(c.Request.Context(), actor.ID)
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
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	if len(req.NewPassword) < 8 {
		errx.Write(c, errx.Validation("weak_password", "new password must be at least 8 characters"))
		return
	}
	cookie, _ := c.Cookie(user.SessionCookieName)
	if err := h.svc.ChangePassword(c.Request.Context(), actor.ID, req.CurrentPassword, req.NewPassword, cookie); err != nil {
		errx.Write(c, err)
		return
	}
	c.Status(http.StatusNoContent)
}

func (h *Handler) ListMySessions(c *gin.Context) {
	actor := user.ActorFromContext(c)
	if actor.AuthType != "session" {
		c.JSON(http.StatusOK, gin.H{"items": []SessionInfo{}, "total": 0})
		return
	}
	cookie, _ := c.Cookie(user.SessionCookieName)
	items, err := h.svc.ListSessions(c.Request.Context(), actor.ID, cookie)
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
	if err := h.svc.RevokeSession(c.Request.Context(), actor.ID, c.Param("id")); err != nil {
		errx.Write(c, err)
		return
	}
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
	revoked, err := h.svc.RevokeOtherSessions(c.Request.Context(), actor.ID, cookie)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"revoked": revoked})
}

func (h *Handler) Get2FAStatus(c *gin.Context) {
	actor := user.ActorFromContext(c)
	if actor.AuthType != "session" {
		c.JSON(http.StatusOK, gin.H{"enabled": false, "recovery_codes_remaining": 0})
		return
	}
	enabled, remaining, err := h.svc.Get2FAStatus(c.Request.Context(), actor.ID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{
		"enabled":                  enabled,
		"recovery_codes_remaining": remaining,
	})
}

func (h *Handler) Start2FASetup(c *gin.Context) {
	actor := user.ActorFromContext(c)
	if actor.AuthType != "session" {
		errx.Write(c, errx.Validation("session_required", "2FA setup requires a user session"))
		return
	}
	secret, uri, err := h.svc.Start2FASetup(c.Request.Context(), actor.ID, actor.Username)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{
		"secret":      secret,
		"otpauth_uri": uri,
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
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	plainCodes, err := h.svc.Confirm2FA(c.Request.Context(), actor.ID, req.Code)
	if err != nil {
		errx.Write(c, err)
		return
	}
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
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	if err := h.svc.Disable2FA(c.Request.Context(), actor.ID, req.CurrentPassword, req.Code); err != nil {
		errx.Write(c, err)
		return
	}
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
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	plainCodes, err := h.svc.RegenerateRecoveryCodes(c.Request.Context(), actor.ID, req.CurrentPassword, req.Code)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"recovery_codes": plainCodes})
}

func (h *Handler) ListMyIdentities(c *gin.Context) {
	actor := user.ActorFromContext(c)
	var userID string
	if actor.AuthType == "session" {
		userID = actor.ID
	}
	providers, identities, err := h.svc.ListIdentities(c.Request.Context(), userID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"providers": providers, "identities": identities})
}

func (h *Handler) UnlinkMyIdentity(c *gin.Context) {
	actor := user.ActorFromContext(c)
	if actor.AuthType != "session" {
		errx.Write(c, errx.Validation("session_required", "identity unlinking requires a user session"))
		return
	}
	if err := h.svc.UnlinkIdentity(c.Request.Context(), actor.ID, c.Param("id")); err != nil {
		errx.Write(c, err)
		return
	}
	c.Status(http.StatusNoContent)
}
