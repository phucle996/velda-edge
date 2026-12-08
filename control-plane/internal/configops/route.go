package configops

import (
	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

func RegisterRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set) {
	h := NewHandler(svc)
	g := v1.Group("/config", mw.Admin)
	g.GET("/export", mw.Perm("config:export"), h.Export)
	g.POST("/import", mw.Perm("config:import"), h.Import)
	g.POST("/rekey", mw.Perm("config:import"), h.Rekey)
}
