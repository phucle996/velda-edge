package changeops

import (
	"bytes"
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
	"github.com/phucle/velda-edge/control-plane/internal/auth"
	"github.com/phucle/velda-edge/control-plane/internal/configops"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/httpx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
)

type Commit struct {
	ID           string          `json:"id"`
	AuthorID     string          `json:"author_id"`
	AuthorName   string          `json:"author_name"`
	BaseRevision uint64          `json:"base_revision"`
	Mode         string          `json:"mode"`
	Message      string          `json:"message"`
	Payload      json.RawMessage `json:"payload"`
	PayloadHash  string          `json:"payload_hash"`
	Summary      string          `json:"summary"`
	CreatedAt    time.Time       `json:"created_at"`
}

type DomainDiff struct {
	Added    []string `json:"added"`
	Modified []string `json:"modified"`
	Removed  []string `json:"removed"`
}

type DiffSummary struct {
	BaseRevision uint64                `json:"base_revision"`
	HasChanges   bool                  `json:"has_changes"`
	Domains      map[string]DomainDiff `json:"domains"`
	CurrentJSON  json.RawMessage       `json:"current_domains_json,omitempty"`
	ProposedJSON json.RawMessage       `json:"proposed_domains_json,omitempty"`
}

type ChangeRequest struct {
	ID              string          `json:"id"`
	Kind            string          `json:"kind"` // "draft_release" or "commit_bundle"
	Title           string          `json:"title"`
	Description     string          `json:"description"`
	Status          string          `json:"status"` // "open", "approved", "merged", "rejected"
	Mode            string          `json:"mode"`
	BaseRevision    uint64          `json:"base_revision"`
	CommitIDs       []string        `json:"commit_ids"`
	Payload         json.RawMessage `json:"payload"`
	PayloadHash     string          `json:"payload_hash"`
	Diff            json.RawMessage `json:"diff"`
	Summary         string          `json:"summary"`
	AuthorID        string          `json:"author_id"`
	AuthorName      string          `json:"author_name"`
	ReviewerID      *string         `json:"reviewer_id,omitempty"`
	ReviewerName    *string         `json:"reviewer_name,omitempty"`
	ReviewComment   string          `json:"review_comment"`
	AppliedRevision *uint64         `json:"applied_revision,omitempty"`
	CreatedAt       time.Time       `json:"created_at"`
	UpdatedAt       time.Time       `json:"updated_at"`
	ReviewedAt      *time.Time      `json:"reviewed_at,omitempty"`
	MergedAt        *time.Time      `json:"merged_at,omitempty"`
}

type Service struct {
	store   *db.Store
	syncSvc *syncbranch.Service
	cfgSvc  *configops.Service
}

func NewService(store *db.Store, syncSvc *syncbranch.Service, cfgSvc *configops.Service) *Service {
	return &Service{store: store, syncSvc: syncSvc, cfgSvc: cfgSvc}
}

func (s *Service) ComputeDraftDiff(ctx context.Context) (*DiffSummary, *syncbranch.CompiledBundle, error) {
	active, err := s.syncSvc.GetActiveRelease(ctx)
	if err != nil {
		return nil, nil, err
	}
	baseRev := uint64(0)
	var currentDomains map[string]json.RawMessage
	if active != nil {
		baseRev = active.Revision
		_ = json.Unmarshal(active.DomainsJSON, &currentDomains)
	}

	draft, err := s.syncSvc.ReadWorkingDraft(ctx)
	if err != nil {
		return nil, nil, err
	}
	compiled, err := syncbranch.Compile(draft, baseRev+1)
	if err != nil {
		return nil, nil, err
	}
	var proposedDomains map[string]json.RawMessage
	_ = json.Unmarshal(compiled.DomainsJSON, &proposedDomains)

	diff := diffDomainMaps(baseRev, currentDomains, proposedDomains)
	if active != nil {
		diff.CurrentJSON = active.DomainsJSON
	} else {
		diff.CurrentJSON = json.RawMessage(`{}`)
	}
	diff.ProposedJSON = compiled.DomainsJSON
	return &diff, compiled, nil
}

