package rbac

import (
	"fmt"
	"net/http"
	"strings"
	"unicode/utf8"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

type Handler struct {
	svc *Service
}

func NewHandler(svc *Service) *Handler {
	return &Handler{svc: svc}
}

func (h *Handler) ListUsers(c *gin.Context) {
	items, err := h.svc.repo.ListUsers(c.Request.Context())
	if err != nil {
		errx.Write(c, err)
		return
	}
	actor := user.ActorFromContext(c)
	visible := make([]user.User, 0, len(items))
	for _, u := range items {
		if actor.CanViewLevel(u.EffectiveLevel()) {
			visible = append(visible, u)
		}
	}
	c.JSON(http.StatusOK, gin.H{"items": visible, "total": len(visible)})
}

func (h *Handler) CreateUser(c *gin.Context) {
	var req struct {
		Username           string `json:"username"`
		Password           string `json:"password"`
		Role               string `json:"role"`
		MustChangePassword bool   `json:"must_change_password"`
	}
	if err := errx.DecodeJSON(c, &req); err != nil {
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
	if req.Role != "" {
		actor := user.ActorFromContext(c)
		if !actor.HasPermission("roles:assign") {
			errx.Write(c, errx.Forbidden("forbidden", "missing required permission: roles:assign"))
			return
		}
		ro, err := h.svc.repo.GetRoleByName(c.Request.Context(), req.Role)
		if err != nil {
			errx.Write(c, err)
			return
		}
		if !actor.CanManageLevel(ro.Level) {
			errx.Write(c, errx.Forbidden("insufficient_role_level", "cannot assign a role of equal or higher rank"))
			return
		}
		if err := checkRolePermSubset(actor, ro.Permissions); err != nil {
			errx.Write(c, err)
			return
		}
	}
	hash, err := user.HashPassword(req.Password)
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
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	actor := user.ActorFromContext(c)
	targetID := c.Param("id")
	if actor.ID == targetID {
		errx.Write(c, errx.Forbidden("self_manage_forbidden", "manage your own account via My Account"))
		return
	}
	target, err := h.svc.repo.GetUser(c.Request.Context(), targetID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	if !actor.CanManageLevel(target.EffectiveLevel()) {
		errx.Write(c, errx.Forbidden("insufficient_role_level", "cannot modify a user of equal or higher rank"))
		return
	}
	wantsAccountUpdate := req.Enabled != nil || (req.Password != nil && *req.Password != "") || req.MustChangePassword != nil
	if wantsAccountUpdate && !actor.HasPermission("users:update") {
		errx.Write(c, errx.Forbidden("forbidden", "missing required permission: users:update"))
		return
	}
	var normalizedRole *string
	if req.Role != nil {
		trimmed := strings.TrimSpace(*req.Role)
		if trimmed != target.Role {
			if !actor.HasPermission("roles:assign") {
				errx.Write(c, errx.Forbidden("forbidden", "missing required permission: roles:assign"))
				return
			}
			if trimmed != "" {
				ro, err := h.svc.repo.GetRoleByName(c.Request.Context(), trimmed)
				if err != nil {
					errx.Write(c, err)
					return
				}
				if !actor.CanManageLevel(ro.Level) {
					errx.Write(c, errx.Forbidden("insufficient_role_level", "cannot assign a role of equal or higher rank"))
					return
				}
				if err := checkRolePermSubset(actor, ro.Permissions); err != nil {
					errx.Write(c, err)
					return
				}
			}
			normalizedRole = &trimmed
		}
	}
	var passHash *string
	if req.Password != nil && *req.Password != "" {
		if len(*req.Password) < 8 {
			errx.Write(c, errx.Validation("weak_password", "password must be at least 8 characters"))
			return
		}
		hashed, err := user.HashPassword(*req.Password)
		if err != nil {
			errx.Write(c, errx.Internal("hash password", err))
			return
		}
		passHash = &hashed
	}
	u, err := h.svc.repo.UpdateUser(c.Request.Context(), targetID, normalizedRole, req.Enabled, passHash, req.MustChangePassword)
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
	actor := user.ActorFromContext(c)
	targetID := c.Param("id")
	if actor.ID == targetID {
		errx.Write(c, errx.Forbidden("self_manage_forbidden", "cannot delete your own account"))
		return
	}
	target, err := h.svc.repo.GetUser(c.Request.Context(), targetID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	if !actor.CanManageLevel(target.EffectiveLevel()) {
		errx.Write(c, errx.Forbidden("insufficient_role_level", "cannot delete a user of equal or higher rank"))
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
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	if len(req.Password) < 8 {
		errx.Write(c, errx.Validation("weak_password", "password must be at least 8 characters"))
		return
	}
	actor := user.ActorFromContext(c)
	targetID := c.Param("id")
	target, err := h.svc.repo.GetUser(c.Request.Context(), targetID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	if !actor.CanManageLevel(target.EffectiveLevel()) {
		errx.Write(c, errx.Forbidden("insufficient_role_level", "cannot reset password for a user of equal or higher rank"))
		return
	}
	hash, err := user.HashPassword(req.Password)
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

func (h *Handler) ResetUser2FA(c *gin.Context) {
	actor := user.ActorFromContext(c)
	targetID := c.Param("id")
	target, err := h.svc.repo.GetUser(c.Request.Context(), targetID)
	if err != nil {
		errx.Write(c, err)
		return
	}
	if !actor.CanManageLevel(target.EffectiveLevel()) {
		errx.Write(c, errx.Forbidden("insufficient_role_level", "cannot reset 2FA for a user of equal or higher rank"))
		return
	}
	if err := h.svc.repo.DisableUserTOTP(c.Request.Context(), targetID); err != nil {
		errx.Write(c, err)
		return
	}
	h.svc.invalidate(c.Request.Context(), "user:"+targetID)
	c.Status(http.StatusNoContent)
}

func (h *Handler) ListRoles(c *gin.Context) {
	items, err := h.svc.repo.ListRoles(c.Request.Context())
	if err != nil {
		errx.Write(c, err)
		return
	}
	actor := user.ActorFromContext(c)
	visible := make([]user.Role, 0, len(items))
	for _, r := range items {
		if !actor.CanViewLevel(r.Level) {
			continue
		}
		r.Assignable = actor.CanManageLevel(r.Level) && checkRolePermSubset(actor, r.Permissions) == nil
		r.Permissions = nil
		visible = append(visible, r)
	}
	c.JSON(http.StatusOK, gin.H{"items": visible, "total": len(visible)})
}

func (h *Handler) GetRole(c *gin.Context) {
	actor := user.ActorFromContext(c)
	ro, err := h.svc.repo.GetRole(c.Request.Context(), c.Param("id"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	if !actor.CanManageLevel(ro.Level) {
		errx.Write(c, errx.Forbidden("insufficient_role_level", "cannot inspect or modify a role of equal or higher rank"))
		return
	}
	if err := checkRolePermSubset(actor, ro.Permissions); err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, ro)
}

func (h *Handler) ListPermissions(c *gin.Context) {
	actor := user.ActorFromContext(c)
	allowed := make([]string, 0, len(actor.Permissions))
	for _, p := range user.AllPermissions {
		if actor.HasPermission(p) {
			allowed = append(allowed, p)
		}
	}
	c.JSON(http.StatusOK, gin.H{"items": allowed})
}

func checkRolePermSubset(actor user.Actor, perms []string) error {
	for _, p := range perms {
		p = strings.TrimSpace(p)
		if p == "" {
			continue
		}
		if !user.IsKnownPermission(p) {
			return errx.Validation("unknown_permission", fmt.Sprintf("unknown permission %q", p))
		}
		if !actor.HasPermission(p) {
			return errx.Forbidden("privilege_escalation", fmt.Sprintf("cannot assign permission %q that you do not hold", p))
		}
	}
	return nil
}

func (h *Handler) CreateRole(c *gin.Context) {
	var req struct {
		Name        string   `json:"name"`
		Description string   `json:"description"`
		Level       *int     `json:"level"`
		Permissions []string `json:"permissions"`
	}
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.Name = strings.TrimSpace(req.Name)
	if err := errx.ValidateSlugID(req.Name); err != nil {
		errx.Write(c, err)
		return
	}
	req.Description = strings.TrimSpace(req.Description)
	if utf8.RuneCountInString(req.Description) > 256 {
		errx.Write(c, errx.Validation("description_too_long", "description must be at most 256 characters"))
		return
	}
	actor := user.ActorFromContext(c)
	actorLevel := actor.EffectiveLevel()
	level := actorLevel + 1
	if req.Level != nil {
		level = *req.Level
	}
	if level < 1 || !actor.CanManageLevel(level) {
		errx.Write(c, errx.Forbidden("insufficient_role_level", fmt.Sprintf("role level must be strictly lower rank (> %d)", actorLevel)))
		return
	}
	if level > user.MaxRoleLevel {
		errx.Write(c, errx.Validation("invalid_level", fmt.Sprintf("level must be between 1 and %d", user.MaxRoleLevel)))
		return
	}
	if err := checkRolePermSubset(actor, req.Permissions); err != nil {
		errx.Write(c, err)
		return
	}
	ro, err := h.svc.repo.CreateRole(c.Request.Context(), "role_"+req.Name, req.Name, req.Description, level, req.Permissions)
	if err != nil {
		errx.Write(c, err)
		return
	}
	h.svc.invalidate(c.Request.Context(), "role:*")
	ro.Permissions = nil
	c.JSON(http.StatusCreated, ro)
}

func (h *Handler) UpdateRole(c *gin.Context) {
	var req struct {
		Name        string   `json:"name"`
		Description string   `json:"description"`
		Level       *int     `json:"level"`
		Permissions []string `json:"permissions"`
	}
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	req.Name = strings.TrimSpace(req.Name)
	if err := errx.ValidateSlugID(req.Name); err != nil {
		errx.Write(c, err)
		return
	}
	req.Description = strings.TrimSpace(req.Description)
	if utf8.RuneCountInString(req.Description) > 256 {
		errx.Write(c, errx.Validation("description_too_long", "description must be at most 256 characters"))
		return
	}
	actor := user.ActorFromContext(c)
	existing, err := h.svc.repo.GetRole(c.Request.Context(), c.Param("id"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	if !actor.CanManageLevel(existing.Level) {
		errx.Write(c, errx.Forbidden("insufficient_role_level", "cannot modify a role of equal or higher rank"))
		return
	}
	if err := checkRolePermSubset(actor, existing.Permissions); err != nil {
		errx.Write(c, err)
		return
	}
	nextLevel := existing.Level
	if req.Level != nil {
		nextLevel = *req.Level
	}
	if nextLevel < 1 || !actor.CanManageLevel(nextLevel) {
		errx.Write(c, errx.Forbidden("insufficient_role_level", fmt.Sprintf("role level must be strictly lower rank (> %d)", actor.EffectiveLevel())))
		return
	}
	if nextLevel > user.MaxRoleLevel {
		errx.Write(c, errx.Validation("invalid_level", fmt.Sprintf("level must be between 1 and %d", user.MaxRoleLevel)))
		return
	}
	if err := checkRolePermSubset(actor, req.Permissions); err != nil {
		errx.Write(c, err)
		return
	}
	ro, err := h.svc.repo.UpdateRole(c.Request.Context(), existing.ID, req.Name, req.Description, nextLevel, req.Permissions)
	if err != nil {
		errx.Write(c, err)
		return
	}
	h.svc.invalidate(c.Request.Context(), "role:*")
	ro.Permissions = nil
	c.JSON(http.StatusOK, ro)
}

func (h *Handler) DeleteRole(c *gin.Context) {
	actor := user.ActorFromContext(c)
	existing, err := h.svc.repo.GetRole(c.Request.Context(), c.Param("id"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	if !actor.CanManageLevel(existing.Level) {
		errx.Write(c, errx.Forbidden("insufficient_role_level", "cannot delete a role of equal or higher rank"))
		return
	}
	if err := checkRolePermSubset(actor, existing.Permissions); err != nil {
		errx.Write(c, err)
		return
	}
	if err := h.svc.repo.DeleteRole(c.Request.Context(), existing.ID); err != nil {
		errx.Write(c, err)
		return
	}
	h.svc.invalidate(c.Request.Context(), "role:*")
	c.Status(http.StatusNoContent)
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
	if err := errx.DecodeJSON(c, &req); err != nil {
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
	out, err := h.svc.repo.CreateOIDCProvider(c.Request.Context(), user.OIDCProvider{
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
	if err := errx.DecodeJSON(c, &req); err != nil {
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
	out, err := h.svc.repo.UpdateOIDCProvider(c.Request.Context(), c.Param("id"), user.OIDCProvider{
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
