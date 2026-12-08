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
	"sort"
	"strings"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/user"
	"github.com/phucle/velda-edge/control-plane/internal/configops"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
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
	MergedPRID   *string         `json:"merged_pr_id,omitempty"`
	CreatedAt    time.Time       `json:"created_at"`
}

type PRCheck struct {
	ID     string `json:"id"`
	Name   string `json:"name"`
	Status string `json:"status"` // "pass", "warn", "fail"
	Detail string `json:"detail"`
}

type PRPreview struct {
	BaseRevision uint64       `json:"base_revision"`
	Diff         *DiffSummary `json:"diff"`
	Commits      []Commit     `json:"commits"`
	Checks       []PRCheck    `json:"checks"`
	CanCreate    bool         `json:"can_create"`
	Summary      string       `json:"summary"`
	ContentHash  string       `json:"content_hash,omitempty"`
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
	Commits      []Commit     `json:"commits"`
	Checks       []PRCheck    `json:"checks"`
}

type Discussion struct {
	ID           string     `json:"id"`
	Title        string     `json:"title"`
	Body         string     `json:"body"`
	Status       string     `json:"status"`
	Labels       []string   `json:"labels"`
	LinkedPRID   *string    `json:"linked_pr_id,omitempty"`
	AuthorID     string     `json:"author_id"`
	AuthorName   string     `json:"author_name"`
	CommentCount int        `json:"comment_count"`
	CreatedAt    time.Time  `json:"created_at"`
	UpdatedAt    time.Time  `json:"updated_at"`
	ClosedAt     *time.Time `json:"closed_at,omitempty"`
}

type DiscussionComment struct {
	ID           int64     `json:"id"`
	DiscussionID string    `json:"discussion_id"`
	AuthorID     string    `json:"author_id"`
	AuthorName   string    `json:"author_name"`
	Body         string    `json:"body"`
	CreatedAt    time.Time `json:"created_at"`
}

type DiscussionDetail struct {
	Discussion
	Comments []DiscussionComment `json:"comments"`
}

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
	proposedJSON := secretbox.RedactJSON(compiled.DomainsJSON, secretbox.AllConfigSecretKeys())
	var proposedDomains map[string]json.RawMessage
	_ = json.Unmarshal(proposedJSON, &proposedDomains)

	diff := diffDomainMaps(baseRev, currentDomains, proposedDomains)
	if active != nil {
		diff.CurrentJSON = active.DomainsJSON
	} else {
		diff.CurrentJSON = json.RawMessage(`{}`)
	}
	diff.ProposedJSON = proposedJSON
	return &diff, compiled, nil
}

