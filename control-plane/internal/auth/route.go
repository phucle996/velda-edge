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
			authGrp.POST("/login/mfa", svc.loginRL.Middleware(), h.VerifyMFA)
		} else {
			authGrp.POST("/login", h.Login)
			authGrp.POST("/login/mfa", h.VerifyMFA)
		}
		authGrp.POST("/logout", mw.Admin, h.Logout)
		authGrp.POST("/refresh", mw.Admin, h.RefreshSession)
		authGrp.GET("/me", mw.Admin, h.Me)
		authGrp.PUT("/me/profile", mw.Admin, h.UpdateMyProfile)
		authGrp.GET("/me/avatar", mw.Admin, h.GetMyAvatar)
		authGrp.PUT("/me/avatar", mw.Admin, h.UploadMyAvatar)
		authGrp.DELETE("/me/avatar", mw.Admin, h.DeleteMyAvatar)
		authGrp.GET("/me/sessions", mw.Admin, h.ListMySessions)
		authGrp.DELETE("/me/sessions/:id", mw.Admin, h.RevokeMySession)
		authGrp.POST("/me/sessions/revoke-others", mw.Admin, h.RevokeOtherSessions)
		authGrp.GET("/me/2fa", mw.Admin, h.Get2FAStatus)
		authGrp.POST("/me/2fa/setup", mw.Admin, h.Start2FASetup)
		authGrp.POST("/me/2fa/confirm", mw.Admin, h.Confirm2FA)
		authGrp.POST("/me/2fa/disable", mw.Admin, h.Disable2FA)
		authGrp.POST("/me/2fa/recovery-codes", mw.Admin, h.RegenerateRecoveryCodes)
		authGrp.GET("/me/identities", mw.Admin, h.ListMyIdentities)
		authGrp.DELETE("/me/identities/:id", mw.Admin, h.UnlinkMyIdentity)
		authGrp.POST("/change-password", mw.Admin, h.ChangePassword)

		authGrp.GET("/oidc/providers/public", h.ListPublicOIDCProviders)
		authGrp.GET("/oidc/:slug/login", h.StartOIDCLogin)
		authGrp.GET("/oidc/:slug/link", mw.Admin, h.StartOIDCLink)
		authGrp.GET("/oidc/:slug/callback", h.OIDCCallback)
	}

	users := v1.Group("/users", mw.Admin)
	{
		users.GET("", mw.Perm("users:read"), h.ListUsers)
		users.POST("", mw.Perm("users:create"), h.CreateUser)
		users.PUT("/:id", mw.Perm("users:update"), h.UpdateUser)
		users.POST("/:id/reset-password", mw.Perm("users:update"), h.ResetUserPassword)
		users.POST("/:id/reset-2fa", mw.Perm("users:update"), h.ResetUser2FA)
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

	oidcGrp := v1.Group("/oidc/providers", mw.Admin)
	{
		oidcGrp.GET("", mw.Perm("oidc:read"), h.ListOIDCProviders)
		oidcGrp.POST("", mw.Perm("oidc:write"), h.CreateOIDCProvider)
		oidcGrp.PUT("/:id", mw.Perm("oidc:write"), h.UpdateOIDCProvider)
		oidcGrp.DELETE("/:id", mw.Perm("oidc:write"), h.DeleteOIDCProvider)
	}
}
