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

type DiffItem struct {
	Resource string `json:"resource"`
	ID       string `json:"id"`
	Action   string `json:"action"` // "added", "modified", "removed"
	Before   any    `json:"before,omitempty"`
	After    any    `json:"after,omitempty"`
}

type DiffSummary struct {
	BaseRevision uint64                `json:"base_revision"`
	HasChanges   bool                  `json:"has_changes"`
	Added        int                   `json:"added"`
	Modified     int                   `json:"modified"`
	Removed      int                   `json:"removed"`
	Items        []DiffItem            `json:"items"`
	Domains      map[string]DomainDiff `json:"domains"`
	CurrentJSON  json.RawMessage       `json:"current_domains_json,omitempty"`
	ProposedJSON json.RawMessage       `json:"proposed_domains_json,omitempty"`
}

type PRComment struct {
	ID         int64     `json:"id"`
	PRID       string    `json:"pr_id"`
	AuthorID   string    `json:"author_id"`
	AuthorName string    `json:"author_name"`
	Body       string    `json:"body"`
	CreatedAt  time.Time `json:"created_at"`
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
	CommentCount    int             `json:"comment_count"`
	CreatedAt       time.Time       `json:"created_at"`
	UpdatedAt       time.Time       `json:"updated_at"`
	ReviewedAt      *time.Time      `json:"reviewed_at,omitempty"`
	MergedAt        *time.Time      `json:"merged_at,omitempty"`
}

