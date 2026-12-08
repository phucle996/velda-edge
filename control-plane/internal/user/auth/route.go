package auth

import (
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

func RegisterRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set) {
	h := NewHandler(svc)
	authGrp := v1.Group("/auth", middleware.WithTimeout(15*time.Second))
	{
		if svc.loginRL != nil {
			authGrp.POST("/login", svc.loginRL.Middleware(), h.Login)
			authGrp.POST("/login/mfa", svc.loginRL.Middleware(), h.VerifyMFA)
		} else {
			authGrp.POST("/login", h.Login)
			authGrp.POST("/login/mfa", h.VerifyMFA)
		}
		authGrp.POST("/logout", mw.Admin, h.Logout)
		authGrp.POST("/refresh", mw.Admin, h.RefreshSession)
		authGrp.GET("/me", mw.Admin, h.Me)

		authGrp.GET("/oidc/providers/public", h.ListPublicOIDCProviders)
		authGrp.GET("/oidc/:slug/login", h.StartOIDCLogin)
		authGrp.GET("/oidc/:slug/link", mw.Admin, h.StartOIDCLink)
		authGrp.GET("/oidc/:slug/callback", h.OIDCCallback)
	}

	tokens := v1.Group("/auth/tokens", middleware.WithTimeout(15*time.Second), mw.Admin)
	{
		tokens.GET("", svc.RequireAnyPermission("tokens:create", "tokens:delete"), h.ListTokens)
		tokens.POST("", mw.Perm("tokens:create"), h.CreateToken)
		tokens.DELETE("/:id", mw.Perm("tokens:delete"), h.DeleteToken)
	}
}