func diffDomainMaps(baseRev uint64, cur, prop map[string]json.RawMessage) DiffSummary {
	out := DiffSummary{
		BaseRevision: baseRev,
		Domains:      make(map[string]DomainDiff, 6),
	}
	domainListKeys := map[string]string{
		"listeners": "listeners",
		"upstreams": "upstreams",
		"routes":    "routes",
		"plugins":   "plugins",
		"etp":       "etps",
		"tls":       "tls",
	}

	for domain, arrayKey := range domainListKeys {
		curMap := indexDomainItems(cur[domain], arrayKey)
		propMap := indexDomainItems(prop[domain], arrayKey)
		dd := DomainDiff{Added: []string{}, Modified: []string{}, Removed: []string{}}
		for id, pBytes := range propMap {
			cBytes, ok := curMap[id]
			if !ok {
				dd.Added = append(dd.Added, id)
				out.HasChanges = true
			} else if !bytes.Equal(cBytes, pBytes) {
				dd.Modified = append(dd.Modified, id)
				out.HasChanges = true
			}
		}
		for id := range curMap {
			if _, ok := propMap[id]; !ok {
				dd.Removed = append(dd.Removed, id)
				out.HasChanges = true
			}
		}
		sort.Strings(dd.Added)
		sort.Strings(dd.Modified)
		sort.Strings(dd.Removed)
		out.Domains[domain] = dd
	}
	return out
}

func indexDomainItems(raw json.RawMessage, arrayKey string) map[string][]byte {
	res := map[string][]byte{}
	if len(raw) == 0 {
		return res
	}
	var wrapper map[string]json.RawMessage
	if json.Unmarshal(raw, &wrapper) != nil {
		return res
	}
	var items []json.RawMessage
	if json.Unmarshal(wrapper[arrayKey], &items) != nil {
		return res
	}
	for i, item := range items {
		var meta struct {
			ID  string   `json:"id"`
			SNI []string `json:"sni"`
		}
		_ = json.Unmarshal(item, &meta)
		key := meta.ID
		if key == "" && len(meta.SNI) > 0 {
			key = strings.Join(meta.SNI, ",")
		}
		if key == "" {
			key = fmt.Sprintf("item-%d", i)
		}
		res[key] = item
	}
	return res
}

func (s *Service) CreateCommit(ctx context.Context, actor auth.Actor, message, mode string, payload json.RawMessage) (*Commit, error) {
	message = strings.TrimSpace(message)
	if len(message) < 2 || len(message) > 200 {
		return nil, httpx.Validation("invalid_message", "commit message must be 2..200 characters")
	}
	mode = strings.ToLower(strings.TrimSpace(mode))
	if mode == "" {
		mode = "merge"
	}
	if mode != "merge" && mode != "replace" {
		return nil, httpx.Validation("invalid_mode", "mode must be 'merge' or 'replace'")
	}
	var parsed configops.ImportRequest
	if err := json.Unmarshal(payload, &parsed); err != nil {
		return nil, httpx.Validation("invalid_payload", fmt.Sprintf("invalid declarative payload: %v", err))
	}
	parsed.Mode = mode
	canonical, _ := json.Marshal(parsed)
	sum := sha256.Sum256(canonical)
	summary := fmt.Sprintf("listeners=%d upstreams=%d routes=%d plugins=%d tls=%d etp=%d",
		len(parsed.Listeners), len(parsed.Upstreams), len(parsed.Routes),
		len(parsed.Plugins), len(parsed.TLS), len(parsed.ETPs))

	baseRev := uint64(0)
	if active, err := s.syncSvc.GetActiveRelease(ctx); err == nil && active != nil {
		baseRev = active.Revision
	}

	var c Commit
	err := s.store.QueryRow(ctx, `
		INSERT INTO change_commits (id, author_id, author_name, base_revision, mode, message, payload_json, payload_hash, summary)
		VALUES (?,?,?,?,?,?,?,?,?)
		RETURNING id, author_id, author_name, base_revision, mode, message, payload_json, payload_hash, summary, created_at
	`, httpx.NewID("cmt"), actor.ID, actor.Username, baseRev, mode, message, string(canonical), hex.EncodeToString(sum[:]), summary).Scan(
		&c.ID, &c.AuthorID, &c.AuthorName, &c.BaseRevision, &c.Mode, &c.Message, db.ScanJSON(&c.Payload), &c.PayloadHash, &c.Summary, db.ScanTime(&c.CreatedAt),
	)
	if err != nil {
		return nil, httpx.Internal("create commit", err)
	}
	return &c, nil
}

