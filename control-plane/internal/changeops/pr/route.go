package pr

import (
	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

func RegisterRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set) {
	h := NewHandler(svc)
	g := v1.Group("/changes/prs", mw.Admin)
	g.GET("", mw.Perm("changes:read"), h.List)
	g.POST("/preview", mw.Perm("changes:read"), h.Preview)
	g.GET("/:id", mw.Perm("changes:read"), h.Get)
	g.POST("", mw.Perm("changes:pr:create"), h.Create)
	g.POST("/:id/comments", mw.Perm("changes:pr:comment"), h.AddComment)
	g.POST("/:id/approve", mw.Perm("changes:pr:review"), h.Approve)
	g.POST("/:id/reject", mw.Perm("changes:pr:review"), h.Reject)
	g.POST("/:id/rebase", mw.Perm("changes:pr:create"), h.Rebase)
	g.POST("/:id/merge", mw.Perm("changes:pr:merge"), h.Merge)
}
