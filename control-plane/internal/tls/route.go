package tls

import (
	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

func RegisterRoutes(v1 *gin.RouterGroup, repo *Repository, mw middleware.Set) {
	h := NewHandler(NewService(repo))
	g := v1.Group("/tls", mw.Admin)
	g.GET("", mw.Perm("tls:read"), h.List)
	g.GET("/:id", mw.Perm("tls:read"), h.Get)
	g.POST("", mw.Perm("tls:write"), h.Create)
	g.PUT("/:id", mw.Perm("tls:write"), h.Upsert)
	g.DELETE("/:id", mw.Perm("tls:write"), h.Delete)
}
