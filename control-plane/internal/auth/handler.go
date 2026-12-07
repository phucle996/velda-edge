package auth

import (
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"strings"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

const maxBodyBytes = 4 << 20

type Handler struct {
	svc *Service
}

func NewHandler(svc *Service) *Handler {
	return &Handler{svc: svc}
}

func decodeJSON(c *gin.Context, dst any) error {
	raw, err := io.ReadAll(io.LimitReader(c.Request.Body, maxBodyBytes+1))
	if err != nil {
		return errx.Validation("invalid_body", "failed to read request body")
	}
	if len(raw) > maxBodyBytes {
		return errx.Validation("body_too_large", "request body exceeds 4 MiB limit")
	}
	dec := json.NewDecoder(strings.NewReader(string(raw)))
	dec.DisallowUnknownFields()
	if err := dec.Decode(dst); err != nil {
		return errx.Validation("invalid_json", fmt.Sprintf("invalid JSON payload: %v", err))
	}
	if err := dec.Decode(&struct{}{}); err != io.EOF {
		return errx.Validation("invalid_json", "unexpected trailing tokens in JSON payload")
	}
	return nil
}

func (h *Handler) Login(c *gin.Context) {
	var req struct {
		Username string `json:"username"`
		Password string `json:"password"`
	}
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.Username = strings.TrimSpace(req.Username)
	u, passHash, err := h.svc.repo.FindUserByUsername(c.Request.Context(), req.Username)
	if err != nil {
		errx.Write(c, err)
		return
	}
	if u == nil || !u.Enabled || !verifyPassword(passHash, req.Password) {
		errx.Write(c, errx.Unauthorized("invalid_credentials", "invalid username or password"))
		return
	}

	if u.TOTPEnabled {
		plain, flowHash, err := newSessionToken()
		if err != nil {
			errx.Write(c, errx.Internal("generate mfa challenge", err))
			return
		}
		if err := h.svc.repo.CreateAuthFlow(c.Request.Context(), authFlow{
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

func (h *Handler) completeSessionLogin(c *gin.Context, u *User) {
	plain, tokenHash, err := newSessionToken()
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
	c.SetCookie(SessionCookieName, plain, int(h.svc.opts.SessionTTL.Seconds()), "/", "", h.svc.opts.CookieSecure, true)
	setSessionExpiresHeader(c, expiresAt, time.Now())
	c.JSON(http.StatusOK, gin.H{"user": actorFromUser(u)})
}

func (h *Handler) RefreshSession(c *gin.Context) {
	actor := ActorFromContext(c)
	if actor.AuthType != "session" {
		errx.Write(c, errx.Validation("session_required", "session refresh requires a user session"))
		return
	}
	cookie, err := c.Cookie(SessionCookieName)
	if err != nil || strings.TrimSpace(cookie) == "" {
		errx.Write(c, errx.Unauthorized("session_expired", "session is invalid or expired"))
		return
	}
	tokenHash := hashSessionToken(cookie)
	now := time.Now()
	newExpiresAt := now.Add(h.svc.opts.SessionTTL)
	extended, err := h.svc.repo.ExtendSession(c.Request.Context(), tokenHash, newExpiresAt)
	if err != nil {
		errx.Write(c, err)
		return
	}
	if !extended {
		h.svc.invalidate(c.Request.Context(), "session:"+tokenHash)
		errx.Write(c, errx.Unauthorized("session_expired", "session is invalid or expired"))
		return
	}
	h.svc.invalidate(c.Request.Context(), "session:"+tokenHash)
	h.svc.cache.putSession(tokenHash, actor, newExpiresAt, now)

	c.SetSameSite(http.SameSiteLaxMode)
	c.SetCookie(SessionCookieName, cookie, int(h.svc.opts.SessionTTL.Seconds()), "/", "", h.svc.opts.CookieSecure, true)
	setSessionExpiresHeader(c, newExpiresAt, now)
	c.JSON(http.StatusOK, gin.H{
		"expires_in": int64(h.svc.opts.SessionTTL.Seconds()),
		"expires_at": newExpiresAt.UTC().Format(time.RFC3339),
	})
}

func (h *Handler) Logout(c *gin.Context) {
	if cookie, err := c.Cookie(SessionCookieName); err == nil && cookie != "" {
		hash := hashSessionToken(cookie)
		_ = h.svc.repo.DeleteSession(c.Request.Context(), hash)
		h.svc.invalidate(c.Request.Context(), "session:"+hash)
	}
	c.SetCookie(SessionCookieName, "", -1, "/", "", h.svc.opts.CookieSecure, true)
	c.Status(http.StatusNoContent)
}

func (h *Handler) Me(c *gin.Context) {
	c.JSON(http.StatusOK, gin.H{"user": ActorFromContext(c)})
}

func (h *Handler) ChangePassword(c *gin.Context) {
	actor := ActorFromContext(c)
	if actor.AuthType != "session" {
		errx.Write(c, errx.Validation("session_required", "password change requires a user session"))
		return
	}
	var req struct {
		CurrentPassword string `json:"current_password"`
		NewPassword     string `json:"new_password"`
	}
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	if len(req.NewPassword) < 8 {
		errx.Write(c, errx.Validation("weak_password", "new password must be at least 8 characters"))
		return
	}
	u, passHash, err := h.svc.repo.FindUserByUsername(c.Request.Context(), actor.Username)
	if err != nil || u == nil {
		errx.Write(c, errx.Unauthorized("unauthorized", "user not found"))
		return
	}
	if !verifyPassword(passHash, req.CurrentPassword) {
		errx.Write(c, errx.Unauthorized("invalid_password", "current password is incorrect"))
		return
	}
	newHash, err := hashPassword(req.NewPassword)
	if err != nil {
		errx.Write(c, errx.Internal("hash password", err))
		return
	}
	f := false
	if _, err := h.svc.repo.UpdateUser(c.Request.Context(), u.ID, nil, nil, &newHash, &f); err != nil {
		errx.Write(c, err)
		return
	}
	if cookie, err := c.Cookie(SessionCookieName); err == nil && cookie != "" {
		keepHash := hashSessionToken(cookie)
		if revoked, err := h.svc.repo.DeleteOtherSessions(c.Request.Context(), u.ID, keepHash); err == nil {
			for _, rh := range revoked {
				h.svc.invalidate(c.Request.Context(), "session:"+rh)
			}
		}
	}
	h.svc.invalidate(c.Request.Context(), "user:"+u.ID)
	c.Status(http.StatusNoContent)
}

func (h *Handler) ListUsers(c *gin.Context) {
	items, err := h.svc.repo.ListUsers(c.Request.Context())
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *Handler) CreateUser(c *gin.Context) {
	var req struct {
		Username           string `json:"username"`
		Password           string `json:"password"`
		Role               string `json:"role"`
		MustChangePassword bool   `json:"must_change_password"`
	}
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.Username = strings.TrimSpace(req.Username)
	if len(req.Username) < 2 || len(req.Username) > 64 {
		errx.Write(c, errx.Validation("invalid_username", "username must be 2..64 characters"))
		return
	}
	if len(req.Password) < 8 {
		errx.Write(c, errx.Validation("weak_password", "password must be at least 8 characters"))
		return
	}
	req.Role = strings.TrimSpace(req.Role)
	if req.Role == "" {
		req.Role = "viewer"
	}
	hash, err := hashPassword(req.Password)
	if err != nil {
		errx.Write(c, errx.Internal("hash password", err))
		return
	}
	u, err := h.svc.repo.CreateUser(c.Request.Context(), errx.NewID("usr"), req.Username, hash, req.Role, req.MustChangePassword)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusCreated, u)
}

func (h *Handler) UpdateUser(c *gin.Context) {
	var req struct {
		Role               *string `json:"role"`
		Enabled            *bool   `json:"enabled"`
		Password           *string `json:"password"`
		MustChangePassword *bool   `json:"must_change_password"`
	}
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	actor := ActorFromContext(c)
	targetID := c.Param("id")
	if actor.ID == targetID && req.Enabled != nil && !*req.Enabled {
		errx.Write(c, errx.Validation("self_lockout_forbidden", "cannot disable your own account"))
		return
	}
	target, err := h.svc.repo.GetUser(c.Request.Context(), targetID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	if target.Username == "admin" {
		if req.Enabled != nil && !*req.Enabled {
			errx.Write(c, errx.Forbidden("protected_admin_forbidden", "the system admin user cannot be disabled"))
			return
		}
		if req.Role != nil && strings.TrimSpace(*req.Role) != "admin" {
			errx.Write(c, errx.Forbidden("protected_admin_forbidden", "the system admin role cannot be changed"))
			return
		}
		if req.Password != nil && *req.Password != "" {
			errx.Write(c, errx.Forbidden("protected_admin_forbidden", "the system admin password must be changed via My Account / change-password"))
			return
		}
	}
	var passHash *string
	if req.Password != nil && *req.Password != "" {
		if len(*req.Password) < 8 {
			errx.Write(c, errx.Validation("weak_password", "password must be at least 8 characters"))
			return
		}
		hashed, err := hashPassword(*req.Password)
		if err != nil {
			errx.Write(c, errx.Internal("hash password", err))
			return
		}
		passHash = &hashed
	}
	u, err := h.svc.repo.UpdateUser(c.Request.Context(), targetID, req.Role, req.Enabled, passHash, req.MustChangePassword)
	if err != nil {
		errx.Write(c, err)
		return
	}
	if (req.Enabled != nil && !*req.Enabled) || passHash != nil {
		_ = h.svc.repo.DeleteSessionsByUser(c.Request.Context(), targetID)
	}
	h.svc.invalidate(c.Request.Context(), "user:"+targetID)
	c.JSON(http.StatusOK, u)
}

func (h *Handler) DeleteUser(c *gin.Context) {
	actor := ActorFromContext(c)
	targetID := c.Param("id")
	if actor.ID == targetID {
		errx.Write(c, errx.Validation("self_lockout_forbidden", "cannot delete your own account"))
		return
	}
	target, err := h.svc.repo.GetUser(c.Request.Context(), targetID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	if target.Username == "admin" {
		errx.Write(c, errx.Forbidden("protected_admin_forbidden", "the system admin user cannot be deleted"))
		return
	}
	_ = h.svc.repo.DeleteSessionsByUser(c.Request.Context(), targetID)
	if err := h.svc.repo.DeleteUser(c.Request.Context(), targetID); err != nil {
		errx.Write(c, err)
		return
	}
	h.svc.invalidate(c.Request.Context(), "user:"+targetID)
	c.Status(http.StatusNoContent)
}

func (h *Handler) ResetUserPassword(c *gin.Context) {
	var req struct {
		Password           string `json:"password"`
		MustChangePassword bool   `json:"must_change_password"`
	}
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	if len(req.Password) < 8 {
		errx.Write(c, errx.Validation("weak_password", "password must be at least 8 characters"))
		return
	}
	targetID := c.Param("id")
	target, err := h.svc.repo.GetUser(c.Request.Context(), targetID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	if target.Username == "admin" {
		errx.Write(c, errx.Forbidden("protected_admin_forbidden", "the system admin password must be changed via My Account / change-password"))
		return
	}
	hash, err := hashPassword(req.Password)
	if err != nil {
		errx.Write(c, errx.Internal("hash password", err))
		return
	}
	u, err := h.svc.repo.UpdateUser(c.Request.Context(), targetID, nil, nil, &hash, &req.MustChangePassword)
	if err != nil {
		errx.Write(c, err)
		return
	}
	_ = h.svc.repo.DeleteSessionsByUser(c.Request.Context(), targetID)
	h.svc.invalidate(c.Request.Context(), "user:"+targetID)
	c.JSON(http.StatusOK, u)
}

func (h *Handler) ListRoles(c *gin.Context) {
	items, err := h.svc.repo.ListRoles(c.Request.Context())
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *Handler) ListPermissions(c *gin.Context) {
	c.JSON(http.StatusOK, gin.H{"items": AllPermissions})
}

func (h *Handler) CreateRole(c *gin.Context) {
	var req struct {
		Name        string   `json:"name"`
		Description string   `json:"description"`
		Permissions []string `json:"permissions"`
	}
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.Name = strings.TrimSpace(req.Name)
	if err := errx.ValidateSlugID(req.Name); err != nil {
		errx.Write(c, err)
		return
	}
	ro, err := h.svc.repo.UpsertRole(c.Request.Context(), "role_"+req.Name, req.Name, strings.TrimSpace(req.Description), req.Permissions)
	if err != nil {
		errx.Write(c, err)
		return
	}
	h.svc.invalidate(c.Request.Context(), "role:*")
	c.JSON(http.StatusCreated, ro)
}

func (h *Handler) UpdateRole(c *gin.Context) {
	var req struct {
		Name        string   `json:"name"`
		Description string   `json:"description"`
		Permissions []string `json:"permissions"`
	}
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.Name = strings.TrimSpace(req.Name)
	if err := errx.ValidateSlugID(req.Name); err != nil {
		errx.Write(c, err)
		return
	}
	ro, err := h.svc.repo.UpsertRole(c.Request.Context(), c.Param("id"), req.Name, strings.TrimSpace(req.Description), req.Permissions)
	if err != nil {
		errx.Write(c, err)
		return
	}
	h.svc.invalidate(c.Request.Context(), "role:*")
	c.JSON(http.StatusOK, ro)
}

func (h *Handler) DeleteRole(c *gin.Context) {
	if err := h.svc.repo.DeleteRole(c.Request.Context(), c.Param("id")); err != nil {
		errx.Write(c, err)
		return
	}
	h.svc.invalidate(c.Request.Context(), "role:*")
	c.Status(http.StatusNoContent)
}

func (h *Handler) ListTokens(c *gin.Context) {
	items, err := h.svc.repo.ListAPITokens(c.Request.Context())
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *Handler) CreateToken(c *gin.Context) {
	var req struct {
		Name          string `json:"name"`
		Role          string `json:"role"`
		ExpiresInDays int    `json:"expires_in_days"`
	}
	if err := decodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.Name = strings.TrimSpace(req.Name)
	if len(req.Name) < 2 || len(req.Name) > 64 {
		errx.Write(c, errx.Validation("invalid_name", "token name must be 2..64 characters"))
		return
	}
	req.Role = strings.TrimSpace(req.Role)
	if req.Role == "" {
		errx.Write(c, errx.Validation("invalid_role", "token role is required"))
		return
	}
	exists, err := h.svc.repo.RoleExists(c.Request.Context(), req.Role)
	if err != nil {
		errx.Write(c, err)
		return
	}
	if !exists {
		errx.Write(c, errx.Validation("unknown_role", fmt.Sprintf("role %q does not exist", req.Role)))
		return
	}
	plainRaw, _, err := newSessionToken()
	if err != nil {
		errx.Write(c, errx.Internal("generate api token", err))
		return
	}
	plain := "vld_tok_" + plainRaw
	prefix := plain[:16]
	tokenHash := hashSessionToken(plain)
	var exp *time.Time
	if req.ExpiresInDays > 0 {
		t := time.Now().UTC().Add(time.Duration(req.ExpiresInDays) * 24 * time.Hour)
		exp = &t
	}
	actor := ActorFromContext(c)
	tok, err := h.svc.repo.CreateAPIToken(c.Request.Context(), errx.NewID("tok"), req.Name, req.Role, prefix, tokenHash, actor.Username, exp)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusCreated, gin.H{
		"token": tok,
		"plain": plain,
	})
}

func (h *Handler) DeleteToken(c *gin.Context) {
	if err := h.svc.repo.DeleteAPIToken(c.Request.Context(), c.Param("id")); err != nil {
		errx.Write(c, err)
		return
	}
	h.svc.invalidate(c.Request.Context(), "token:*")
	c.Status(http.StatusNoContent)
}
