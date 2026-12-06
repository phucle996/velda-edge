package route

import (
	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

func RegisterRoutes(v1 *gin.RouterGroup, repo *Repository, mw middleware.Set) {
	h := NewHandler(NewService(repo))
	g := v1.Group("/routes", mw.Admin)
	g.GET("", mw.Perm("routes:read"), h.List)
	g.GET("/:id", mw.Perm("routes:read"), h.Get)
	g.POST("", mw.Perm("routes:write"), h.Create)
	g.PUT("/:id", mw.Perm("routes:write"), h.Upsert)
	g.DELETE("/:id", mw.Perm("routes:write"), h.Delete)
}
