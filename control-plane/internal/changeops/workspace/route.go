package workspace

import (
	"net/http"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/etp"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
	"github.com/phucle/velda-edge/control-plane/internal/plugin"
)

func RegisterRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set) {
	h := NewHandler(svc)

	lsn := v1.Group("/listeners", mw.Admin)
	lsn.GET("", mw.Perm("listeners:read"), h.ListListeners)
	lsn.GET("/:id", mw.Perm("listeners:read"), h.GetListener)
	lsn.POST("", mw.Perm("listeners:write"), h.CreateListener)
	lsn.PUT("/:id", mw.Perm("listeners:write"), h.UpsertListener)
	lsn.DELETE("/:id", mw.Perm("listeners:write"), h.DeleteListener)

	ups := v1.Group("/upstreams", mw.Admin)
	ups.GET("", mw.Perm("upstreams:read"), h.ListUpstreams)
	ups.GET("/:id", mw.Perm("upstreams:read"), h.GetUpstream)
	ups.POST("", mw.Perm("upstreams:write"), h.CreateUpstream)
	ups.PUT("/:id", mw.Perm("upstreams:write"), h.UpsertUpstream)
	ups.DELETE("/:id", mw.Perm("upstreams:write"), h.DeleteUpstream)

	rt := v1.Group("/routes", mw.Admin)
	rt.GET("", mw.Perm("routes:read"), h.ListRoutes)
	rt.GET("/:id", mw.Perm("routes:read"), h.GetRoute)
	rt.POST("", mw.Perm("routes:write"), h.CreateRoute)
	rt.PUT("/:id", mw.Perm("routes:write"), h.UpsertRoute)
	rt.DELETE("/:id", mw.Perm("routes:write"), h.DeleteRoute)

	plg := v1.Group("/plugins", mw.Admin)
	plg.GET("/catalog", mw.Perm("plugins:read"), func(c *gin.Context) {
		c.JSON(http.StatusOK, gin.H{"items": plugin.Catalog, "total": len(plugin.Catalog)})
	})
	plg.GET("", mw.Perm("plugins:read"), h.ListPlugins)
	plg.GET("/:id", mw.Perm("plugins:read"), h.GetPlugin)
	plg.POST("", mw.Perm("plugins:write"), h.CreatePlugin)
	plg.PUT("/:id", mw.Perm("plugins:write"), h.UpsertPlugin)
	plg.DELETE("/:id", mw.Perm("plugins:write"), h.DeletePlugin)

	tlsGrp := v1.Group("/tls", mw.Admin)
	tlsGrp.GET("", mw.Perm("tls:read"), h.ListTLS)
	tlsGrp.GET("/:id", mw.Perm("tls:read"), h.GetTLS)
	tlsGrp.POST("", mw.Perm("tls:write"), h.CreateTLS)
	tlsGrp.PUT("/:id", mw.Perm("tls:write"), h.UpsertTLS)
	tlsGrp.DELETE("/:id", mw.Perm("tls:write"), h.DeleteTLS)

	etpGrp := v1.Group("/etps", mw.Admin)
	etpGrp.GET("/catalog", mw.Perm("etp:read"), func(c *gin.Context) {
		c.JSON(http.StatusOK, gin.H{"items": etp.Catalog, "total": len(etp.Catalog)})
	})
	etpGrp.GET("", mw.Perm("etp:read"), h.ListETPs)
	etpGrp.GET("/:id", mw.Perm("etp:read"), h.GetETP)
	etpGrp.POST("", mw.Perm("etp:write"), h.CreateETP)
	etpGrp.PUT("/:id", mw.Perm("etp:write"), h.UpsertETP)
	etpGrp.DELETE("/:id", mw.Perm("etp:write"), h.DeleteETP)
}
