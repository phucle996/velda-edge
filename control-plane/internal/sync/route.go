package sync

import (
	"context"
	"net/http"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

func RegisterSyncRoutes(r *gin.Engine, svc *Service, syncAuth gin.HandlerFunc) {
	h := NewHandler(svc)
	r.GET("/healthz", func(c *gin.Context) {
		pingCtx, cancel := context.WithTimeout(c.Request.Context(), 2*time.Second)
		defer cancel()
		if !svc.Healthy(pingCtx) {
			c.Status(http.StatusServiceUnavailable)
			return
		}
		c.Status(http.StatusOK)
	})
	r.GET("/metrics", middleware.WithTimeout(5*time.Second), h.Metrics)
	r.GET("/api/v1/sync/snapshot", middleware.WithTimeout(15*time.Second), syncAuth, h.Snapshot)
}

func RegisterSyncArtifactRoute(r *gin.Engine, syncAuth gin.HandlerFunc, handler gin.HandlerFunc) {
	r.GET("/api/v1/sync/artifacts/:sha256", middleware.WithTimeout(30*time.Second), syncAuth, handler)
}

func RegisterAdminRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set, requireAny func(perms ...string) gin.HandlerFunc) {
	h := NewHandler(svc)
	readReleases := mw.Perm("releases:read")
	if requireAny != nil {
		readReleases = requireAny("releases:read", "releases:sync")
	}
	v1.GET("/sync/status", middleware.WithTimeout(15*time.Second), mw.Admin, readReleases, h.Status)
	v1.POST("/sync/validate", middleware.WithTimeout(20*time.Second), mw.Admin, mw.Perm("config:validate"), h.Validate)

	rels := v1.Group("/releases", mw.Admin)
	rels.GET("", middleware.WithTimeout(15*time.Second), readReleases, h.ListReleases)
	rels.GET("/:revision", middleware.WithTimeout(15*time.Second), readReleases, h.GetRelease)
	rels.POST("/:revision/rollback", middleware.WithTimeout(25*time.Second), mw.Perm("releases:rollback"), h.RollbackRelease)
}
