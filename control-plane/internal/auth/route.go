package auth

import (
	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

func RegisterRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set) {
	h := NewHandler(svc)
	authGrp := v1.Group("/auth")
	{
		if svc.loginRL != nil {
			authGrp.POST("/login", svc.loginRL.Middleware(), h.Login)
		} else {
			authGrp.POST("/login", h.Login)
		}
		authGrp.POST("/logout", mw.Admin, h.Logout)
		authGrp.GET("/me", mw.Admin, h.Me)
		authGrp.POST("/change-password", mw.Admin, h.ChangePassword)
	}

	users := v1.Group("/users", mw.Admin)
	{
		users.GET("", mw.Perm("users:read"), h.ListUsers)
		users.POST("", mw.Perm("users:create"), h.CreateUser)
		users.PUT("/:id", mw.Perm("users:update"), h.UpdateUser)
		users.POST("/:id/reset-password", mw.Perm("users:update"), h.ResetUserPassword)
		users.DELETE("/:id", mw.Perm("users:delete"), h.DeleteUser)
	}

	roles := v1.Group("/roles", mw.Admin)
	{
		roles.GET("", svc.requireAnyPermission("roles:read", "users:create", "users:update", "tokens:create"), h.ListRoles)
		roles.GET("/permissions", svc.requireAnyPermission("roles:read", "roles:create", "roles:update"), h.ListPermissions)
		roles.POST("", mw.Perm("roles:create"), h.CreateRole)
		roles.PUT("/:id", mw.Perm("roles:update"), h.UpdateRole)
		roles.DELETE("/:id", mw.Perm("roles:delete"), h.DeleteRole)
	}

	tokens := v1.Group("/auth/tokens", mw.Admin)
	{
		tokens.GET("", svc.requireAnyPermission("tokens:create", "tokens:delete"), h.ListTokens)
		tokens.POST("", mw.Perm("tokens:create"), h.CreateToken)
		tokens.DELETE("/:id", mw.Perm("tokens:delete"), h.DeleteToken)
	}
}
