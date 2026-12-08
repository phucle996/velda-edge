package discussion

import (
	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

func RegisterRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set) {
	h := NewHandler(svc)
	g := v1.Group("/changes/discussions", mw.Admin)
	g.GET("", mw.Perm("changes:read"), h.List)
	g.GET("/:id", mw.Perm("changes:read"), h.Get)
	g.POST("", mw.Perm("changes:pr:comment"), h.Create)
	g.POST("/:id/comments", mw.Perm("changes:pr:comment"), h.AddComment)
	g.POST("/:id/status", mw.Perm("changes:pr:comment"), h.SetStatus)
}
