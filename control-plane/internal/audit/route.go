package audit

import (
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

func RegisterRoutes(v1 *gin.RouterGroup, repo *Repository, mw middleware.Set) {
	h := NewHandler(repo)
	v1.GET("/audit-logs", middleware.WithTimeout(15*time.Second), mw.Admin, mw.Perm("audit:read"), h.List)
}
