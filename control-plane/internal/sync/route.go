package sync

import (
	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

func RegisterSyncRoutes(r *gin.Engine, svc *Service, syncAuth gin.HandlerFunc) {
	h := NewHandler(svc)
	r.GET("/healthz", h.SyncHealth)
	r.GET("/metrics", h.Metrics)
	r.GET("/api/v1/sync/snapshot", syncAuth, h.Snapshot)
}

func RegisterAdminRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set) {
	h := NewHandler(svc)
	v1.GET("/sync/status", mw.Admin, mw.Perm("releases:read"), h.Status)
	v1.GET("/sync/nodes", mw.Admin, mw.Perm("releases:read"), h.ListNodes)
	v1.POST("/sync/validate", mw.Admin, mw.Perm("config:validate"), h.Validate)

	rels := v1.Group("/releases", mw.Admin)
	rels.GET("", mw.Perm("releases:read"), h.ListReleases)
	rels.GET("/:revision", mw.Perm("releases:read"), h.GetRelease)
	rels.POST("/:revision/rollback", mw.Perm("releases:rollback"), h.RollbackRelease)
}
