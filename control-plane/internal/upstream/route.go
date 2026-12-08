package upstream

import (
	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
)

func RegisterRoutes(v1 *gin.RouterGroup, repo *Repository, secrets *secretbox.Box, mw middleware.Set) {
	h := NewHandler(NewService(repo, secrets))
	g := v1.Group("/upstreams", mw.Admin)
	g.GET("", mw.Perm("upstreams:read"), h.List)
	g.GET("/:id", mw.Perm("upstreams:read"), h.Get)
	g.POST("", mw.Perm("upstreams:write"), h.Create)
	g.PUT("/:id", mw.Perm("upstreams:write"), h.Upsert)
	g.DELETE("/:id", mw.Perm("upstreams:write"), h.Delete)
}