type ChangeRequestDetail struct {
	ChangeRequest
	LiveRevision uint64       `json:"live_revision"`
	StaleBase    bool         `json:"stale_base"`
	DiffSummary  *DiffSummary `json:"diff_summary"`
	Comments     []PRComment  `json:"comments"`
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

func (s *Service) ComputePayloadDiff(ctx context.Context, mode string, payload json.RawMessage) (*DiffSummary, error) {
	var parsed configops.ImportRequest
	if err := json.Unmarshal(payload, &parsed); err != nil {
		return nil, httpx.Validation("invalid_payload", fmt.Sprintf("invalid declarative payload: %v", err))
	}
	active, err := s.syncSvc.GetActiveRelease(ctx)
	if err != nil {
		return nil, err
	}
	baseRev := uint64(0)
	var currentDomains map[string]json.RawMessage
	if active != nil {
		baseRev = active.Revision
		_ = json.Unmarshal(active.DomainsJSON, &currentDomains)
	}

	proposedDomains := map[string]json.RawMessage{}
	if mode != "replace" {
		for k, v := range currentDomains {
			proposedDomains[k] = v
		}
	}
	mergeRaw := func(domain, key string, items any) {
		b, _ := json.Marshal(items)
		var arr []json.RawMessage
		if json.Unmarshal(b, &arr) != nil || len(arr) == 0 {
			if mode == "replace" {
				proposedDomains[domain], _ = json.Marshal(map[string]any{key: []any{}})
			}
			return
		}
		if mode == "replace" {
			proposedDomains[domain], _ = json.Marshal(map[string]any{key: arr})
			return
		}
		existing := indexDomainItems(proposedDomains[domain], key)
		for _, raw := range arr {
			var m struct {
				ID string `json:"id"`
			}
			_ = json.Unmarshal(raw, &m)
			if m.ID != "" {
				existing[m.ID] = raw
			}
		}
		merged := make([]json.RawMessage, 0, len(existing))
		keys := make([]string, 0, len(existing))
		for k := range existing {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		for _, k := range keys {
			merged = append(merged, existing[k])
		}
		proposedDomains[domain], _ = json.Marshal(map[string]any{key: merged})
	}

	mergeRaw("listeners", "listeners", parsed.Listeners)
	mergeRaw("upstreams", "upstreams", parsed.Upstreams)
	mergeRaw("tls", "tls", parsed.TLS)
	mergeRaw("etp", "etps", parsed.ETPs)
	mergeRaw("plugins", "plugins", parsed.Plugins)
	mergeRaw("routes", "routes", parsed.Routes)

	diff := diffDomainMaps(baseRev, currentDomains, proposedDomains)
	return &diff, nil
}

func diffDomainMaps(baseRev uint64, cur, prop map[string]json.RawMessage) DiffSummary {
	out := DiffSummary{
		BaseRevision: baseRev,
		Domains:      make(map[string]DomainDiff, 6),
		Items:        []DiffItem{},
	}
	domainOrder := []struct {
		domain   string
		arrayKey string
	}{
		{"listeners", "listeners"},
		{"upstreams", "upstreams"},
		{"routes", "routes"},
		{"plugins", "plugins"},
		{"etp", "etps"},
		{"tls", "tls"},
	}

	for _, entry := range domainOrder {
		curMap := indexDomainItems(cur[entry.domain], entry.arrayKey)
		propMap := indexDomainItems(prop[entry.domain], entry.arrayKey)
		dd := DomainDiff{Added: []string{}, Modified: []string{}, Removed: []string{}}

		propIDs := make([]string, 0, len(propMap))
		for id := range propMap {
			propIDs = append(propIDs, id)
		}
		sort.Strings(propIDs)

		for _, id := range propIDs {
			pBytes := propMap[id]
			cBytes, ok := curMap[id]
			if !ok {
				dd.Added = append(dd.Added, id)
				out.Added++
				out.HasChanges = true
				out.Items = append(out.Items, DiffItem{
					Resource: entry.domain,
					ID:       id,
					Action:   "added",
					After:    decodeAny(pBytes),
				})
			} else if !bytes.Equal(cBytes, pBytes) {
				dd.Modified = append(dd.Modified, id)
				out.Modified++
				out.HasChanges = true
				out.Items = append(out.Items, DiffItem{
					Resource: entry.domain,
					ID:       id,
					Action:   "modified",
					Before:   decodeAny(cBytes),
					After:    decodeAny(pBytes),
				})
			}
		}

		curIDs := make([]string, 0, len(curMap))
		for id := range curMap {
			curIDs = append(curIDs, id)
		}
		sort.Strings(curIDs)

		for _, id := range curIDs {
			if _, ok := propMap[id]; !ok {
				dd.Removed = append(dd.Removed, id)
				out.Removed++
				out.HasChanges = true
				out.Items = append(out.Items, DiffItem{
					Resource: entry.domain,
					ID:       id,
					Action:   "removed",
					Before:   decodeAny(curMap[id]),
				})
			}
		}
		out.Domains[entry.domain] = dd
	}
	return out
}

func decodeAny(raw []byte) any {
	var v any
	if err := json.Unmarshal(raw, &v); err != nil {
		return string(raw)
	}
	return v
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

func (s *Service) GetCommit(ctx context.Context, id string) (*Commit, error) {
	var c Commit
	err := s.store.QueryRow(ctx, `
		SELECT id, author_id, author_name, base_revision, mode, message, payload_json, payload_hash, summary, created_at
		FROM change_commits WHERE id = ?
	`, id).Scan(&c.ID, &c.AuthorID, &c.AuthorName, &c.BaseRevision, &c.Mode, &c.Message, db.ScanJSON(&c.Payload), &c.PayloadHash, &c.Summary, db.ScanTime(&c.CreatedAt))
	if errors.Is(err, sql.ErrNoRows) {
		return nil, httpx.NotFound("commit_not_found", fmt.Sprintf("commit %q not found", id))
	}
	if err != nil {
		return nil, httpx.Internal("get commit", err)
	}
	return &c, nil
}

func (s *Service) DeleteCommit(ctx context.Context, id string) error {
	res, err := s.store.Exec(ctx, `DELETE FROM change_commits WHERE id = ?`, id)
	if err != nil {
		return httpx.Internal("delete commit", err)
	}
	affected, _ := res.RowsAffected()
	if affected == 0 {
		return httpx.NotFound("commit_not_found", fmt.Sprintf("commit %q not found", id))
	}
	return nil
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
		diff, err := s.ComputePayloadDiff(ctx, merged.Mode, payloadBytes)
		if err == nil && diff != nil {
			diffBytes, _ = json.Marshal(diff)
			baseRev = diff.BaseRevision
		} else {
			diffBytes = []byte(`{"added":0,"modified":0,"removed":0,"items":[]}`)
		}
		mode = merged.Mode
		summary = fmt.Sprintf("commits=%d listeners=%d upstreams=%d routes=%d plugins=%d",
			len(commitIDs), len(merged.Listeners), len(merged.Upstreams), len(merged.Routes), len(merged.Plugins))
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
		SELECT cr.id, cr.kind, cr.title, cr.description, cr.status, cr.mode, cr.base_revision,
		       cr.commit_ids_json, cr.payload_json, cr.payload_hash, cr.diff_json, cr.summary,
		       cr.author_id, cr.author_name, cr.reviewer_id, cr.reviewer_name, cr.review_comment,
		       cr.applied_revision,
		       (SELECT COUNT(*) FROM pr_comments pc WHERE pc.pr_id = cr.id) AS comment_count,
		       cr.created_at, cr.updated_at, cr.reviewed_at, cr.merged_at
		FROM change_requests cr
		WHERE (? = '' OR cr.status = ?)
		ORDER BY cr.created_at DESC LIMIT 100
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
			&pr.AppliedRevision, &pr.CommentCount,
			db.ScanTime(&pr.CreatedAt), db.ScanTime(&pr.UpdatedAt), db.ScanNullTime(&pr.ReviewedAt), db.ScanNullTime(&pr.MergedAt),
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
		SELECT cr.id, cr.kind, cr.title, cr.description, cr.status, cr.mode, cr.base_revision,
		       cr.commit_ids_json, cr.payload_json, cr.payload_hash, cr.diff_json, cr.summary,
		       cr.author_id, cr.author_name, cr.reviewer_id, cr.reviewer_name, cr.review_comment,
		       cr.applied_revision,
		       (SELECT COUNT(*) FROM pr_comments pc WHERE pc.pr_id = cr.id) AS comment_count,
		       cr.created_at, cr.updated_at, cr.reviewed_at, cr.merged_at
		FROM change_requests cr WHERE cr.id = ?
	`, id).Scan(
		&pr.ID, &pr.Kind, &pr.Title, &pr.Description, &pr.Status, &pr.Mode, &pr.BaseRevision,
		db.ScanJSON(&cidsRaw), db.ScanJSON(&pr.Payload), &pr.PayloadHash, db.ScanJSON(&pr.Diff), &pr.Summary,
		&pr.AuthorID, &pr.AuthorName, &pr.ReviewerID, &pr.ReviewerName, &pr.ReviewComment,
		&pr.AppliedRevision, &pr.CommentCount,
		db.ScanTime(&pr.CreatedAt), db.ScanTime(&pr.UpdatedAt), db.ScanNullTime(&pr.ReviewedAt), db.ScanNullTime(&pr.MergedAt),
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

func (s *Service) GetPRDetail(ctx context.Context, id string) (*ChangeRequestDetail, error) {
	pr, err := s.GetPR(ctx, id)
	if err != nil {
		return nil, err
	}
	comments, err := s.ListComments(ctx, id)
	if err != nil {
		return nil, err
	}
	liveRev := uint64(0)
	if active, err := s.syncSvc.GetActiveRelease(ctx); err == nil && active != nil {
		liveRev = active.Revision
	}
	var ds DiffSummary
	if len(pr.Diff) > 0 && json.Unmarshal(pr.Diff, &ds) == nil && ds.Items != nil {
		// Use stored diff snapshot.
	} else {
		ds.Items = []DiffItem{}
	}
	return &ChangeRequestDetail{
		ChangeRequest: *pr,
		LiveRevision:  liveRev,
		StaleBase:     pr.Status == "open" && liveRev > pr.BaseRevision,
		DiffSummary:   &ds,
		Comments:      comments,
	}, nil
}

func (s *Service) ListComments(ctx context.Context, prID string) ([]PRComment, error) {
	rows, err := s.store.Query(ctx, `
		SELECT id, pr_id, author_id, author_name, body, created_at
		FROM pr_comments WHERE pr_id = ? ORDER BY id ASC
	`, prID)
	if err != nil {
		return nil, httpx.Internal("list pr comments", err)
	}
	defer func() { _ = rows.Close() }()
	var out []PRComment
	for rows.Next() {
		var cm PRComment
		if err := rows.Scan(&cm.ID, &cm.PRID, &cm.AuthorID, &cm.AuthorName, &cm.Body, db.ScanTime(&cm.CreatedAt)); err != nil {
			return nil, httpx.Internal("scan pr comment", err)
		}
		out = append(out, cm)
	}
	if out == nil {
		out = []PRComment{}
	}
	return out, nil
}

func (s *Service) AddComment(ctx context.Context, prID string, actor auth.Actor, body string) (*PRComment, error) {
	body = strings.TrimSpace(body)
	if body == "" || len(body) > 4000 {
		return nil, httpx.Validation("invalid_comment", "comment body must be 1..4000 characters")
	}
	if _, err := s.GetPR(ctx, prID); err != nil {
		return nil, err
	}
	var cm PRComment
	err := s.store.QueryRow(ctx, `
		INSERT INTO pr_comments (pr_id, author_id, author_name, body)
		VALUES (?, ?, ?, ?)
		RETURNING id, pr_id, author_id, author_name, body, created_at
	`, prID, actor.ID, actor.Username, body).Scan(
		&cm.ID, &cm.PRID, &cm.AuthorID, &cm.AuthorName, &cm.Body, db.ScanTime(&cm.CreatedAt),
	)
	if err != nil {
		return nil, httpx.Internal("add pr comment", err)
	}
	return &cm, nil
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

	g.POST("/diff", mw.Perm("config:read"), func(c *gin.Context) {
		var req struct {
			Mode    string          `json:"mode"`
			Payload json.RawMessage `json:"payload"`
		}
		if err := httpx.BindJSON(c, &req); err != nil {
			httpx.WriteError(c, err)
			return
		}
		diff, err := svc.ComputePayloadDiff(c.Request.Context(), req.Mode, req.Payload)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.JSON(http.StatusOK, diff)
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
	g.GET("/commits/:id/diff", mw.Perm("config:read"), func(c *gin.Context) {
		cmt, err := svc.GetCommit(c.Request.Context(), c.Param("id"))
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		diff, err := svc.ComputePayloadDiff(c.Request.Context(), cmt.Mode, cmt.Payload)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.JSON(http.StatusOK, diff)
	})
	g.DELETE("/commits/:id", mw.Perm("change:create"), mw.Audit, func(c *gin.Context) {
		if err := svc.DeleteCommit(c.Request.Context(), c.Param("id")); err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.Status(http.StatusNoContent)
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
		item, err := svc.GetPRDetail(c.Request.Context(), c.Param("id"))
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
	g.POST("/prs/:id/comments", mw.Perm("config:read"), mw.Audit, func(c *gin.Context) {
		var req struct {
			Body string `json:"body"`
		}
		if err := httpx.BindJSON(c, &req); err != nil {
			httpx.WriteError(c, err)
			return
		}
		cm, err := svc.AddComment(c.Request.Context(), c.Param("id"), auth.ActorFromContext(c), req.Body)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.JSON(http.StatusCreated, cm)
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