func (s *Service) ListCommits(ctx context.Context, authorID string) ([]Commit, error) {
	rows, err := s.store.Query(ctx, `
		SELECT id, author_id, author_name, base_revision, mode, message, payload_json, payload_hash, summary, created_at
		FROM change_commits
		WHERE (? = '' OR author_id = ?)
		ORDER BY created_at DESC LIMIT 100
	`, authorID, authorID)
	if err != nil {
		return nil, httpx.Internal("list commits", err)
	}
	defer func() { _ = rows.Close() }()
	var out []Commit
	for rows.Next() {
		var c Commit
		if err := rows.Scan(&c.ID, &c.AuthorID, &c.AuthorName, &c.BaseRevision, &c.Mode, &c.Message, db.ScanJSON(&c.Payload), &c.PayloadHash, &c.Summary, db.ScanTime(&c.CreatedAt)); err != nil {
			return nil, httpx.Internal("scan commit", err)
		}
		out = append(out, c)
	}
	if out == nil {
		out = []Commit{}
	}
	return out, nil
}

func (s *Service) CreatePR(ctx context.Context, actor auth.Actor, title, desc, kind string, commitIDs []string) (*ChangeRequest, error) {
	title = strings.TrimSpace(title)
	if len(title) < 2 || len(title) > 200 {
		return nil, httpx.Validation("invalid_title", "PR title must be 2..200 characters")
	}
	kind = strings.ToLower(strings.TrimSpace(kind))
	if kind == "" {
		if len(commitIDs) > 0 {
			kind = "commit_bundle"
		} else {
			kind = "draft_release"
		}
	}

	var baseRev uint64
	var payloadBytes, diffBytes []byte
	var payloadHash, summary, mode string

	if kind == "draft_release" {
		diff, compiled, err := s.ComputeDraftDiff(ctx)
		if err != nil {
			return nil, err
		}
		baseRev = diff.BaseRevision
		draft, err := s.syncSvc.ReadWorkingDraft(ctx)
		if err != nil {
			return nil, err
		}
		payloadBytes, _ = json.Marshal(draft)
		diffBytes, _ = json.Marshal(diff)
		payloadHash = compiled.ContentHash
		summary = compiled.Summary
		mode = "replace"
		commitIDs = []string{}
	} else if kind == "commit_bundle" {
		if len(commitIDs) == 0 {
			return nil, httpx.Validation("missing_commits", "commit_bundle PR requires at least one commit_id")
		}
		var merged configops.ImportRequest
		merged.Mode = "merge"
		for _, cid := range commitIDs {
			var raw json.RawMessage
			var cMode string
			err := s.store.QueryRow(ctx, `SELECT payload_json, mode FROM change_commits WHERE id = ?`, cid).Scan(db.ScanJSON(&raw), &cMode)
			if errors.Is(err, sql.ErrNoRows) {
				return nil, httpx.NotFound("commit_not_found", fmt.Sprintf("commit %q not found", cid))
			}
			if err != nil {
				return nil, httpx.Internal("load commit", err)
			}
			var part configops.ImportRequest
			_ = json.Unmarshal(raw, &part)
			if cMode == "replace" {
				merged = part
			} else {
				merged.Listeners = append(merged.Listeners, part.Listeners...)
				merged.Upstreams = append(merged.Upstreams, part.Upstreams...)
				merged.TLS = append(merged.TLS, part.TLS...)
				merged.ETPs = append(merged.ETPs, part.ETPs...)
				merged.Plugins = append(merged.Plugins, part.Plugins...)
				merged.Routes = append(merged.Routes, part.Routes...)
			}
		}
		payloadBytes, _ = json.Marshal(merged)
		sum := sha256.Sum256(payloadBytes)
		payloadHash = hex.EncodeToString(sum[:])
		diffBytes = []byte(`{}`)
		mode = merged.Mode
		summary = fmt.Sprintf("commits=%d listeners=%d upstreams=%d routes=%d plugins=%d",
			len(commitIDs), len(merged.Listeners), len(merged.Upstreams), len(merged.Routes), len(merged.Plugins))
		if active, err := s.syncSvc.GetActiveRelease(ctx); err == nil && active != nil {
			baseRev = active.Revision
		}
	} else {
		return nil, httpx.Validation("invalid_pr_kind", "kind must be 'draft_release' or 'commit_bundle'")
	}

	cidBytes, _ := json.Marshal(commitIDs)
	var pr ChangeRequest
	var cidsRaw json.RawMessage
	err := s.store.QueryRow(ctx, `
		INSERT INTO change_requests (
			id, kind, title, description, status, mode, base_revision,
			commit_ids_json, payload_json, payload_hash, diff_json, summary,
			author_id, author_name
		) VALUES (?,?,?,?,'open',?,?,?,?,?,?,?,?,?)
		RETURNING id, kind, title, description, status, mode, base_revision,
		          commit_ids_json, payload_json, payload_hash, diff_json, summary,
		          author_id, author_name, reviewer_id, reviewer_name, review_comment,
		          applied_revision, created_at, updated_at, reviewed_at, merged_at
	`, httpx.NewID("pr"), kind, title, strings.TrimSpace(desc), mode, baseRev,
		string(cidBytes), string(payloadBytes), payloadHash, string(diffBytes), summary,
		actor.ID, actor.Username,
	).Scan(
		&pr.ID, &pr.Kind, &pr.Title, &pr.Description, &pr.Status, &pr.Mode, &pr.BaseRevision,
		db.ScanJSON(&cidsRaw), db.ScanJSON(&pr.Payload), &pr.PayloadHash, db.ScanJSON(&pr.Diff), &pr.Summary,
		&pr.AuthorID, &pr.AuthorName, &pr.ReviewerID, &pr.ReviewerName, &pr.ReviewComment,
		&pr.AppliedRevision, db.ScanTime(&pr.CreatedAt), db.ScanTime(&pr.UpdatedAt), db.ScanNullTime(&pr.ReviewedAt), db.ScanNullTime(&pr.MergedAt),
	)
	if err != nil {
		return nil, httpx.Internal("create change request", err)
	}
	_ = json.Unmarshal(cidsRaw, &pr.CommitIDs)
	return &pr, nil
}

