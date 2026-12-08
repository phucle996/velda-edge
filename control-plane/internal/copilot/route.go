package copilot

import (
	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

func RegisterRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set) {
	h := NewHandler(svc)
	grp := v1.Group("/copilot", mw.Admin)
	grp.GET("/config", h.GetSettings)
	grp.PUT("/config", mw.Perm("config:import"), h.UpdateSettings)
	grp.POST("/test", mw.Perm("config:import"), h.TestConnection)
	grp.GET("/messages", h.ListMessages)
	grp.DELETE("/messages", h.ClearMessages)
	grp.POST("/messages/:id/applied", h.MarkApplied)
	grp.POST("/chat", h.Chat)
}
