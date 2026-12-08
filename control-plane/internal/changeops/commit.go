package changeops

import (
	"context"
	"crypto/sha256"
	"database/sql"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"sort"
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
	store   *db.Store
	syncSvc *syncbranch.Service
	cfgSvc  *configops.Service
	secrets *secretbox.Box
}

func NewService(store *db.Store, syncSvc *syncbranch.Service, cfgSvc *configops.Service) *Service {
	return &Service{store: store, syncSvc: syncSvc, cfgSvc: cfgSvc}
}

func (s *Service) SetSecrets(box *secretbox.Box) {
	s.secrets = box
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

func checkPayloadWritePerms(actor user.Actor, parsed configops.ImportRequest) error {
	check := func(perm string) error {
		if !actor.HasPermission(perm) {
			return errx.Forbidden("forbidden", "missing required permission: "+perm)
		}
		return nil
	}
	if parsed.Mode == "replace" {
		for _, p := range []string{"listeners:write", "upstreams:write", "routes:write", "plugins:write", "tls:write", "etp:write"} {
			if err := check(p); err != nil {
				return err
			}
		}
		return nil
	}
	if len(parsed.Listeners) > 0 || (parsed.Deletes != nil && len(parsed.Deletes.Listeners) > 0) {
		if err := check("listeners:write"); err != nil {
			return err
		}
	}
	if len(parsed.Upstreams) > 0 || (parsed.Deletes != nil && len(parsed.Deletes.Upstreams) > 0) {
		if err := check("upstreams:write"); err != nil {
			return err
		}
	}
	if len(parsed.Routes) > 0 || (parsed.Deletes != nil && len(parsed.Deletes.Routes) > 0) {
		if err := check("routes:write"); err != nil {
			return err
		}
	}
	if len(parsed.Plugins) > 0 || (parsed.Deletes != nil && len(parsed.Deletes.Plugins) > 0) {
		if err := check("plugins:write"); err != nil {
			return err
		}
	}
	if len(parsed.TLS) > 0 || (parsed.Deletes != nil && len(parsed.Deletes.TLS) > 0) {
		if err := check("tls:write"); err != nil {
			return err
		}
	}
	if len(parsed.ETPs) > 0 || (parsed.Deletes != nil && len(parsed.Deletes.ETPs) > 0) {
		if err := check("etp:write"); err != nil {
			return err
		}
	}
	return nil
}

func (s *Service) createCommit(ctx context.Context, actor user.Actor, message, mode string, payload json.RawMessage) (*Commit, error) {
	message = strings.TrimSpace(message)
	if len(message) < 2 || len(message) > 200 {
		return nil, errx.Validation("invalid_message", "commit message must be 2..200 characters")
	}
	mode = strings.ToLower(strings.TrimSpace(mode))
	if mode == "" {
		mode = "merge"
	}
	if mode != "merge" && mode != "replace" {
		return nil, errx.Validation("invalid_mode", "mode must be 'merge' or 'replace'")
	}
	var parsed configops.ImportRequest
	if err := json.Unmarshal(payload, &parsed); err != nil {
		return nil, errx.Validation("invalid_payload", fmt.Sprintf("invalid declarative payload: %v", err))
	}
	parsed.Mode = mode
	if err := checkPayloadWritePerms(actor, parsed); err != nil {
		return nil, err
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

	var c Commit
	err := s.store.QueryRow(ctx, `
		INSERT INTO change_commits (id, author_id, author_name, base_revision, mode, message, payload_json, payload_hash, summary)
		VALUES (?,?,?,?,?,?,?,?,?)
		RETURNING id, author_id, author_name, base_revision, mode, message, payload_json, payload_hash, summary, merged_pr_id, created_at
	`, errx.NewID("cmt"), actor.ID, actor.Username, baseRev, mode, message, string(canonical), hex.EncodeToString(sum[:]), summary).Scan(
		&c.ID, &c.AuthorID, &c.AuthorName, &c.BaseRevision, &c.Mode, &c.Message,
		db.ScanJSON(&c.Payload), &c.PayloadHash, &c.Summary, &c.MergedPRID, db.ScanTime(&c.CreatedAt),
	)
	if err != nil {
		return nil, errx.Internal("create commit", err)
	}
	c.Payload = secretbox.RedactJSON(c.Payload, secretbox.AllConfigSecretKeys())
	return &c, nil
}

func (s *Service) listCommits(ctx context.Context, authorID string, unmergedOnly bool) ([]Commit, error) {
	unmergedFlag := 0
	if unmergedOnly {
		unmergedFlag = 1
	}
	rows, err := s.store.Query(ctx, `
		SELECT id, author_id, author_name, base_revision, mode, message, payload_json, payload_hash, summary, merged_pr_id, created_at
		FROM change_commits
		WHERE (? = '' OR author_id = ?)
		  AND (? = 0 OR merged_pr_id IS NULL)
		ORDER BY created_at DESC LIMIT 200
	`, authorID, authorID, unmergedFlag)
	if err != nil {
		return nil, errx.Internal("list commits", err)
	}
	defer func() { _ = rows.Close() }()
	var out []Commit
	for rows.Next() {
		var c Commit
		if err := rows.Scan(
			&c.ID, &c.AuthorID, &c.AuthorName, &c.BaseRevision, &c.Mode, &c.Message,
			db.ScanJSON(&c.Payload), &c.PayloadHash, &c.Summary, &c.MergedPRID, db.ScanTime(&c.CreatedAt),
		); err != nil {
			return nil, errx.Internal("scan commit", err)
		}
		c.Payload = secretbox.RedactJSON(c.Payload, secretbox.AllConfigSecretKeys())
		out = append(out, c)
	}
	if out == nil {
		out = []Commit{}
	}
	return out, nil
}

func (s *Service) getCommit(ctx context.Context, id string) (*Commit, error) {
	var c Commit
	err := s.store.QueryRow(ctx, `
		SELECT id, author_id, author_name, base_revision, mode, message, payload_json, payload_hash, summary, merged_pr_id, created_at
		FROM change_commits WHERE id = ?
	`, id).Scan(
		&c.ID, &c.AuthorID, &c.AuthorName, &c.BaseRevision, &c.Mode, &c.Message,
		db.ScanJSON(&c.Payload), &c.PayloadHash, &c.Summary, &c.MergedPRID, db.ScanTime(&c.CreatedAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("commit_not_found", fmt.Sprintf("commit %q not found", id))
	}
	if err != nil {
		return nil, errx.Internal("get commit", err)
	}
	c.Payload = secretbox.RedactJSON(c.Payload, secretbox.AllConfigSecretKeys())
	return &c, nil
}

func (s *Service) loadCommitsRaw(ctx context.Context, commitIDs []string) ([]Commit, []commitPayloadPart, error) {
	type loaded struct {
		commit Commit
		part   commitPayloadPart
	}
	seen := make(map[string]bool, len(commitIDs))
	items := make([]loaded, 0, len(commitIDs))
	for _, cid := range commitIDs {
		cid = strings.TrimSpace(cid)
		if cid == "" || seen[cid] {
			continue
		}
		seen[cid] = true
		var c Commit
		var raw json.RawMessage
		err := s.store.QueryRow(ctx, `
			SELECT id, author_id, author_name, base_revision, mode, message, payload_json, payload_hash, summary, merged_pr_id, created_at
			FROM change_commits WHERE id = ?
		`, cid).Scan(
			&c.ID, &c.AuthorID, &c.AuthorName, &c.BaseRevision, &c.Mode, &c.Message,
			db.ScanJSON(&raw), &c.PayloadHash, &c.Summary, &c.MergedPRID, db.ScanTime(&c.CreatedAt),
		)
		if errors.Is(err, sql.ErrNoRows) {
			return nil, nil, errx.NotFound("commit_not_found", fmt.Sprintf("commit %q not found", cid))
		}
		if err != nil {
			return nil, nil, errx.Internal("load commit", err)
		}
		part := commitPayloadPart{Mode: c.Mode, Payload: raw}
		c.Payload = secretbox.RedactJSON(raw, secretbox.AllConfigSecretKeys())
		items = append(items, loaded{commit: c, part: part})
	}
	sort.SliceStable(items, func(i, j int) bool {
		return items[i].commit.CreatedAt.Before(items[j].commit.CreatedAt)
	})
	commits := make([]Commit, len(items))
	parts := make([]commitPayloadPart, len(items))
	for i, it := range items {
		commits[i] = it.commit
		parts[i] = it.part
	}
	return commits, parts, nil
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
	items, err := s.listCommits(c.Request.Context(), author, unmergedOnly)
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
	item, err := s.createCommit(c.Request.Context(), user.ActorFromContext(c), req.Message, req.Mode, req.Payload)
	if err != nil {
		errx.Write(c, err)
		return
	}
	c.JSON(http.StatusCreated, item)
}

func (s *Service) handleCommitDiff(c *gin.Context) {
	cmt, err := s.getCommit(c.Request.Context(), c.Param("id"))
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
	cmt, err := s.getCommit(ctx, c.Param("id"))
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
	res, err := s.store.Exec(ctx, `DELETE FROM change_commits WHERE id = ? AND merged_pr_id IS NULL`, cmt.ID)
	if err != nil {
		errx.Write(c, errx.Internal("delete commit", err))
		return
	}
	if affected, _ := res.RowsAffected(); affected == 0 {
		errx.Write(c, errx.Conflict("commit_already_merged", "commit was merged concurrently and can no longer be deleted", nil))
		return
	}
	c.Status(http.StatusNoContent)
}
