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
	visible, err := h.svc.ListUsers(c.Request.Context(), user.ActorFromContext(c))
	if err != nil {
		errx.Write(c, err)
		return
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
	u, err := h.svc.CreateUser(c.Request.Context(), user.ActorFromContext(c), req.Username, req.Password, req.Role, req.MustChangePassword)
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
	var roleName *string
	if req.Role != nil {
		trimmed := strings.TrimSpace(*req.Role)
		roleName = &trimmed
	}
	if req.Password != nil && *req.Password != "" && len(*req.Password) < 8 {
		errx.Write(c, errx.Validation("weak_password", "password must be at least 8 characters"))
		return
	}
	u, err := h.svc.UpdateUser(c.Request.Context(), user.ActorFromContext(c), c.Param("id"), roleName, req.Enabled, req.Password, req.MustChangePassword)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, u)
}

func (h *Handler) DeleteUser(c *gin.Context) {
	if err := h.svc.DeleteUser(c.Request.Context(), user.ActorFromContext(c), c.Param("id")); err != nil {
		errx.Write(c, err)
		return
	}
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
	u, err := h.svc.ResetUserPassword(c.Request.Context(), user.ActorFromContext(c), c.Param("id"), req.Password, req.MustChangePassword)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, u)
}

func (h *Handler) ResetUser2FA(c *gin.Context) {
	if err := h.svc.ResetUser2FA(c.Request.Context(), user.ActorFromContext(c), c.Param("id")); err != nil {
		errx.Write(c, err)
		return
	}
	c.Status(http.StatusNoContent)
}

func (h *Handler) ListRoles(c *gin.Context) {
	visible, err := h.svc.ListRoles(c.Request.Context(), user.ActorFromContext(c))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": visible, "total": len(visible)})
}

func (h *Handler) GetRole(c *gin.Context) {
	ro, err := h.svc.GetRole(c.Request.Context(), user.ActorFromContext(c), c.Param("id"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, ro)
}

func (h *Handler) ListPermissions(c *gin.Context) {
	c.JSON(http.StatusOK, gin.H{"items": h.svc.ListPermissions(user.ActorFromContext(c))})
}

func (h *Handler) CreateRole(c *gin.Context) {
	var req struct {
		Name        string   `json:"name"`
		Description string   `json:"description"`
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
	seen := make(map[string]struct{}, len(req.Permissions))
	perms := make([]string, 0, len(req.Permissions))
	for _, p := range req.Permissions {
		p = strings.TrimSpace(p)
		if p == "" {
			continue
		}
		if !user.IsKnownPermission(p) {
			errx.Write(c, errx.Validation("unknown_permission", fmt.Sprintf("unknown permission %q", p)))
			return
		}
		if _, dup := seen[p]; dup {
			continue
		}
		seen[p] = struct{}{}
		perms = append(perms, p)
	}
	ro, err := h.svc.CreateRole(c.Request.Context(), user.ActorFromContext(c), req.Name, req.Description, perms)
	if err != nil {
		errx.Write(c, err)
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
	seen := make(map[string]struct{}, len(req.Permissions))
	perms := make([]string, 0, len(req.Permissions))
	for _, p := range req.Permissions {
		p = strings.TrimSpace(p)
		if p == "" {
			continue
		}
		if !user.IsKnownPermission(p) {
			errx.Write(c, errx.Validation("unknown_permission", fmt.Sprintf("unknown permission %q", p)))
			return
		}
		if _, dup := seen[p]; dup {
			continue
		}
		seen[p] = struct{}{}
		perms = append(perms, p)
	}
	ro, err := h.svc.UpdateRole(c.Request.Context(), user.ActorFromContext(c), c.Param("id"), req.Name, req.Description, perms)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, ro)
}

func (h *Handler) DeleteRole(c *gin.Context) {
	if err := h.svc.DeleteRole(c.Request.Context(), user.ActorFromContext(c), c.Param("id")); err != nil {
		errx.Write(c, err)
		return
	}
	c.Status(http.StatusNoContent)
}

func (h *Handler) ListOIDCProviders(c *gin.Context) {
	items, err := h.svc.ListOIDCProviders(c.Request.Context())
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
	out, err := h.svc.CreateOIDCProvider(c.Request.Context(), user.OIDCProvider{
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
	}, strings.TrimSpace(req.ClientSecret))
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
	var secretPtr *string
	if req.ClientSecret != nil && strings.TrimSpace(*req.ClientSecret) != "" {
		trimmed := strings.TrimSpace(*req.ClientSecret)
		secretPtr = &trimmed
	}
	out, err := h.svc.UpdateOIDCProvider(c.Request.Context(), c.Param("id"), user.OIDCProvider{
		Name:         req.Name,
		ProviderType: pType,
		IssuerURL:    strings.TrimSpace(req.IssuerURL),
		AuthURL:      strings.TrimSpace(req.AuthURL),
		TokenURL:     strings.TrimSpace(req.TokenURL),
		UserInfoURL:  strings.TrimSpace(req.UserInfoURL),
		ClientID:     req.ClientID,
		Scopes:       scopes,
		Enabled:      req.Enabled,
	}, secretPtr)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, out)
}

func (h *Handler) DeleteOIDCProvider(c *gin.Context) {
	if err := h.svc.DeleteOIDCProvider(c.Request.Context(), c.Param("id")); err != nil {
		errx.Write(c, err)
		return
	}
	c.Status(http.StatusNoContent)
}
