package rbac

import (
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

func RegisterRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set, requireAny func(perms ...string) gin.HandlerFunc) {
	h := NewHandler(svc)

	users := v1.Group("/users", middleware.WithTimeout(15*time.Second), mw.Admin)
	{
		users.GET("", mw.Perm("users:read"), h.ListUsers)
		users.POST("", mw.Perm("users:create"), h.CreateUser)
		users.PUT("/:id", requireAny("users:update", "roles:assign"), h.UpdateUser)
		users.POST("/:id/reset-password", mw.Perm("users:update"), h.ResetUserPassword)
		users.POST("/:id/reset-2fa", mw.Perm("users:update"), h.ResetUser2FA)
		users.DELETE("/:id", mw.Perm("users:delete"), h.DeleteUser)
	}

	roles := v1.Group("/roles", middleware.WithTimeout(15*time.Second), mw.Admin)
	{
		roles.GET("", requireAny("roles:read", "roles:assign"), h.ListRoles)
		roles.GET("/permissions", requireAny("roles:read", "roles:create", "roles:update", "tokens:create"), h.ListPermissions)
		roles.GET("/:id", mw.Perm("roles:update"), h.GetRole)
		roles.POST("", mw.Perm("roles:create"), h.CreateRole)
		roles.PUT("/:id", mw.Perm("roles:update"), h.UpdateRole)
		roles.DELETE("/:id", mw.Perm("roles:delete"), h.DeleteRole)
	}

	oidcGrp := v1.Group("/oidc/providers", middleware.WithTimeout(15*time.Second), mw.Admin)
	{
		oidcGrp.GET("", mw.Perm("oidc:read"), h.ListOIDCProviders)
		oidcGrp.POST("", mw.Perm("oidc:write"), h.CreateOIDCProvider)
		oidcGrp.PUT("/:id", mw.Perm("oidc:write"), h.UpdateOIDCProvider)
		oidcGrp.DELETE("/:id", mw.Perm("oidc:write"), h.DeleteOIDCProvider)
	}
}
