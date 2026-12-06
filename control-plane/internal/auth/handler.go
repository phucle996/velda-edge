package auth

import (
	"net/http"
	"strings"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/httpx"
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

func (h *Handler) Logout(c *gin.Context) {
	if cookie, err := c.Cookie(SessionCookieName); err == nil && cookie != "" {
		_ = h.svc.repo.DeleteSession(c.Request.Context(), hashSessionToken(cookie))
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

func (h *Handler) ListUsers(c *gin.Context) {
	items, err := h.svc.repo.ListUsers(c.Request.Context())
	if err != nil {
		httpx.WriteError(c, err)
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

func (h *Handler) UpdateUser(c *gin.Context) {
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

func (h *Handler) DeleteUser(c *gin.Context) {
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

func (h *Handler) ResetUserPassword(c *gin.Context) {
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

func (h *Handler) ListRoles(c *gin.Context) {
	items, err := h.svc.repo.ListRoles(c.Request.Context())
	if err != nil {
		httpx.WriteError(c, err)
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

func (h *Handler) UpdateRole(c *gin.Context) {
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

func (h *Handler) DeleteRole(c *gin.Context) {
	if err := h.svc.repo.DeleteRole(c.Request.Context(), c.Param("id")); err != nil {
		httpx.WriteError(c, err)
		return
	}
	c.Status(http.StatusNoContent)
}

func (h *Handler) ListTokens(c *gin.Context) {
	items, err := h.svc.repo.ListAPITokens(c.Request.Context())
	if err != nil {
		httpx.WriteError(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (h *Handler) CreateToken(c *gin.Context) {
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

func (h *Handler) DeleteToken(c *gin.Context) {
	if err := h.svc.repo.DeleteAPIToken(c.Request.Context(), c.Param("id")); err != nil {
		httpx.WriteError(c, err)
		return
	}
	c.Status(http.StatusNoContent)
}
