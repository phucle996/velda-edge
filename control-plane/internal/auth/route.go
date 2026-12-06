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

	users := v1.Group("/users", mw.Admin, mw.Perm("users:manage"))
	{
		users.GET("", h.ListUsers)
		users.POST("", h.CreateUser)
		users.PUT("/:id", h.UpdateUser)
		users.POST("/:id/reset-password", h.ResetUserPassword)
		users.DELETE("/:id", h.DeleteUser)
	}

	roles := v1.Group("/roles", mw.Admin, mw.Perm("roles:manage"))
	{
		roles.GET("", h.ListRoles)
		roles.GET("/permissions", h.ListPermissions)
		roles.POST("", h.CreateRole)
		roles.PUT("/:id", h.UpdateRole)
		roles.DELETE("/:id", h.DeleteRole)
	}

	tokens := v1.Group("/auth/tokens", mw.Admin, mw.Perm("users:manage"))
	{
		tokens.GET("", h.ListTokens)
		tokens.POST("", h.CreateToken)
		tokens.DELETE("/:id", h.DeleteToken)
	}
}
