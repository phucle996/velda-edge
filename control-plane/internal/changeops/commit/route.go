package commit

import (
	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

func RegisterRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set) {
	h := NewHandler(svc)
	g := v1.Group("/changes", mw.Admin)
	g.GET("/draft-diff", mw.Perm("changes:read"), h.DraftDiff)
	g.POST("/diff", mw.Perm("changes:read"), h.PayloadDiff)

	g.GET("/commits", mw.Perm("changes:read"), h.List)
	g.POST("/commits", mw.Perm("changes:commit"), h.Create)
	g.GET("/commits/:id/diff", mw.Perm("changes:read"), h.Diff)
	g.DELETE("/commits/:id", mw.Perm("changes:commit"), h.Delete)
}
