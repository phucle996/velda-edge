package changeops

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"net/http"
	"strings"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/configops"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

type Service struct {
	repo    *Repository
	syncSvc *syncbranch.Service
	cfgSvc  *configops.Service
}

func NewService(store *db.Store, syncSvc *syncbranch.Service, cfgSvc *configops.Service) *Service {
	return &Service{
		repo:    NewRepository(store, nil),
		syncSvc: syncSvc,
		cfgSvc:  cfgSvc,
	}
}

func (s *Service) SetSecrets(box *secretbox.Box) {
	if s.repo != nil {
		s.repo.SetSecrets(box)
	}
}

func (s *Service) SetDPSealer(dp *secretbox.DPSealer) {
	if s.repo != nil {
		s.repo.SetDPSealer(dp)
	}
}

func RegisterRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set) {
	g := v1.Group("/changes", mw.Admin)
	g.GET("/draft-diff", middleware.WithTimeout(15*time.Second), mw.Perm("changes:read"), svc.handleDraftDiff)
	g.POST("/diff", middleware.WithTimeout(15*time.Second), mw.Perm("changes:read"), svc.handlePayloadDiff)

	g.GET("/commits", middleware.WithTimeout(15*time.Second), mw.Perm("changes:read"), svc.handleListCommits)
	g.POST("/commits", middleware.WithTimeout(15*time.Second), mw.Perm("changes:commit"), svc.handleCreateCommit)
	g.GET("/commits/:id/diff", middleware.WithTimeout(15*time.Second), mw.Perm("changes:read"), svc.handleCommitDiff)
	g.DELETE("/commits/:id", middleware.WithTimeout(15*time.Second), mw.Perm("changes:commit"), svc.handleDeleteCommit)

	g.GET("/prs", middleware.WithTimeout(15*time.Second), mw.Perm("changes:read"), svc.handleListPRs)
	g.POST("/prs/preview", middleware.WithTimeout(20*time.Second), mw.Perm("changes:read"), svc.handlePreviewPR)
	g.GET("/prs/:id", middleware.WithTimeout(15*time.Second), mw.Perm("changes:read"), svc.handleGetPR)
	g.POST("/prs", middleware.WithTimeout(20*time.Second), mw.Perm("changes:pr:create"), svc.handleCreatePR)
	g.POST("/prs/:id/comments", middleware.WithTimeout(15*time.Second), mw.Perm("changes:pr:comment"), svc.handleAddPRComment)
	g.POST("/prs/:id/approve", middleware.WithTimeout(15*time.Second), mw.Perm("changes:pr:review"), svc.handleApprovePR)
	g.POST("/prs/:id/reject", middleware.WithTimeout(15*time.Second), mw.Perm("changes:pr:review"), svc.handleRejectPR)
	g.POST("/prs/:id/rebase", middleware.WithTimeout(20*time.Second), mw.Perm("changes:pr:create"), svc.handleRebasePR)
	g.POST("/prs/:id/merge", middleware.WithTimeout(30*time.Second), mw.Perm("changes:pr:merge"), svc.handleMergePR)

	g.GET("/discussions", middleware.WithTimeout(15*time.Second), mw.Perm("changes:read"), svc.handleListDiscussions)
	g.GET("/discussions/:id", middleware.WithTimeout(15*time.Second), mw.Perm("changes:read"), svc.handleGetDiscussion)
	g.POST("/discussions", middleware.WithTimeout(15*time.Second), mw.Perm("changes:pr:comment"), svc.handleCreateDiscussion)
	g.POST("/discussions/:id/comments", middleware.WithTimeout(15*time.Second), mw.Perm("changes:pr:comment"), svc.handleAddDiscussionComment)
	g.POST("/discussions/:id/status", middleware.WithTimeout(15*time.Second), mw.Perm("changes:pr:comment"), svc.handleSetDiscussionStatus)
}

func (s *Service) StageImportCommit(ctx context.Context, actor user.Actor, req configops.ImportRequest) (string, error) {
	mode := strings.ToLower(strings.TrimSpace(req.Mode))
	if mode == "" {
		mode = "merge"
	}
	raw, err := json.Marshal(req)
	if err != nil {
		return "", errx.Internal("marshal import commit payload", err)
	}
	cmt, err := s.createCommit(ctx, actor, fmt.Sprintf("import config bundle (mode=%s)", mode), mode, raw)
	if err != nil {
		return "", err
	}
	return cmt.ID, nil
}

