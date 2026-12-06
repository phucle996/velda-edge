package obs

import (
	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

func RegisterRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set) {
	h := NewHandler(svc)
	g := v1.Group("/obs", mw.Admin)
	g.GET("/connections", mw.Perm("observability:connections:read"), h.ListConnections)
	g.POST("/connections", mw.Perm("observability:connections:write"), h.CreateConnection)
	g.PUT("/connections/:id", mw.Perm("observability:connections:write"), h.UpdateConnection)
	g.DELETE("/connections/:id", mw.Perm("observability:connections:write"), h.DeleteConnection)
	g.POST("/connections/:id/test", mw.Perm("observability:connections:read"), h.TestConnection)
	g.POST("/metrics/query", mw.Perm("observability:metrics:read"), h.QueryMetrics)
	g.GET("/metrics/names", mw.Perm("observability:metrics:read"), h.ListMetricNames)
	g.POST("/logs/query", mw.Perm("observability:logs:read"), h.QueryLogs)
	g.GET("/logs/labels", mw.Perm("observability:logs:read"), h.ListLogLabels)
	g.POST("/traces/search", mw.Perm("observability:traces:read"), h.SearchTraces)
	g.GET("/traces/:traceID", mw.Perm("observability:traces:read"), h.GetTrace)
}
