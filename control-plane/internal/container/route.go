package container

import (
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

func RegisterRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set) {
	h := NewHandler(svc)
	g := v1.Group("/containers", mw.Admin)
	g.GET("/artifacts", middleware.WithTimeout(10*time.Second), mw.Perm("containers:read"), h.ListArtifacts)
	g.POST("/artifacts", middleware.WithTimeout(30*time.Second), mw.Perm("containers:write"), h.UploadArtifact)
	g.GET("/artifacts/:sha256", middleware.WithTimeout(10*time.Second), mw.Perm("containers:read"), h.GetArtifact)
	g.DELETE("/artifacts/:sha256", middleware.WithTimeout(10*time.Second), mw.Perm("containers:write"), h.DeleteArtifact)
	g.POST("/import-release", middleware.WithTimeout(45*time.Second), mw.Perm("containers:write"), h.ImportGitHubRelease)
	g.POST("/simulate", middleware.WithTimeout(30*time.Second), mw.Perm("containers:read"), h.Simulate)

	v1.POST("/plugins/scripts/upload", mw.Admin, middleware.WithTimeout(30*time.Second), mw.Perm("plugins:write"), h.UploadScriptArtifact)
}

func ServeSyncArtifact(svc *Service) gin.HandlerFunc {
	return NewHandler(svc).ServeSyncArtifact
}