func (s *Service) ComputePayloadDiff(ctx context.Context, mode string, payload json.RawMessage) (*DiffSummary, error) {
	payload = secretbox.RedactJSON(payload, secretbox.AllConfigSecretKeys())
	var parsed configops.ImportRequest
	if err := json.Unmarshal(payload, &parsed); err != nil {
		return nil, errx.Validation("invalid_payload", fmt.Sprintf("invalid declarative payload: %v", err))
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
	mergeRaw := func(domain, key string, items any, delIDs []string) {
		b, _ := json.Marshal(items)
		var arr []json.RawMessage
		_ = json.Unmarshal(b, &arr)
		if mode == "replace" {
			if len(arr) == 0 {
				proposedDomains[domain], _ = json.Marshal(map[string]any{key: []any{}})
			} else {
				proposedDomains[domain], _ = json.Marshal(map[string]any{key: arr})
			}
			return
		}
		if len(arr) == 0 && len(delIDs) == 0 {
			return
		}
		existing := indexDomainItems(proposedDomains[domain], key)
		for _, id := range delIDs {
			delete(existing, strings.TrimSpace(id))
		}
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

	var delLsn, delUps, delTLS, delETP, delPlg, delRt []string
	if parsed.Deletes != nil {
		delLsn = parsed.Deletes.Listeners
		delUps = parsed.Deletes.Upstreams
		delTLS = parsed.Deletes.TLS
		delETP = parsed.Deletes.ETPs
		delPlg = parsed.Deletes.Plugins
		delRt = parsed.Deletes.Routes
	}
	mergeRaw("listeners", "listeners", parsed.Listeners, delLsn)
	mergeRaw("upstreams", "upstreams", parsed.Upstreams, delUps)
	mergeRaw("tls", "tls", parsed.TLS, delTLS)
	mergeRaw("etp", "etps", parsed.ETPs, delETP)
	mergeRaw("plugins", "plugins", parsed.Plugins, delPlg)
	mergeRaw("routes", "routes", parsed.Routes, delRt)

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
			} else if !bytes.Equal(canonicalJSON(cBytes), canonicalJSON(pBytes)) {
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

func canonicalJSON(raw []byte) []byte {
	var v any
	if json.Unmarshal(raw, &v) != nil {
		return raw
	}
	b, err := json.Marshal(v)
	if err != nil {
		return raw
	}
	return b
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

func (s *Service) CreateCommit(ctx context.Context, actor user.Actor, message, mode string, payload json.RawMessage) (*Commit, error) {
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
		&c.ID, &c.AuthorID, &c.AuthorName, &c.BaseRevision, &c.Mode, &c.Message, db.ScanJSON(&c.Payload), &c.PayloadHash, &c.Summary, &c.MergedPRID, db.ScanTime(&c.CreatedAt),
	)
	if err != nil {
		return nil, errx.Internal("create commit", err)
	}
	c.Payload = secretbox.RedactJSON(c.Payload, secretbox.AllConfigSecretKeys())
	return &c, nil
}

func (s *Service) ListCommits(ctx context.Context, authorID string, unmergedOnly bool) ([]Commit, error) {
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
		if err := rows.Scan(&c.ID, &c.AuthorID, &c.AuthorName, &c.BaseRevision, &c.Mode, &c.Message, db.ScanJSON(&c.Payload), &c.PayloadHash, &c.Summary, &c.MergedPRID, db.ScanTime(&c.CreatedAt)); err != nil {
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

func (s *Service) GetCommit(ctx context.Context, id string) (*Commit, error) {
	var c Commit
	err := s.store.QueryRow(ctx, `
		SELECT id, author_id, author_name, base_revision, mode, message, payload_json, payload_hash, summary, merged_pr_id, created_at
		FROM change_commits WHERE id = ?
	`, id).Scan(&c.ID, &c.AuthorID, &c.AuthorName, &c.BaseRevision, &c.Mode, &c.Message, db.ScanJSON(&c.Payload), &c.PayloadHash, &c.Summary, &c.MergedPRID, db.ScanTime(&c.CreatedAt))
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
	seen := make(map[string]bool, len(commitIDs))
	commits := make([]Commit, 0, len(commitIDs))
	parts := make([]commitPayloadPart, 0, len(commitIDs))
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
		`, cid).Scan(&c.ID, &c.AuthorID, &c.AuthorName, &c.BaseRevision, &c.Mode, &c.Message, db.ScanJSON(&raw), &c.PayloadHash, &c.Summary, &c.MergedPRID, db.ScanTime(&c.CreatedAt))
		if errors.Is(err, sql.ErrNoRows) {
			return nil, nil, errx.NotFound("commit_not_found", fmt.Sprintf("commit %q not found", cid))
		}
		if err != nil {
			return nil, nil, errx.Internal("load commit", err)
		}
		parts = append(parts, commitPayloadPart{Mode: c.Mode, Payload: raw})
		c.Payload = secretbox.RedactJSON(raw, secretbox.AllConfigSecretKeys())
		commits = append(commits, c)
	}
	sort.SliceStable(commits, func(i, j int) bool {
		return commits[i].CreatedAt.Before(commits[j].CreatedAt)
	})
	byID := make(map[string]commitPayloadPart, len(commits))
	for i, c := range commits {
		_ = i
		byID[c.ID] = commitPayloadPart{}
	}
	orderedParts := make([]commitPayloadPart, 0, len(commits))
	for _, c := range commits {
		var raw json.RawMessage
		var cMode string
		_ = s.store.QueryRow(ctx, `SELECT payload_json, mode FROM change_commits WHERE id = ?`, c.ID).Scan(db.ScanJSON(&raw), &cMode)
		orderedParts = append(orderedParts, commitPayloadPart{Mode: cMode, Payload: raw})
	}
	_ = parts
	_ = byID
	return commits, orderedParts, nil
}

func (s *Service) PreviewCommits(ctx context.Context, commitIDs []string) (*PRPreview, error) {
	liveRev := uint64(0)
	if active, err := s.syncSvc.GetActiveRelease(ctx); err == nil && active != nil {
		liveRev = active.Revision
	}
	commits, parts, err := s.loadCommitsRaw(ctx, commitIDs)
	if err != nil {
		return nil, err
	}
	checks := make([]PRCheck, 0, 4)
	if len(commits) == 0 {
		checks = append(checks, PRCheck{
			ID:     "commits",
			Name:   "Commits selected",
			Status: "fail",
			Detail: "Select at least one commit to compare and open a Pull Request.",
		})
		return &PRPreview{
			BaseRevision: liveRev,
			Diff:         &DiffSummary{BaseRevision: liveRev, Items: []DiffItem{}, Domains: map[string]DomainDiff{}},
			Commits:      []Commit{},
			Checks:       checks,
			CanCreate:    false,
		}, nil
	}

	mergedCount := 0
	staleCount := 0
	for _, c := range commits {
		if c.MergedPRID != nil && *c.MergedPRID != "" {
			mergedCount++
		}
		if c.BaseRevision < liveRev {
			staleCount++
		}
	}
	if mergedCount > 0 {
		checks = append(checks, PRCheck{
			ID:     "commits",
			Name:   "Commits selected",
			Status: "warn",
			Detail: fmt.Sprintf("%d commit(s) selected (%d already merged in an earlier PR)", len(commits), mergedCount),
		})
	} else {
		checks = append(checks, PRCheck{
			ID:     "commits",
			Name:   "Commits selected",
			Status: "pass",
			Detail: fmt.Sprintf("%d unmerged commit(s) ready to bundle", len(commits)),
		})
	}

	if staleCount > 0 {
		checks = append(checks, PRCheck{
			ID:     "base_sync",
			Name:   "Base revision sync",
			Status: "warn",
			Detail: fmt.Sprintf("%d commit(s) were created against an older revision than live rev #%d — review diff carefully for conflicts", staleCount, liveRev),
		})
	} else {
		checks = append(checks, PRCheck{
			ID:     "base_sync",
			Name:   "Base revision sync",
			Status: "pass",
			Detail: fmt.Sprintf("All commits align with live Release rev #%d", liveRev),
		})
	}

	merged := mergeCommitPayloads(parts)
	payloadBytes, _ := json.Marshal(merged)
	diff, err := s.ComputePayloadDiff(ctx, merged.Mode, payloadBytes)
	if err != nil {
		return nil, err
	}

	baseDraft, err := s.syncSvc.ReadWorkingDraft(ctx)
	if err != nil {
		return nil, err
	}
	canCreate := true
	summary := fmt.Sprintf("commits=%d listeners=%d upstreams=%d routes=%d plugins=%d",
		len(commits), len(merged.Listeners), len(merged.Upstreams), len(merged.Routes), len(merged.Plugins))
	contentHash := ""

	targetDraft, applyErr := applyImportToWorkingDraft(baseDraft, merged, s.secrets)
	if applyErr != nil {
		canCreate = false
		checks = append(checks, PRCheck{
			ID:     "compiler",
			Name:   "Schema & reference compiler",
			Status: "fail",
			Detail: applyErr.Error(),
		})
	} else {
		compiled, compErr := s.syncSvc.CompilePreview(ctx, targetDraft, liveRev+1)
		if compErr != nil {
			canCreate = false
			checks = append(checks, PRCheck{
				ID:     "compiler",
				Name:   "Schema & reference compiler",
				Status: "fail",
				Detail: compErr.Error(),
			})
		} else {
			summary = compiled.Summary
			contentHash = compiled.ContentHash
			checks = append(checks, PRCheck{
				ID:     "compiler",
				Name:   "Schema & reference compiler",
				Status: "pass",
				Detail: fmt.Sprintf("Compiled cleanly (%s) · hash %s", compiled.Summary, compiled.ContentHash[:12]),
			})
		}
	}

	if diff.HasChanges {
		checks = append(checks, PRCheck{
			ID:     "diff",
			Name:   "Effective config diff",
			Status: "pass",
			Detail: fmt.Sprintf("+%d added · ~%d modified · -%d removed vs live rev #%d", diff.Added, diff.Modified, diff.Removed, liveRev),
		})
	} else {
		checks = append(checks, PRCheck{
			ID:     "diff",
			Name:   "Effective config diff",
			Status: "warn",
			Detail: fmt.Sprintf("No net difference against live rev #%d", liveRev),
		})
	}

	return &PRPreview{
		BaseRevision: liveRev,
		Diff:         diff,
		Commits:      commits,
		Checks:       checks,
		CanCreate:    canCreate,
		Summary:      summary,
		ContentHash:  contentHash,
	}, nil
}

func (s *Service) DeleteCommit(ctx context.Context, id string) error {
	res, err := s.store.Exec(ctx, `DELETE FROM change_commits WHERE id = ?`, id)
	if err != nil {
		return errx.Internal("delete commit", err)
	}
	affected, _ := res.RowsAffected()
	if affected == 0 {
		return errx.NotFound("commit_not_found", fmt.Sprintf("commit %q not found", id))
	}
	return nil
}

func (s *Service) CreatePR(ctx context.Context, actor user.Actor, title, desc, kind string, commitIDs []string) (*ChangeRequest, error) {
	title = strings.TrimSpace(title)
	if len(title) < 2 || len(title) > 200 {
		return nil, errx.Validation("invalid_title", "PR title must be 2..200 characters")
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
			return nil, errx.Validation("missing_commits", "commit_bundle PR requires at least one commit_id")
		}
		commits, parts, err := s.loadCommitsRaw(ctx, commitIDs)
		if err != nil {
			return nil, err
		}
		commitIDs = make([]string, 0, len(commits))
		for _, c := range commits {
			commitIDs = append(commitIDs, c.ID)
		}
		merged := mergeCommitPayloads(parts)
		payloadBytes, _ = json.Marshal(merged)
		sum := sha256.Sum256(payloadBytes)
		payloadHash = hex.EncodeToString(sum[:])

		diff, err := s.ComputePayloadDiff(ctx, merged.Mode, payloadBytes)
		if err != nil {
			return nil, err
		}
		baseDraft, err := s.syncSvc.ReadWorkingDraft(ctx)
		if err != nil {
			return nil, err
		}
		targetDraft, err := applyImportToWorkingDraft(baseDraft, merged, s.secrets)
		if err != nil {
			return nil, err
		}
		compiled, err := s.syncSvc.CompilePreview(ctx, targetDraft, diff.BaseRevision+1)
		if err != nil {
			return nil, err
		}
		diffBytes, _ = json.Marshal(diff)
		baseRev = diff.BaseRevision
		mode = merged.Mode
		summary = compiled.Summary
	} else {
		return nil, errx.Validation("invalid_pr_kind", "kind must be 'draft_release' or 'commit_bundle'")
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
	`, errx.NewID("pr"), kind, title, strings.TrimSpace(desc), mode, baseRev,
		string(cidBytes), string(payloadBytes), payloadHash, string(diffBytes), summary,
		actor.ID, actor.Username,
	).Scan(
		&pr.ID, &pr.Kind, &pr.Title, &pr.Description, &pr.Status, &pr.Mode, &pr.BaseRevision,
		db.ScanJSON(&cidsRaw), db.ScanJSON(&pr.Payload), &pr.PayloadHash, db.ScanJSON(&pr.Diff), &pr.Summary,
		&pr.AuthorID, &pr.AuthorName, &pr.ReviewerID, &pr.ReviewerName, &pr.ReviewComment,
		&pr.AppliedRevision, db.ScanTime(&pr.CreatedAt), db.ScanTime(&pr.UpdatedAt), db.ScanNullTime(&pr.ReviewedAt), db.ScanNullTime(&pr.MergedAt),
	)
	if err != nil {
		return nil, errx.Internal("create change request", err)
	}
	_ = json.Unmarshal(cidsRaw, &pr.CommitIDs)
	pr.Payload = secretbox.RedactJSON(pr.Payload, secretbox.AllConfigSecretKeys())
	pr.Diff = secretbox.RedactJSON(pr.Diff, secretbox.AllConfigSecretKeys())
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
		return nil, errx.Internal("list change requests", err)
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
			return nil, errx.Internal("scan change request", err)
		}
		_ = json.Unmarshal(cidsRaw, &pr.CommitIDs)
		pr.Payload = secretbox.RedactJSON(pr.Payload, secretbox.AllConfigSecretKeys())
		pr.Diff = secretbox.RedactJSON(pr.Diff, secretbox.AllConfigSecretKeys())
		out = append(out, pr)
	}
	if out == nil {
		out = []ChangeRequest{}
	}
	return out, nil
}

func (s *Service) getPRRaw(ctx context.Context, id string) (*ChangeRequest, error) {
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
		return nil, errx.NotFound("pr_not_found", fmt.Sprintf("change request %q not found", id))
	}
	if err != nil {
		return nil, errx.Internal("get change request", err)
	}
	_ = json.Unmarshal(cidsRaw, &pr.CommitIDs)
	return &pr, nil
}

func (s *Service) GetPR(ctx context.Context, id string) (*ChangeRequest, error) {
	pr, err := s.getPRRaw(ctx, id)
	if err != nil {
		return nil, err
	}
	pr.Payload = secretbox.RedactJSON(pr.Payload, secretbox.AllConfigSecretKeys())
	pr.Diff = secretbox.RedactJSON(pr.Diff, secretbox.AllConfigSecretKeys())
	return pr, nil
}

func (s *Service) GetPRDetail(ctx context.Context, id string) (*ChangeRequestDetail, error) {
	rawPR, err := s.getPRRaw(ctx, id)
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
	staleBase := (rawPR.Status == "open" || rawPR.Status == "approved") && liveRev > rawPR.BaseRevision

	commits := []Commit{}
	if len(rawPR.CommitIDs) > 0 {
		if loaded, _, err := s.loadCommitsRaw(ctx, rawPR.CommitIDs); err == nil {
			commits = loaded
		}
	}

	checks := make([]PRCheck, 0, 3)
	if staleBase {
		checks = append(checks, PRCheck{
			ID:     "base_sync",
			Name:   "Base revision sync",
			Status: "fail",
			Detail: fmt.Sprintf("Base rev #%d is behind live rev #%d — rebase and re-approve required", rawPR.BaseRevision, liveRev),
		})
	} else {
		checks = append(checks, PRCheck{
			ID:     "base_sync",
			Name:   "Base revision sync",
			Status: "pass",
			Detail: fmt.Sprintf("Up to date with live Release rev #%d", liveRev),
		})
	}

	if rawPR.Status == "open" || rawPR.Status == "approved" {
		if rawPR.Kind == "commit_bundle" {
			var importReq configops.ImportRequest
			if json.Unmarshal(rawPR.Payload, &importReq) == nil {
				if baseDraft, err := s.syncSvc.ReadWorkingDraft(ctx); err == nil {
					if targetDraft, err := applyImportToWorkingDraft(baseDraft, importReq, s.secrets); err != nil {
						checks = append(checks, PRCheck{ID: "compiler", Name: "Schema & reference compiler", Status: "fail", Detail: err.Error()})
					} else if compiled, err := s.syncSvc.CompilePreview(ctx, targetDraft, liveRev+1); err != nil {
						checks = append(checks, PRCheck{ID: "compiler", Name: "Schema & reference compiler", Status: "fail", Detail: err.Error()})
					} else {
						checks = append(checks, PRCheck{ID: "compiler", Name: "Schema & reference compiler", Status: "pass", Detail: fmt.Sprintf("Compiled cleanly (%s)", compiled.Summary)})
					}
				}
			}
		} else {
			checks = append(checks, PRCheck{ID: "compiler", Name: "Schema & reference compiler", Status: "pass", Detail: rawPR.Summary})
		}
	}

	switch rawPR.Status {
	case "approved", "merged":
		reviewer := "reviewer"
		if rawPR.ReviewerName != nil && *rawPR.ReviewerName != "" {
			reviewer = *rawPR.ReviewerName
		}
		checks = append(checks, PRCheck{ID: "review", Name: "Peer review approval", Status: "pass", Detail: fmt.Sprintf("Approved by %s", reviewer)})
	case "rejected":
		checks = append(checks, PRCheck{ID: "review", Name: "Peer review approval", Status: "fail", Detail: "Changes requested / rejected"})
	default:
		checks = append(checks, PRCheck{ID: "review", Name: "Peer review approval", Status: "warn", Detail: "Waiting for peer review approval before merge"})
	}

	var ds DiffSummary
	if len(rawPR.Diff) > 0 && json.Unmarshal(rawPR.Diff, &ds) == nil && ds.Items != nil {
		// Use stored diff snapshot.
	} else {
		ds.Items = []DiffItem{}
	}
	redacted := *rawPR
	redacted.Payload = secretbox.RedactJSON(redacted.Payload, secretbox.AllConfigSecretKeys())
	redacted.Diff = secretbox.RedactJSON(redacted.Diff, secretbox.AllConfigSecretKeys())
	return &ChangeRequestDetail{
		ChangeRequest: redacted,
		LiveRevision:  liveRev,
		StaleBase:     staleBase,
		DiffSummary:   &ds,
		Comments:      comments,
		Commits:       commits,
		Checks:        checks,
	}, nil
}

func (s *Service) RebasePR(ctx context.Context, id string) (*ChangeRequestDetail, error) {
	pr, err := s.getPRRaw(ctx, id)
	if err != nil {
		return nil, err
	}
	if pr.Status != "open" && pr.Status != "approved" {
		return nil, errx.Conflict("pr_not_rebaseable", fmt.Sprintf("cannot rebase change request in status %q", pr.Status), nil)
	}

	var baseRev uint64
	var payloadBytes, diffBytes []byte
	var payloadHash, summary string

	if pr.Kind == "draft_release" {
		diff, compiled, err := s.ComputeDraftDiff(ctx)
		if err != nil {
			return nil, err
		}
		draft, err := s.syncSvc.ReadWorkingDraft(ctx)
		if err != nil {
			return nil, err
		}
		baseRev = diff.BaseRevision
		payloadBytes, _ = json.Marshal(draft)
		diffBytes, _ = json.Marshal(diff)
		payloadHash = compiled.ContentHash
		summary = compiled.Summary
	} else {
		diff, err := s.ComputePayloadDiff(ctx, pr.Mode, pr.Payload)
		if err != nil {
			return nil, err
		}
		baseRev = diff.BaseRevision
		payloadBytes = pr.Payload
		diffBytes, _ = json.Marshal(diff)
		payloadHash = pr.PayloadHash
		summary = pr.Summary
	}

	now := s.store.NowArg()
	res, err := s.store.Exec(ctx, `
		UPDATE change_requests
		SET status = 'open',
		    base_revision = ?,
		    payload_json = ?,
		    payload_hash = ?,
		    diff_json = ?,
		    summary = ?,
		    reviewer_id = NULL,
		    reviewer_name = NULL,
		    review_comment = '',
		    reviewed_at = NULL,
		    updated_at = ?
		WHERE id = ? AND status = ? AND base_revision = ?
	`, baseRev, string(payloadBytes), payloadHash, string(diffBytes), summary, now, id, pr.Status, pr.BaseRevision)
	if err != nil {
		return nil, errx.Internal("rebase change request", err)
	}
	if affected, _ := res.RowsAffected(); affected == 0 {
		return nil, errx.Conflict("pr_state_changed", "change request was updated concurrently by another user; refresh and try again", nil)
	}
	return s.GetPRDetail(ctx, id)
}

func (s *Service) ListComments(ctx context.Context, prID string) ([]PRComment, error) {
	rows, err := s.store.Query(ctx, `
		SELECT id, pr_id, author_id, author_name, body, created_at
		FROM pr_comments WHERE pr_id = ? ORDER BY id ASC
	`, prID)
	if err != nil {
		return nil, errx.Internal("list pr comments", err)
	}
	defer func() { _ = rows.Close() }()
	var out []PRComment
	for rows.Next() {
		var cm PRComment
		if err := rows.Scan(&cm.ID, &cm.PRID, &cm.AuthorID, &cm.AuthorName, &cm.Body, db.ScanTime(&cm.CreatedAt)); err != nil {
			return nil, errx.Internal("scan pr comment", err)
		}
		out = append(out, cm)
	}
	if out == nil {
		out = []PRComment{}
	}
	return out, nil
}

func (s *Service) AddComment(ctx context.Context, prID string, actor user.Actor, body string) (*PRComment, error) {
	body = strings.TrimSpace(body)
	if body == "" || len(body) > 4000 {
		return nil, errx.Validation("invalid_comment", "comment body must be 1..4000 characters")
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
		return nil, errx.Internal("add pr comment", err)
	}
	return &cm, nil
}

func (s *Service) ReviewPR(ctx context.Context, id string, actor user.Actor, approve bool, comment string) (*ChangeRequest, error) {
	pr, err := s.GetPR(ctx, id)
	if err != nil {
		return nil, err
	}
	if pr.Status != "open" {
		return nil, errx.Conflict("pr_not_open", fmt.Sprintf("change request is already %q", pr.Status), nil)
	}
	if approve && pr.AuthorID == actor.ID && actor.Role != "admin" {
		return nil, errx.Forbidden("self_approval_forbidden", "non-admin authors cannot approve their own change request")
	}

	nextStatus := "rejected"
	if approve {
		nextStatus = "approved"
	}
	now := s.store.NowArg()
	res, err := s.store.Exec(ctx, `
		UPDATE change_requests
		SET status = ?, reviewer_id = ?, reviewer_name = ?, review_comment = ?,
		    reviewed_at = ?, updated_at = ?
		WHERE id = ? AND status = 'open'
	`, nextStatus, actor.ID, actor.Username, strings.TrimSpace(comment), now, now, id)
	if err != nil {
		return nil, errx.Internal("update PR review", err)
	}
	if affected, _ := res.RowsAffected(); affected == 0 {
		return nil, errx.Conflict("pr_state_changed", "change request was already reviewed, rebased, or updated concurrently", nil)
	}
	return s.GetPR(ctx, id)
}

func (s *Service) MergePR(ctx context.Context, id string, actor user.Actor) (*ChangeRequest, *syncbranch.Release, error) {
	pr, err := s.getPRRaw(ctx, id)
	if err != nil {
		return nil, nil, err
	}
	if pr.Status != "approved" {
		return nil, nil, errx.Conflict("pr_not_approved", fmt.Sprintf("change request must be 'approved' before merge (current: %q)", pr.Status), nil)
	}

	if err := s.store.WithReleaseLock(ctx, func(tx *db.Tx) error {
		var maxRev uint64
		if err := tx.QueryRow(ctx, `SELECT COALESCE(MAX(revision), 0) FROM releases`).Scan(&maxRev); err != nil {
			return errx.Internal("read live revision", err)
		}
		if maxRev > pr.BaseRevision {
			return errx.Conflict(
				"stale_pr_base",
				fmt.Sprintf("change request base revision (%d) is behind live revision (%d); rebase and re-approve before merging", pr.BaseRevision, maxRev),
				nil,
			)
		}
		var mergingCount int
		if err := tx.QueryRow(ctx, `SELECT COUNT(*) FROM change_requests WHERE status = 'merging'`).Scan(&mergingCount); err != nil {
			return errx.Internal("check active merge", err)
		}
		if mergingCount > 0 {
			return errx.Conflict("merge_in_progress", "another change request is currently merging; refresh and retry", nil)
		}
		now := s.store.NowArg()
		claimRes, err := tx.Exec(ctx, `
			UPDATE change_requests SET status = 'merging', updated_at = ?
			WHERE id = ? AND status = 'approved'
		`, now, id)
		if err != nil {
			return errx.Internal("claim PR merge", err)
		}
		if affected, _ := claimRes.RowsAffected(); affected == 0 {
			return errx.Conflict("pr_not_approved", "change request is no longer in 'approved' state (already merging or merged)", nil)
		}
		return nil
	}); err != nil {
		return nil, nil, err
	}

	revertClaim := func() {
		_, _ = s.store.Exec(ctx, `UPDATE change_requests SET status = 'approved', updated_at = ? WHERE id = ? AND status = 'merging'`, s.store.NowArg(), id)
	}

	var rel *syncbranch.Release
	prID := pr.ID
	expectedBase := pr.BaseRevision
	if pr.Kind == "commit_bundle" {
		var importReq configops.ImportRequest
		if err := json.Unmarshal(pr.Payload, &importReq); err != nil {
			revertClaim()
			return nil, nil, errx.Internal("decode PR commit payload", err)
		}
		if _, err := s.cfgSvc.ApplyToDraft(ctx, importReq); err != nil {
			revertClaim()
			return nil, nil, err
		}
		rel, err = s.syncSvc.PublishWorkingDraftAtBase(ctx, &expectedBase, pr.Title, &prID, actor.Username)
		if err != nil {
			revertClaim()
			return nil, nil, err
		}
	} else {
		var draft syncbranch.WorkingDraft
		if err := json.Unmarshal(pr.Payload, &draft); err != nil {
			revertClaim()
			return nil, nil, errx.Internal("decode PR draft snapshot", err)
		}
		rel, err = s.syncSvc.PublishDraftAtBase(ctx, draft, &expectedBase, pr.Title, &prID, actor.Username)
		if err != nil {
			revertClaim()
			return nil, nil, err
		}
	}

	mergedAt := s.store.NowArg()
	_, err = s.store.Exec(ctx, `
		UPDATE change_requests
		SET status = 'merged', applied_revision = ?, merged_at = ?, updated_at = ?
		WHERE id = ?
	`, rel.Revision, mergedAt, mergedAt, id)
	if err != nil {
		return nil, rel, errx.Internal("mark PR merged", err)
	}
	for _, cid := range pr.CommitIDs {
		_, _ = s.store.Exec(ctx, `UPDATE change_commits SET merged_pr_id = ? WHERE id = ? AND merged_pr_id IS NULL`, id, cid)
	}
	updated, err := s.GetPR(ctx, id)
	return updated, rel, err
}

func (s *Service) ListDiscussions(ctx context.Context, status string) ([]Discussion, error) {
	status = strings.ToLower(strings.TrimSpace(status))
	rows, err := s.store.Query(ctx, `
		SELECT d.id, d.title, d.body, d.status, d.labels_json, d.linked_pr_id,
		       d.author_id, d.author_name,
		       (SELECT COUNT(*) FROM discussion_comments dc WHERE dc.discussion_id = d.id) AS comment_count,
		       d.created_at, d.updated_at, d.closed_at
		FROM discussions d
		WHERE (? = '' OR d.status = ?)
		ORDER BY d.updated_at DESC LIMIT 200
	`, status, status)
	if err != nil {
		return nil, errx.Internal("list discussions", err)
	}
	defer func() { _ = rows.Close() }()
	var out []Discussion
	for rows.Next() {
		var d Discussion
		var labelsRaw json.RawMessage
		if err := rows.Scan(
			&d.ID, &d.Title, &d.Body, &d.Status, db.ScanJSON(&labelsRaw), &d.LinkedPRID,
			&d.AuthorID, &d.AuthorName, &d.CommentCount,
			db.ScanTime(&d.CreatedAt), db.ScanTime(&d.UpdatedAt), db.ScanNullTime(&d.ClosedAt),
		); err != nil {
			return nil, errx.Internal("scan discussion", err)
		}
		_ = json.Unmarshal(labelsRaw, &d.Labels)
		if d.Labels == nil {
			d.Labels = []string{}
		}
		out = append(out, d)
	}
	if out == nil {
		out = []Discussion{}
	}
	return out, nil
}

func (s *Service) getDiscussion(ctx context.Context, id string) (*Discussion, error) {
	var d Discussion
	var labelsRaw json.RawMessage
	err := s.store.QueryRow(ctx, `
		SELECT d.id, d.title, d.body, d.status, d.labels_json, d.linked_pr_id,
		       d.author_id, d.author_name,
		       (SELECT COUNT(*) FROM discussion_comments dc WHERE dc.discussion_id = d.id) AS comment_count,
		       d.created_at, d.updated_at, d.closed_at
		FROM discussions d WHERE d.id = ?
	`, id).Scan(
		&d.ID, &d.Title, &d.Body, &d.Status, db.ScanJSON(&labelsRaw), &d.LinkedPRID,
		&d.AuthorID, &d.AuthorName, &d.CommentCount,
		db.ScanTime(&d.CreatedAt), db.ScanTime(&d.UpdatedAt), db.ScanNullTime(&d.ClosedAt),
	)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("discussion_not_found", fmt.Sprintf("discussion %q not found", id))
	}
	if err != nil {
		return nil, errx.Internal("get discussion", err)
	}
	_ = json.Unmarshal(labelsRaw, &d.Labels)
	if d.Labels == nil {
		d.Labels = []string{}
	}
	return &d, nil
}

