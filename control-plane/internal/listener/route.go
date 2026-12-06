package listener

import (
	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

func RegisterRoutes(v1 *gin.RouterGroup, repo *Repository, mw middleware.Set) {
	h := NewHandler(NewService(repo))
	g := v1.Group("/listeners", mw.Admin)
	g.GET("", mw.Perm("listeners:read"), h.List)
	g.GET("/:id", mw.Perm("listeners:read"), h.Get)
	g.POST("", mw.Perm("listeners:write"), h.Create)
	g.PUT("/:id", mw.Perm("listeners:write"), h.Upsert)
	g.DELETE("/:id", mw.Perm("listeners:write"), h.Delete)
}
