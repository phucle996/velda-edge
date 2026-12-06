package auth

import (
	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

func RegisterRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set) {
	h := NewHandler(svc)
	authGrp := v1.Group("/auth")
	{
		authGrp.POST("/login", mw.LoginRateLimit, h.Login)
		authGrp.POST("/logout", mw.Admin, h.Logout)
		authGrp.GET("/me", mw.Admin, h.Me)
		authGrp.POST("/change-password", mw.Admin, h.ChangePassword)
	}

	users := v1.Group("/users", mw.Admin, mw.Perm("users:manage"))
	{
		users.GET("", h.ListUsers)
		users.POST("", mw.Audit, h.CreateUser)
		users.PUT("/:id", mw.Audit, h.UpdateUser)
		users.POST("/:id/reset-password", mw.Audit, h.ResetUserPassword)
		users.DELETE("/:id", mw.Audit, h.DeleteUser)
	}

	roles := v1.Group("/roles", mw.Admin, mw.Perm("roles:manage"))
	{
		roles.GET("", h.ListRoles)
		roles.GET("/permissions", h.ListPermissions)
		roles.POST("", mw.Audit, h.CreateRole)
		roles.PUT("/:id", mw.Audit, h.UpdateRole)
		roles.DELETE("/:id", mw.Audit, h.DeleteRole)
	}

	tokens := v1.Group("/auth/tokens", mw.Admin, mw.Perm("users:manage"))
	{
		tokens.GET("", h.ListTokens)
		tokens.POST("", mw.Audit, h.CreateToken)
		tokens.DELETE("/:id", mw.Audit, h.DeleteToken)
	}
}
