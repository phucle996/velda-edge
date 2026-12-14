package obs

import (
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

func RegisterRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set) {
	h := NewHandler(svc)
	g := v1.Group("/obs", mw.Admin)
	g.GET("/connections", middleware.WithTimeout(15*time.Second), mw.Perm("observability:connections:read"), h.ListConnections)
	g.POST("/connections", middleware.WithTimeout(15*time.Second), mw.Perm("observability:connections:write"), h.CreateConnection)
	g.PUT("/connections/:id", middleware.WithTimeout(15*time.Second), mw.Perm("observability:connections:write"), h.UpdateConnection)
	g.DELETE("/connections/:id", middleware.WithTimeout(15*time.Second), mw.Perm("observability:connections:write"), h.DeleteConnection)
	g.POST("/connections/:id/test", middleware.WithTimeout(30*time.Second), mw.Perm("observability:connections:read"), h.TestConnection)
	g.POST("/metrics/query", middleware.WithTimeout(35*time.Second), mw.Perm("observability:metrics:read"), h.QueryMetrics)
	g.GET("/metrics/names", middleware.WithTimeout(20*time.Second), mw.Perm("observability:metrics:read"), h.ListMetricNames)
	g.POST("/logs/query", middleware.WithTimeout(35*time.Second), mw.Perm("observability:logs:read"), h.QueryLogs)
	g.GET("/logs/labels", middleware.WithTimeout(20*time.Second), mw.Perm("observability:logs:read"), h.ListLogLabels)
	g.POST("/traces/search", middleware.WithTimeout(35*time.Second), mw.Perm("observability:traces:read"), h.SearchTraces)
	g.GET("/traces/:traceID", middleware.WithTimeout(20*time.Second), mw.Perm("observability:traces:read"), h.GetTrace)

	alerts := g.Group("/alerts")
	alerts.GET("/summary", middleware.WithTimeout(15*time.Second), mw.Perm("observability:alerts:read"), h.GetAlertSummary)
	alerts.GET("/channels", middleware.WithTimeout(15*time.Second), mw.Perm("observability:alerts:read"), h.ListAlertChannels)
	alerts.POST("/channels", middleware.WithTimeout(15*time.Second), mw.Perm("observability:alerts:write"), h.CreateAlertChannel)
	alerts.PUT("/channels/:id", middleware.WithTimeout(15*time.Second), mw.Perm("observability:alerts:write"), h.UpdateAlertChannel)
	alerts.DELETE("/channels/:id", middleware.WithTimeout(15*time.Second), mw.Perm("observability:alerts:write"), h.DeleteAlertChannel)
	alerts.POST("/channels/:id/test", middleware.WithTimeout(20*time.Second), mw.Perm("observability:alerts:write"), h.TestAlertChannel)
	alerts.GET("/rules", middleware.WithTimeout(15*time.Second), mw.Perm("observability:alerts:read"), h.ListAlertRules)
	alerts.POST("/rules", middleware.WithTimeout(15*time.Second), mw.Perm("observability:alerts:write"), h.CreateAlertRule)
	alerts.PUT("/rules/:id", middleware.WithTimeout(15*time.Second), mw.Perm("observability:alerts:write"), h.UpdateAlertRule)
	alerts.DELETE("/rules/:id", middleware.WithTimeout(15*time.Second), mw.Perm("observability:alerts:write"), h.DeleteAlertRule)
	alerts.POST("/rules/:id/evaluate", middleware.WithTimeout(30*time.Second), mw.Perm("observability:alerts:write"), h.EvaluateAlertRule)
	alerts.POST("/rules/:id/silence", middleware.WithTimeout(15*time.Second), mw.Perm("observability:alerts:write"), h.SilenceAlertRule)
	alerts.GET("/events", middleware.WithTimeout(15*time.Second), mw.Perm("observability:alerts:read"), h.ListAlertEvents)
}
