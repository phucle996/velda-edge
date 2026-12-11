package copilot

import (
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

func RegisterRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set) {
	h := NewHandler(svc)
	grp := v1.Group("/copilot", mw.Admin)
	grp.GET("/config", middleware.WithTimeout(15*time.Second), h.GetSettings)
	grp.PUT("/config", middleware.WithTimeout(15*time.Second), mw.Perm("config:import"), h.UpdateSettings)
	grp.POST("/test", middleware.WithTimeout(20*time.Second), mw.Perm("config:import"), h.TestConnection)
	grp.GET("/messages", middleware.WithTimeout(15*time.Second), h.ListMessages)
	grp.DELETE("/messages", middleware.WithTimeout(15*time.Second), h.ClearMessages)
	grp.POST("/messages/:id/applied", middleware.WithTimeout(15*time.Second), h.MarkApplied)
	grp.POST("/chat", middleware.WithTimeout(65*time.Second), h.Chat)
}