func (s *Service) GetDiscussionDetail(ctx context.Context, id string) (*DiscussionDetail, error) {
	d, err := s.getDiscussion(ctx, id)
	if err != nil {
		return nil, err
	}
	rows, err := s.store.Query(ctx, `
		SELECT id, discussion_id, author_id, author_name, body, created_at
		FROM discussion_comments WHERE discussion_id = ? ORDER BY id ASC
	`, id)
	if err != nil {
		return nil, errx.Internal("list discussion comments", err)
	}
	defer func() { _ = rows.Close() }()
	var comments []DiscussionComment
	for rows.Next() {
		var cm DiscussionComment
		if err := rows.Scan(&cm.ID, &cm.DiscussionID, &cm.AuthorID, &cm.AuthorName, &cm.Body, db.ScanTime(&cm.CreatedAt)); err != nil {
			return nil, errx.Internal("scan discussion comment", err)
		}
		comments = append(comments, cm)
	}
	if comments == nil {
		comments = []DiscussionComment{}
	}
	return &DiscussionDetail{
		Discussion: *d,
		Comments:   comments,
	}, nil
}

func (s *Service) CreateDiscussion(ctx context.Context, actor user.Actor, title, body string, labels []string, linkedPRID string) (*Discussion, error) {
	title = strings.TrimSpace(title)
	if len(title) < 2 || len(title) > 200 {
		return nil, errx.Validation("invalid_title", "discussion title must be 2..200 characters")
	}
	body = strings.TrimSpace(body)
	if len(body) > 8000 {
		return nil, errx.Validation("invalid_body", "discussion body must be at most 8000 characters")
	}

	seen := map[string]struct{}{}
	cleanLabels := make([]string, 0, len(labels))
	for _, raw := range labels {
		lbl := strings.ToLower(strings.TrimSpace(raw))
		if lbl == "" || len(lbl) > 40 {
			continue
		}
		if _, dup := seen[lbl]; dup {
			continue
		}
		seen[lbl] = struct{}{}
		cleanLabels = append(cleanLabels, lbl)
		if len(cleanLabels) >= 16 {
			break
		}
	}
	labelsBytes, _ := json.Marshal(cleanLabels)

	var linkedPR *string
	linkedPRID = strings.TrimSpace(linkedPRID)
	if linkedPRID != "" {
		if _, err := s.GetPR(ctx, linkedPRID); err != nil {
			return nil, err
		}
		linkedPR = &linkedPRID
	}

	var d Discussion
	var labelsRaw json.RawMessage
	err := s.store.QueryRow(ctx, `
		INSERT INTO discussions (id, title, body, status, labels_json, linked_pr_id, author_id, author_name)
		VALUES (?, ?, ?, 'open', ?, ?, ?, ?)
		RETURNING id, title, body, status, labels_json, linked_pr_id, author_id, author_name, created_at, updated_at, closed_at
	`, errx.NewID("dsc"), title, body, string(labelsBytes), linkedPR, actor.ID, actor.Username).Scan(
		&d.ID, &d.Title, &d.Body, &d.Status, db.ScanJSON(&labelsRaw), &d.LinkedPRID,
		&d.AuthorID, &d.AuthorName, db.ScanTime(&d.CreatedAt), db.ScanTime(&d.UpdatedAt), db.ScanNullTime(&d.ClosedAt),
	)
	if err != nil {
		return nil, errx.Internal("create discussion", err)
	}
	_ = json.Unmarshal(labelsRaw, &d.Labels)
	if d.Labels == nil {
		d.Labels = []string{}
	}
	return &d, nil
}