func (s *Service) ListPRs(ctx context.Context, status string) ([]ChangeRequest, error) {
	rows, err := s.store.Query(ctx, `
		SELECT id, kind, title, description, status, mode, base_revision,
		       commit_ids_json, payload_json, payload_hash, diff_json, summary,
		       author_id, author_name, reviewer_id, reviewer_name, review_comment,
		       applied_revision, created_at, updated_at, reviewed_at, merged_at
		FROM change_requests
		WHERE (? = '' OR status = ?)
		ORDER BY created_at DESC LIMIT 100
	`, status, status)
	if err != nil {
		return nil, httpx.Internal("list change requests", err)
	}
	defer func() { _ = rows.Close() }()
	var out []ChangeRequest
	for rows.Next() {
		var pr ChangeRequest
		var cidsRaw json.RawMessage
		if err := rows.Scan(
			&pr.ID, &pr.Kind, &pr.Title, &pr.Description, &pr.Status, &pr.Mode, &pr.BaseRevision,
			db.ScanJSON(&cidsRaw), db.ScanJSON(&pr.Payload), &pr.PayloadHash, db.ScanJSON(&pr.Diff), &pr.Summary,
			&pr.AuthorID, &pr.AuthorName, &pr.ReviewerID, &pr.ReviewerName, &pr.ReviewComment,
			&pr.AppliedRevision, db.ScanTime(&pr.CreatedAt), db.ScanTime(&pr.UpdatedAt), db.ScanNullTime(&pr.ReviewedAt), db.ScanNullTime(&pr.MergedAt),
		); err != nil {
			return nil, httpx.Internal("scan change request", err)
		}
		_ = json.Unmarshal(cidsRaw, &pr.CommitIDs)
		out = append(out, pr)
	}
	if out == nil {
		out = []ChangeRequest{}
	}
	return out, nil
}

