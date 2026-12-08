package changeops

import (
	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
)

func RegisterRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set) {
	h := NewHandler(svc)
	g := v1.Group("/changes", mw.Admin)
	g.GET("/draft-diff", mw.Perm("changes:read"), h.DraftDiff)
	g.POST("/diff", mw.Perm("changes:read"), h.PayloadDiff)

	g.GET("/commits", mw.Perm("changes:read"), h.ListCommits)
	g.POST("/commits", mw.Perm("changes:commit"), h.CreateCommit)
	g.GET("/commits/:id/diff", mw.Perm("changes:read"), h.CommitDiff)
	g.DELETE("/commits/:id", mw.Perm("changes:commit"), h.DeleteCommit)

	g.GET("/prs", mw.Perm("changes:read"), h.ListPRs)
	g.POST("/prs/preview", mw.Perm("changes:read"), h.PreviewPR)
	g.GET("/prs/:id", mw.Perm("changes:read"), h.GetPR)
	g.POST("/prs", mw.Perm("changes:pr:create"), h.CreatePR)
	g.POST("/prs/:id/comments", mw.Perm("changes:pr:comment"), h.AddComment)
	g.POST("/prs/:id/approve", mw.Perm("changes:pr:review"), h.ApprovePR)
	g.POST("/prs/:id/reject", mw.Perm("changes:pr:review"), h.RejectPR)
	g.POST("/prs/:id/rebase", mw.Perm("changes:pr:create"), h.RebasePR)
	g.POST("/prs/:id/merge", mw.Perm("changes:pr:merge"), h.MergePR)

	g.GET("/discussions", mw.Perm("changes:read"), h.ListDiscussions)
	g.GET("/discussions/:id", mw.Perm("changes:read"), h.GetDiscussion)
	g.POST("/discussions", mw.Perm("changes:pr:comment"), h.CreateDiscussion)
	g.POST("/discussions/:id/comments", mw.Perm("changes:pr:comment"), h.AddDiscussionComment)
	g.POST("/discussions/:id/status", mw.Perm("changes:pr:comment"), h.SetDiscussionStatus)
}