func (s *Service) AddDiscussionComment(ctx context.Context, id string, actor user.Actor, body string) (*DiscussionComment, error) {
	body = strings.TrimSpace(body)
	if body == "" || len(body) > 4000 {
		return nil, errx.Validation("invalid_comment", "comment body must be 1..4000 characters")
	}
	if _, err := s.getDiscussion(ctx, id); err != nil {
		return nil, err
	}
	var cm DiscussionComment
	err := s.store.QueryRow(ctx, `
		INSERT INTO discussion_comments (discussion_id, author_id, author_name, body)
		VALUES (?, ?, ?, ?)
		RETURNING id, discussion_id, author_id, author_name, body, created_at
	`, id, actor.ID, actor.Username, body).Scan(
		&cm.ID, &cm.DiscussionID, &cm.AuthorID, &cm.AuthorName, &cm.Body, db.ScanTime(&cm.CreatedAt),
	)
	if err != nil {
		return nil, errx.Internal("add discussion comment", err)
	}
	_, _ = s.store.Exec(ctx, `UPDATE discussions SET updated_at = ? WHERE id = ?`, s.store.NowArg(), id)
	return &cm, nil
}

func (s *Service) SetDiscussionStatus(ctx context.Context, id, status string) (*Discussion, error) {
	status = strings.ToLower(strings.TrimSpace(status))
	if status != "open" && status != "closed" {
		return nil, errx.Validation("invalid_status", "status must be 'open' or 'closed'")
	}
	if _, err := s.getDiscussion(ctx, id); err != nil {
		return nil, err
	}
	now := s.store.NowArg()
	var closedAt any
	if status == "closed" {
		closedAt = now
	}
	if _, err := s.store.Exec(ctx, `
		UPDATE discussions SET status = ?, closed_at = ?, updated_at = ? WHERE id = ?
	`, status, closedAt, now, id); err != nil {
		return nil, errx.Internal("update discussion status", err)
	}
	return s.getDiscussion(ctx, id)
}