func (s *Service) GetPR(ctx context.Context, id string) (*ChangeRequest, error) {
	var pr ChangeRequest
	var cidsRaw json.RawMessage
	err := s.store.QueryRow(ctx, `
		SELECT id, kind, title, description, status, mode, base_revision,
		       commit_ids_json, payload_json, payload_hash, diff_json, summary,
		       author_id, author_name, reviewer_id, reviewer_name, review_comment,
		       applied_revision, created_at, updated_at, reviewed_at, merged_at
		FROM change_requests WHERE id = ?
	`, id).Scan(
		&pr.ID, &pr.Kind, &pr.Title, &pr.Description, &pr.Status, &pr.Mode, &pr.BaseRevision,
		db.ScanJSON(&cidsRaw), db.ScanJSON(&pr.Payload), &pr.PayloadHash, db.ScanJSON(&pr.Diff), &pr.Summary,
		&pr.AuthorID, &pr.AuthorName, &pr.ReviewerID, &pr.ReviewerName, &pr.ReviewComment,
		&pr.AppliedRevision, db.ScanTime(&pr.CreatedAt), db.ScanTime(&pr.UpdatedAt), db.ScanNullTime(&pr.ReviewedAt), db.ScanNullTime(&pr.MergedAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, httpx.NotFound("pr_not_found", fmt.Sprintf("change request %q not found", id))
	}
	if err != nil {
		return nil, httpx.Internal("get change request", err)
	}
	_ = json.Unmarshal(cidsRaw, &pr.CommitIDs)
	return &pr, nil
}

func (s *Service) ReviewPR(ctx context.Context, id string, actor auth.Actor, approve bool, comment string) (*ChangeRequest, error) {
	pr, err := s.GetPR(ctx, id)
	if err != nil {
		return nil, err
	}
	if pr.Status != "open" {
		return nil, httpx.Conflict("pr_not_open", fmt.Sprintf("change request is already %q", pr.Status), nil)
	}
	if approve && pr.AuthorID == actor.ID && actor.Role != "admin" && actor.AuthType != "admin_token" {
		return nil, httpx.Forbidden("self_approval_forbidden", "non-admin authors cannot approve their own change request")
	}

	nextStatus := "rejected"
	if approve {
		nextStatus = "approved"
	}
	now := s.store.NowArg()
	_, err = s.store.Exec(ctx, `
		UPDATE change_requests
		SET status = ?, reviewer_id = ?, reviewer_name = ?, review_comment = ?,
		    reviewed_at = ?, updated_at = ?
		WHERE id = ?
	`, nextStatus, actor.ID, actor.Username, strings.TrimSpace(comment), now, now, id)
	if err != nil {
		return nil, httpx.Internal("update PR review", err)
	}
	return s.GetPR(ctx, id)
}

func (s *Service) MergePR(ctx context.Context, id string, actor auth.Actor) (*ChangeRequest, *syncbranch.Release, error) {
	pr, err := s.GetPR(ctx, id)
	if err != nil {
		return nil, nil, err
	}
	if pr.Status != "approved" {
		return nil, nil, httpx.Conflict("pr_not_approved", fmt.Sprintf("change request must be 'approved' before merge (current: %q)", pr.Status), nil)
	}

	var rel *syncbranch.Release
	prID := pr.ID
	if pr.Kind == "commit_bundle" {
		var importReq configops.ImportRequest
		if err := json.Unmarshal(pr.Payload, &importReq); err != nil {
			return nil, nil, httpx.Internal("decode PR commit payload", err)
		}
		if _, err := s.cfgSvc.ApplyToDraft(ctx, importReq); err != nil {
			return nil, nil, err
		}
		rel, err = s.syncSvc.PublishWorkingDraft(ctx, pr.Title, &prID, actor.Username)
		if err != nil {
			return nil, nil, err
		}
	} else {
		var draft syncbranch.WorkingDraft
		if err := json.Unmarshal(pr.Payload, &draft); err != nil {
			return nil, nil, httpx.Internal("decode PR draft snapshot", err)
		}
		rel, err = s.syncSvc.PublishDraft(ctx, draft, pr.Title, &prID, actor.Username)
		if err != nil {
			return nil, nil, err
		}
	}

	now := s.store.NowArg()
	_, err = s.store.Exec(ctx, `
		UPDATE change_requests
		SET status = 'merged', applied_revision = ?, merged_at = ?, updated_at = ?
		WHERE id = ?
	`, rel.Revision, now, now, id)
	if err != nil {
		return nil, rel, httpx.Internal("mark PR merged", err)
	}
	updated, err := s.GetPR(ctx, id)
	return updated, rel, err
}

func RegisterRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set) {
	g := v1.Group("/changes", mw.Admin)
	g.GET("/draft-diff", mw.Perm("config:read"), func(c *gin.Context) {
		diff, compiled, err := svc.ComputeDraftDiff(c.Request.Context())
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.JSON(http.StatusOK, gin.H{
			"diff":         diff,
			"summary":      compiled.Summary,
			"content_hash": compiled.ContentHash,
		})
	})

	g.GET("/commits", mw.Perm("config:read"), func(c *gin.Context) {
		author := ""
		if c.Query("mine") == "true" || c.Query("mine") == "1" {
			author = auth.ActorFromContext(c).ID
		}
		items, err := svc.ListCommits(c.Request.Context(), author)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
	})
	g.POST("/commits", mw.Perm("change:create"), mw.Audit, func(c *gin.Context) {
		var req struct {
			Message string          `json:"message"`
			Mode    string          `json:"mode"`
			Payload json.RawMessage `json:"payload"`
		}
		if err := httpx.BindJSON(c, &req); err != nil {
			httpx.WriteError(c, err)
			return
		}
		item, err := svc.CreateCommit(c.Request.Context(), auth.ActorFromContext(c), req.Message, req.Mode, req.Payload)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.JSON(http.StatusCreated, item)
	})

	g.GET("/prs", mw.Perm("config:read"), func(c *gin.Context) {
		items, err := svc.ListPRs(c.Request.Context(), strings.TrimSpace(c.Query("status")))
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
	})
	g.GET("/prs/:id", mw.Perm("config:read"), func(c *gin.Context) {
		item, err := svc.GetPR(c.Request.Context(), c.Param("id"))
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.JSON(http.StatusOK, item)
	})
	g.POST("/prs", mw.Perm("change:create"), mw.Audit, func(c *gin.Context) {
		var req struct {
			Title       string   `json:"title"`
			Description string   `json:"description"`
			Kind        string   `json:"kind"`
			CommitIDs   []string `json:"commit_ids"`
		}
		if err := httpx.BindJSON(c, &req); err != nil {
			httpx.WriteError(c, err)
			return
		}
		pr, err := svc.CreatePR(c.Request.Context(), auth.ActorFromContext(c), req.Title, req.Description, req.Kind, req.CommitIDs)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.JSON(http.StatusCreated, pr)
	})
	g.POST("/prs/:id/approve", mw.Perm("change:review"), mw.Audit, func(c *gin.Context) {
		var req struct {
			Comment string `json:"comment"`
		}
		_ = httpx.BindJSON(c, &req)
		pr, err := svc.ReviewPR(c.Request.Context(), c.Param("id"), auth.ActorFromContext(c), true, req.Comment)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.JSON(http.StatusOK, pr)
	})
	g.POST("/prs/:id/reject", mw.Perm("change:review"), mw.Audit, func(c *gin.Context) {
		var req struct {
			Comment string `json:"comment"`
		}
		_ = httpx.BindJSON(c, &req)
		pr, err := svc.ReviewPR(c.Request.Context(), c.Param("id"), auth.ActorFromContext(c), false, req.Comment)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.JSON(http.StatusOK, pr)
	})
	g.POST("/prs/:id/merge", mw.Perm("change:merge"), mw.Audit, func(c *gin.Context) {
		pr, rel, err := svc.MergePR(c.Request.Context(), c.Param("id"), auth.ActorFromContext(c))
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.JSON(http.StatusOK, gin.H{"pr": pr, "release": rel})
	})
}
