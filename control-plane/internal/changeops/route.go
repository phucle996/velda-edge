package changeops

import (
	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

func RegisterRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set) {
	h := NewHandler(svc)
	g := v1.Group("/changes", mw.Admin)
	g.GET("/draft-diff", mw.Perm("config:read"), h.DraftDiff)
	g.POST("/diff", mw.Perm("config:read"), h.PayloadDiff)

	g.GET("/commits", mw.Perm("config:read"), h.ListCommits)
	g.POST("/commits", mw.Perm("change:create"), mw.Audit, h.CreateCommit)
	g.GET("/commits/:id/diff", mw.Perm("config:read"), h.CommitDiff)
	g.DELETE("/commits/:id", mw.Perm("change:create"), mw.Audit, h.DeleteCommit)

	g.GET("/prs", mw.Perm("config:read"), h.ListPRs)
	g.GET("/prs/:id", mw.Perm("config:read"), h.GetPR)
	g.POST("/prs", mw.Perm("change:create"), mw.Audit, h.CreatePR)
	g.POST("/prs/:id/comments", mw.Perm("config:read"), mw.Audit, h.AddComment)
	g.POST("/prs/:id/approve", mw.Perm("change:review"), mw.Audit, h.ApprovePR)
	g.POST("/prs/:id/reject", mw.Perm("change:review"), mw.Audit, h.RejectPR)
	g.POST("/prs/:id/merge", mw.Perm("change:merge"), mw.Audit, h.MergePR)
}
