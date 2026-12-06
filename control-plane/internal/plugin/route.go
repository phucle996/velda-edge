package plugin

import (
	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

func RegisterRoutes(v1 *gin.RouterGroup, repo *Repository, mw middleware.Set) {
	h := NewHandler(NewService(repo))
	g := v1.Group("/plugins", mw.Admin)
	g.GET("/catalog", mw.Perm("config:read"), h.Catalog)
	g.GET("", mw.Perm("config:read"), h.List)
	g.GET("/:id", mw.Perm("config:read"), h.Get)
	g.POST("", mw.Perm("config:write"), mw.Audit, h.Create)
	g.PUT("/:id", mw.Perm("config:write"), mw.Audit, h.Upsert)
	g.DELETE("/:id", mw.Perm("config:write"), mw.Audit, h.Delete)
}