func (s *Service) createCommit(ctx context.Context, actor user.Actor, message, mode string, payload json.RawMessage) (*Commit, error) {
	var parsed configops.ImportRequest
	if err := json.Unmarshal(payload, &parsed); err != nil {
		return nil, errx.Validation("invalid_payload", fmt.Sprintf("invalid declarative payload: %v", err))
	}
	parsed.Mode = mode

	if parsed.Mode == "replace" {
		for _, p := range []string{"listeners:write", "upstreams:write", "routes:write", "plugins:write", "tls:write", "etp:write"} {
			if !actor.HasPermission(p) {
				return nil, errx.Forbidden("forbidden", "missing required permission: "+p)
			}
		}
	} else {
		if (len(parsed.Listeners) > 0 || (parsed.Deletes != nil && len(parsed.Deletes.Listeners) > 0)) && !actor.HasPermission("listeners:write") {
			return nil, errx.Forbidden("forbidden", "missing required permission: listeners:write")
		}
		if (len(parsed.Upstreams) > 0 || (parsed.Deletes != nil && len(parsed.Deletes.Upstreams) > 0)) && !actor.HasPermission("upstreams:write") {
			return nil, errx.Forbidden("forbidden", "missing required permission: upstreams:write")
		}
		if (len(parsed.Routes) > 0 || (parsed.Deletes != nil && len(parsed.Deletes.Routes) > 0)) && !actor.HasPermission("routes:write") {
			return nil, errx.Forbidden("forbidden", "missing required permission: routes:write")
		}
		if (len(parsed.Plugins) > 0 || (parsed.Deletes != nil && len(parsed.Deletes.Plugins) > 0)) && !actor.HasPermission("plugins:write") {
			return nil, errx.Forbidden("forbidden", "missing required permission: plugins:write")
		}
		if (len(parsed.TLS) > 0 || (parsed.Deletes != nil && len(parsed.Deletes.TLS) > 0)) && !actor.HasPermission("tls:write") {
			return nil, errx.Forbidden("forbidden", "missing required permission: tls:write")
		}
		if (len(parsed.ETPs) > 0 || (parsed.Deletes != nil && len(parsed.Deletes.ETPs) > 0)) && !actor.HasPermission("etp:write") {
			return nil, errx.Forbidden("forbidden", "missing required permission: etp:write")
		}
	}

	canonical, _ := json.Marshal(parsed)
	sum := sha256.Sum256(canonical)
	delCount := 0
	if parsed.Deletes != nil {
		delCount = len(parsed.Deletes.Listeners) + len(parsed.Deletes.Upstreams) + len(parsed.Deletes.Routes) +
			len(parsed.Deletes.Plugins) + len(parsed.Deletes.TLS) + len(parsed.Deletes.ETPs)
	}
	summary := fmt.Sprintf("listeners=%d upstreams=%d routes=%d plugins=%d tls=%d etp=%d",
		len(parsed.Listeners), len(parsed.Upstreams), len(parsed.Routes),
		len(parsed.Plugins), len(parsed.TLS), len(parsed.ETPs))
	if delCount > 0 {
		summary += fmt.Sprintf(" deletes=%d", delCount)
	}

	baseRev := uint64(0)
	if active, err := s.syncSvc.GetActiveRelease(ctx); err == nil && active != nil {
		baseRev = active.Revision
	}

	return s.repo.InsertCommit(ctx, errx.NewUUIDv7(), actor.ID, actor.Username, baseRev, mode, message, canonical, hex.EncodeToString(sum[:]), summary)
}

func (s *Service) handleDraftDiff(c *gin.Context) {
	diff, compiled, err := computeDraftDiff(c.Request.Context(), s.syncSvc)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{
		"diff":         diff,
		"summary":      compiled.Summary,
		"content_hash": compiled.ContentHash,
	})
}

func (s *Service) handlePayloadDiff(c *gin.Context) {
	var req struct {
		Mode    string          `json:"mode"`
		Payload json.RawMessage `json:"payload"`
	}
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	diff, err := computePayloadDiff(c.Request.Context(), s.syncSvc, req.Mode, req.Payload)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, diff)
}

func (s *Service) handleListCommits(c *gin.Context) {
	author := ""
	if c.Query("mine") == "true" || c.Query("mine") == "1" {
		author = user.ActorFromContext(c).ID
	}
	unmergedOnly := c.Query("unmerged") == "true" || c.Query("unmerged") == "1"
	items, err := s.repo.ListCommits(c.Request.Context(), author, unmergedOnly)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
}

func (s *Service) handleCreateCommit(c *gin.Context) {
	var req struct {
		Message string          `json:"message"`
		Mode    string          `json:"mode"`
		Payload json.RawMessage `json:"payload"`
	}
	if err := errx.DecodeJSON(c, &req); err != nil {
		errx.Write(c, err)
		return
	}
	message := strings.TrimSpace(req.Message)
	if len(message) < 2 || len(message) > 200 {
		errx.Write(c, errx.Validation("invalid_message", "commit message must be 2..200 characters"))
		return
	}
	mode := strings.ToLower(strings.TrimSpace(req.Mode))
	if mode == "" {
		mode = "merge"
	}
	if mode != "merge" && mode != "replace" {
		errx.Write(c, errx.Validation("invalid_mode", "mode must be 'merge' or 'replace'"))
		return
	}
	item, err := s.createCommit(c.Request.Context(), user.ActorFromContext(c), message, mode, req.Payload)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusCreated, item)
}

func (s *Service) handleCommitDiff(c *gin.Context) {
	cmt, err := s.repo.GetCommit(c.Request.Context(), c.Param("id"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	diff, err := computePayloadDiff(c.Request.Context(), s.syncSvc, cmt.Mode, cmt.Payload)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusOK, diff)
}

func (s *Service) handleDeleteCommit(c *gin.Context) {
	ctx := c.Request.Context()
	actor := user.ActorFromContext(c)
	cmt, err := s.repo.GetCommit(ctx, c.Param("id"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	if cmt.MergedPRID != nil && *cmt.MergedPRID != "" {
		errx.Write(c, errx.Conflict("commit_already_merged", "cannot delete a commit that has already been merged into a release", nil))
		return
	}
	if cmt.AuthorID != actor.ID && !actor.IsAdmin() {
		errx.Write(c, errx.Forbidden("commit_owner_required", "only the commit author or an admin can delete an unmerged commit"))
		return
	}
	if err := s.repo.DeleteUnmergedCommit(ctx, cmt.ID); err != nil {
		errx.Write(c, err)
		return
	}
	c.Status(http.StatusNoContent)
}
