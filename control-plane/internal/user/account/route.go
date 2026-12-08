package account

import (
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

func RegisterRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set) {
	h := NewHandler(svc)
	authGrp := v1.Group("/auth", middleware.WithTimeout(15*time.Second), mw.Admin)
	{
		authGrp.PUT("/me/profile", h.UpdateMyProfile)
		authGrp.GET("/me/avatar", h.GetMyAvatar)
		authGrp.PUT("/me/avatar", h.UploadMyAvatar)
		authGrp.DELETE("/me/avatar", h.DeleteMyAvatar)
		authGrp.GET("/me/sessions", h.ListMySessions)
		authGrp.DELETE("/me/sessions/:id", h.RevokeMySession)
		authGrp.POST("/me/sessions/revoke-others", h.RevokeOtherSessions)
		authGrp.GET("/me/2fa", h.Get2FAStatus)
		authGrp.POST("/me/2fa/setup", h.Start2FASetup)
		authGrp.POST("/me/2fa/confirm", h.Confirm2FA)
		authGrp.POST("/me/2fa/disable", h.Disable2FA)
		authGrp.POST("/me/2fa/recovery-codes", h.RegenerateRecoveryCodes)
		authGrp.GET("/me/identities", h.ListMyIdentities)
		authGrp.DELETE("/me/identities/:id", h.UnlinkMyIdentity)
		authGrp.POST("/change-password", h.ChangePassword)
	}
}
