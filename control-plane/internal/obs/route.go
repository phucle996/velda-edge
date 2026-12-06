package obs

import (
	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

func RegisterRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set) {
	h := NewHandler(svc)
	g := v1.Group("/obs", mw.Admin)
	g.GET("/connections", mw.Perm("obs:read"), h.ListConnections)
	g.POST("/connections", mw.Perm("obs:write"), mw.Audit, h.CreateConnection)
	g.PUT("/connections/:id", mw.Perm("obs:write"), mw.Audit, h.UpdateConnection)
	g.DELETE("/connections/:id", mw.Perm("obs:write"), mw.Audit, h.DeleteConnection)
	g.POST("/connections/:id/test", mw.Perm("obs:read"), h.TestConnection)
	g.POST("/metrics/query", mw.Perm("obs:read"), h.QueryMetrics)
	g.POST("/logs/query", mw.Perm("obs:read"), h.QueryLogs)
	g.POST("/traces/search", mw.Perm("obs:read"), h.SearchTraces)
}
