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
		users.POST("", mw.Perm("users:write"), h.CreateUser)
		users.PUT("/:id", mw.Perm("users:write"), h.UpdateUser)
		users.POST("/:id/reset-password", mw.Perm("users:write"), h.ResetUserPassword)
		users.DELETE("/:id", mw.Perm("users:write"), h.DeleteUser)
	}

	roles := v1.Group("/roles", mw.Admin)
	{
		roles.GET("", mw.Perm("roles:read"), h.ListRoles)
		roles.GET("/permissions", mw.Perm("roles:read"), h.ListPermissions)
		roles.POST("", mw.Perm("roles:write"), h.CreateRole)
		roles.PUT("/:id", mw.Perm("roles:write"), h.UpdateRole)
		roles.DELETE("/:id", mw.Perm("roles:write"), h.DeleteRole)
	}

	tokens := v1.Group("/auth/tokens", mw.Admin)
	{
		tokens.GET("", mw.Perm("tokens:read"), h.ListTokens)
		tokens.POST("", mw.Perm("tokens:write"), h.CreateToken)
		tokens.DELETE("/:id", mw.Perm("tokens:write"), h.DeleteToken)
	}
}
