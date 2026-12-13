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
	"github.com/phucle/velda-edge/control-plane/internal/etp"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

type UserResolver interface {
	ResolveUser(ctx context.Context, id string) (*user.User, error)
}

type Service struct {
	repo         *Repository
	syncSvc      *syncbranch.Service
	cfgSvc       *configops.Service
	userResolver UserResolver
}

func NewService(store *db.Store, secrets *secretbox.Box, dpSealer *secretbox.DPSealer, syncSvc *syncbranch.Service, cfgSvc *configops.Service, userResolver UserResolver) *Service {
	return &Service{
		repo:         NewRepository(store, secrets, dpSealer),
		syncSvc:      syncSvc,
		cfgSvc:       cfgSvc,
		userResolver: userResolver,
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
	g.POST("/prs/:id/rebase", middleware.WithTimeout(20*time.Second), svc.handleRebasePR)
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
		for _, p := range []string{"listeners:write", "upstreams:write", "containers:write", "routes:write", "plugins:write", "tls:write", "etp:write"} {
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
		if (len(parsed.Containers) > 0 || (parsed.Deletes != nil && len(parsed.Deletes.Containers) > 0)) && !actor.HasPermission("containers:write") {
			return nil, errx.Forbidden("forbidden", "missing required permission: containers:write")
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

	wsPrev, err := s.loadActorWorkspace(ctx, actor.ID)
	if err != nil {
		return nil, err
	}
	if err := s.validateAndNormalizeETPAccess(actor, wsPrev, &parsed); err != nil {
		return nil, err
	}
	if err := s.repo.SealResourceImport(wsPrev, &parsed); err != nil {
		return nil, err
	}

	canonical, _ := json.Marshal(parsed)
	sum := sha256.Sum256(canonical)
	delCount := 0
	if parsed.Deletes != nil {
		delCount = len(parsed.Deletes.Listeners) + len(parsed.Deletes.Upstreams) + len(parsed.Deletes.Containers) + len(parsed.Deletes.Routes) +
			len(parsed.Deletes.Plugins) + len(parsed.Deletes.TLS) + len(parsed.Deletes.ETPs)
	}
	summary := fmt.Sprintf("listeners=%d upstreams=%d containers=%d routes=%d plugins=%d tls=%d etp=%d",
		len(parsed.Listeners), len(parsed.Upstreams), len(parsed.Containers), len(parsed.Routes),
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

func (s *Service) resolveETPOwner(ctx context.Context, actor user.Actor, requestedOwnerID string) (string, int, error) {
	targetID := strings.TrimSpace(requestedOwnerID)
	if targetID == "" || targetID == actor.ID {
		return actor.ID, actor.EffectiveLevel(), nil
	}
	if s.userResolver == nil {
		return "", 0, errx.NotFound("user_not_found", fmt.Sprintf("user %q not found", targetID))
	}
	target, err := s.userResolver.ResolveUser(ctx, targetID)
	if err != nil || target == nil || !actor.CanManageLevel(target.EffectiveLevel()) {
		return "", 0, errx.NotFound("user_not_found", fmt.Sprintf("user %q not found", targetID))
	}
	return target.ID, target.EffectiveLevel(), nil
}

func (s *Service) validateAndNormalizeETPAccess(actor user.Actor, wsPrev syncbranch.WorkingDraft, parsed *configops.ImportRequest) error {
	prevETPs := make(map[string]etp.ETP, len(wsPrev.ETPs))
	for _, e := range wsPrev.ETPs {
		prevETPs[e.ID] = e
	}

	if parsed.Mode == "replace" {
		for _, e := range wsPrev.ETPs {
			if !etp.CanAccess(actor, e.OwnerID, e.OwnerLevel) {
				return errx.Forbidden("etp_replace_forbidden", "cannot use replace mode while workspace contains ETP resources outside your hierarchy")
			}
		}
	}

	if parsed.Deletes != nil {
		for _, delID := range parsed.Deletes.ETPs {
			delID = strings.TrimSpace(delID)
			if delID == "" {
				continue
			}
			if existing, ok := prevETPs[delID]; ok && !etp.CanAccess(actor, existing.OwnerID, existing.OwnerLevel) {
				return errx.NotFound("etp_not_found", fmt.Sprintf("etp %q not found", delID))
			}
		}
	}

	for i := range parsed.ETPs {
		id := strings.TrimSpace(parsed.ETPs[i].ID)
		parsed.ETPs[i].OwnerLevel = nil
		if existing, ok := prevETPs[id]; ok {
			if !etp.CanAccess(actor, existing.OwnerID, existing.OwnerLevel) {
				return errx.NotFound("etp_not_found", fmt.Sprintf("etp %q not found", id))
			}
			parsed.ETPs[i].OwnerID = existing.OwnerID
			olvl := existing.OwnerLevel
			parsed.ETPs[i].OwnerLevel = &olvl
		} else {
			parsed.ETPs[i].OwnerID = actor.ID
			olvl := actor.EffectiveLevel()
			parsed.ETPs[i].OwnerLevel = &olvl
		}
	}

	postETPs := make(map[string]etp.ETP, len(prevETPs)+len(parsed.ETPs))
	if parsed.Mode != "replace" {
		for id, e := range prevETPs {
			postETPs[id] = e
		}
		if parsed.Deletes != nil {
			for _, delID := range parsed.Deletes.ETPs {
				delete(postETPs, strings.TrimSpace(delID))
			}
		}
	}
	for _, item := range parsed.ETPs {
		id := strings.TrimSpace(item.ID)
		olvl := actor.EffectiveLevel()
		if item.OwnerLevel != nil {
			olvl = *item.OwnerLevel
		}
		postETPs[id] = etp.ETP{
			ID:         id,
			OwnerID:    item.OwnerID,
			OwnerLevel: olvl,
		}
	}

	checkETPRef := func(etpID string) error {
		etpID = strings.TrimSpace(etpID)
		if etpID == "" {
			return nil
		}
		e, ok := postETPs[etpID]
		if !ok || !etp.CanAccess(actor, e.OwnerID, e.OwnerLevel) {
			return errx.NotFound("etp_not_found", fmt.Sprintf("etp %q not found", etpID))
		}
		return nil
	}

	for _, ctr := range parsed.Containers {
		if len(ctr.Config) == 0 {
			continue
		}
		var cfg map[string]any
		if json.Unmarshal(ctr.Config, &cfg) != nil {
			continue
		}
		if rawETPs, ok := cfg["etps"].([]any); ok {
			for _, item := range rawETPs {
				if etpID, ok := item.(string); ok {
					if err := checkETPRef(etpID); err != nil {
						return err
					}
				}
			}
		}
	}

	for _, rt := range parsed.Routes {
		if err := checkETPRef(rt.ETPID); err != nil {
			return err
		}
	}

	for _, plg := range parsed.Plugins {
		for _, etpID := range extractJSONETPRefs(plg.Config) {
			if err := checkETPRef(etpID); err != nil {
				return err
			}
		}
	}

	return nil
}

func extractJSONETPRefs(raw json.RawMessage) []string {
	if len(raw) == 0 {
		return nil
	}
	var root any
	if json.Unmarshal(raw, &root) != nil {
		return nil
	}
	var out []string
	var walk func(v any)
	walk = func(v any) {
		switch x := v.(type) {
		case map[string]any:
			for k, val := range x {
				switch k {
				case "etp_id":
					if s, ok := val.(string); ok && strings.TrimSpace(s) != "" {
						out = append(out, strings.TrimSpace(s))
					}
				case "etp_ids", "etps":
					if arr, ok := val.([]any); ok {
						for _, item := range arr {
							if s, ok := item.(string); ok && strings.TrimSpace(s) != "" {
								out = append(out, strings.TrimSpace(s))
							}
						}
					}
				default:
					walk(val)
				}
			}
		case []any:
			for _, item := range x {
				walk(item)
			}
		}
	}
	walk(root)
	return out
}

func (s *Service) handleDraftDiff(c *gin.Context) {
	ctx := c.Request.Context()
	actor := user.ActorFromContext(c)
	diff, compiled, err := computeDraftDiff(ctx, s.syncSvc)
	if err != nil {
		errx.Write(c, err)
		return
	}
	filterDiffSummaryForActor(actor, diff, s.loadETPOwnerMap(ctx))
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
	ctx := c.Request.Context()
	actor := user.ActorFromContext(c)
	diff, err := computePayloadDiff(ctx, s.syncSvc, req.Mode, req.Payload)
	if err != nil {
		errx.Write(c, err)
		return
	}
	filterDiffSummaryForActor(actor, diff, s.loadETPOwnerMap(ctx))
	c.JSON(http.StatusOK, diff)
}

func (s *Service) handleListCommits(c *gin.Context) {
	ctx := c.Request.Context()
	actor := user.ActorFromContext(c)
	author := ""
	if c.Query("mine") == "true" || c.Query("mine") == "1" {
		author = actor.ID
	}
	unmergedOnly := c.Query("unmerged") == "true" || c.Query("unmerged") == "1"
	rawItems, err := s.repo.ListCommits(ctx, author, unmergedOnly)
	if err != nil {
		errx.Write(c, err)
		return
	}
	owners := s.loadETPOwnerMap(ctx)
	items := make([]Commit, 0, len(rawItems))
	for _, cm := range rawItems {
		if filtered, ok := filterCommitForActor(actor, cm, owners); ok {
			items = append(items, filtered)
		}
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
	ctx := c.Request.Context()
	actor := user.ActorFromContext(c)
	cmt, err := s.repo.GetCommit(ctx, c.Param("id"))
	if err != nil {
		errx.Write(c, err)
		return
	}
	owners := s.loadETPOwnerMap(ctx)
	filtered, ok := filterCommitForActor(actor, *cmt, owners)
	if !ok {
		errx.Write(c, errx.NotFound("commit_not_found", fmt.Sprintf("commit %q not found", c.Param("id"))))
		return
	}
	diff, err := computePayloadDiff(ctx, s.syncSvc, filtered.Mode, filtered.Payload)
	if err != nil {
		errx.Write(c, err)
		return
	}
	filterDiffSummaryForActor(actor, diff, owners)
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
