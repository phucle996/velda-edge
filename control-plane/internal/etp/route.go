package etp

import (
	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
)

func RegisterRoutes(v1 *gin.RouterGroup, repo *Repository, secrets *secretbox.Box, mw middleware.Set) {
	h := NewHandler(NewService(repo, secrets))
	g := v1.Group("/etps", mw.Admin)
	g.GET("/catalog", mw.Perm("etp:read"), h.Catalog)
	g.GET("", mw.Perm("etp:read"), h.List)
	g.GET("/:id", mw.Perm("etp:read"), h.Get)
	g.POST("", mw.Perm("etp:write"), h.Create)
	g.PUT("/:id", mw.Perm("etp:write"), h.Upsert)
	g.DELETE("/:id", mw.Perm("etp:write"), h.Delete)
}
