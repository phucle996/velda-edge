package configops

import (
	"context"
	"encoding/json"
	"fmt"
	"strings"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/etp"
	"github.com/phucle/velda-edge/control-plane/internal/listener"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/plugin"
	"github.com/phucle/velda-edge/control-plane/internal/route"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
	tlspkg "github.com/phucle/velda-edge/control-plane/internal/tls"
	"github.com/phucle/velda-edge/control-plane/internal/upstream"
)

type Service struct {
	store     *db.Store
	syncSvc   *syncbranch.Service
	listeners *listener.Repository
	upstreams *upstream.Repository
	tlsRepo   *tlspkg.Repository
	etps      *etp.Repository
	plugins   *plugin.Repository
	routes    *route.Repository
}

func NewService(
	store *db.Store,
	syncSvc *syncbranch.Service,
	listeners *listener.Repository,
	upstreams *upstream.Repository,
	tlsRepo *tlspkg.Repository,
	etps *etp.Repository,
	plugins *plugin.Repository,
	routes *route.Repository,
) *Service {
	return &Service{
		store:     store,
		syncSvc:   syncSvc,
		listeners: listeners,
		upstreams: upstreams,
		tlsRepo:   tlsRepo,
		etps:      etps,
		plugins:   plugins,
		routes:    routes,
	}
}

var validExportSections = map[string]bool{
	"listeners":       true,
	"upstreams":       true,
	"tls":             true,
	"etp":             true,
	"plugins":         true,
	"routes":          true,
	"active_release":  true,
	"releases":        true,
	"commits":         true,
	"prs":             true,
	"discussions":     true,
	"roles":           true,
	"obs_connections": true,
}

func ParseExportInclude(raw string, includeReleases bool) (map[string]bool, error) {
	trimmed := strings.TrimSpace(raw)
	if trimmed == "" {
		out := map[string]bool{
			"active_release": true,
			"listeners":      true,
			"upstreams":      true,
			"tls":            true,
			"etp":            true,
			"plugins":        true,
			"routes":         true,
		}
		if includeReleases {
			out["releases"] = true
		}
		return out, nil
	}

	out := map[string]bool{}
	for _, part := range strings.Split(trimmed, ",") {
		k := strings.ToLower(strings.TrimSpace(part))
		if k == "" {
			continue
		}
		if !validExportSections[k] {
			return nil, errx.Validation("invalid_include", fmt.Sprintf("unknown export section %q", k))
		}
		out[k] = true
	}
	if len(out) == 0 {
		return nil, errx.Validation("invalid_include", "include must specify at least one valid section")
	}
	return out, nil
}

func (s *Service) Export(ctx context.Context, include map[string]bool) (*ExportBundle, error) {
	if len(include) == 0 {
		include, _ = ParseExportInclude("", false)
	}
	bundle := &ExportBundle{
		SchemaVersion: 1,
		ExportedAt:    time.Now().UTC(),
	}

	if include["listeners"] || include["upstreams"] || include["tls"] || include["etp"] || include["plugins"] || include["routes"] {
		draft, err := s.syncSvc.ReadWorkingDraft(ctx)
		if err != nil {
			return nil, err
		}
		if include["listeners"] {
			v := draft.Listeners
			if v == nil {
				v = []listener.Listener{}
			}
			bundle.Listeners = &v
		}
		if include["upstreams"] {
			v := draft.Upstreams
			if v == nil {
				v = []upstream.Upstream{}
			}
			bundle.Upstreams = &v
		}
		if include["tls"] {
			v := draft.TLS
			if v == nil {
				v = []tlspkg.Profile{}
			}
			bundle.TLS = &v
		}
		if include["etp"] {
			v := draft.ETPs
			if v == nil {
				v = []etp.ETP{}
			}
			bundle.ETPs = &v
		}
		if include["plugins"] {
			v := draft.Plugins
			if v == nil {
				v = []plugin.Plugin{}
			}
			bundle.Plugins = &v
		}
		if include["routes"] {
			v := draft.Routes
			if v == nil {
				v = []route.Route{}
			}
			bundle.Routes = &v
		}
	}

	if include["active_release"] {
		if active, err := s.syncSvc.GetActiveRelease(ctx); err == nil && active != nil {
			bundle.ActiveRelease = active
		}
	}
	if include["releases"] {
		rels, err := s.syncSvc.ListReleases(ctx, 50)
		if err != nil {
			return nil, err
		}
		if rels == nil {
			rels = []syncbranch.Release{}
		}
		bundle.Releases = &rels
	}
	if include["commits"] {
		commits, err := s.exportCommits(ctx)
		if err != nil {
			return nil, err
		}
		bundle.Commits = &commits
	}
	if include["prs"] {
		prs, err := s.exportPRs(ctx)
		if err != nil {
			return nil, err
		}
		bundle.PRs = &prs
	}
	if include["discussions"] {
		discussions, err := s.exportDiscussions(ctx)
		if err != nil {
			return nil, err
		}
		bundle.Discussions = &discussions
	}
	if include["roles"] {
		roles, err := s.exportRoles(ctx)
		if err != nil {
			return nil, err
		}
		bundle.Roles = &roles
	}
	if include["obs_connections"] {
		conns, err := s.exportObsConnections(ctx)
		if err != nil {
			return nil, err
		}
		bundle.ObsConnections = &conns
	}
	return bundle, nil
}

func (s *Service) exportCommits(ctx context.Context) ([]ExportCommit, error) {
	rows, err := s.store.Query(ctx, `
		SELECT id, author_id, author_name, base_revision, mode, message, payload_json, payload_hash, summary, created_at
		FROM change_commits ORDER BY created_at DESC LIMIT 500
	`)
	if err != nil {
		return nil, errx.Internal("export commits", err)
	}
	defer func() { _ = rows.Close() }()
	out := []ExportCommit{}
	for rows.Next() {
		var c ExportCommit
		if err := rows.Scan(&c.ID, &c.AuthorID, &c.AuthorName, &c.BaseRevision, &c.Mode, &c.Message, db.ScanJSON(&c.Payload), &c.PayloadHash, &c.Summary, db.ScanTime(&c.CreatedAt)); err != nil {
			return nil, errx.Internal("scan export commit", err)
		}
		out = append(out, c)
	}
	return out, nil
}

func (s *Service) exportPRs(ctx context.Context) ([]ExportPR, error) {
	rows, err := s.store.Query(ctx, `
		SELECT id, kind, title, description, status, mode, base_revision,
		       commit_ids_json, payload_json, payload_hash, diff_json, summary,
		       author_id, author_name, reviewer_id, reviewer_name, review_comment,
		       applied_revision, created_at, updated_at, reviewed_at, merged_at
		FROM change_requests ORDER BY created_at DESC LIMIT 500
	`)
	if err != nil {
		return nil, errx.Internal("export prs", err)
	}
	defer func() { _ = rows.Close() }()
	out := []ExportPR{}
	for rows.Next() {
		var pr ExportPR
		var cidsRaw json.RawMessage
		if err := rows.Scan(
			&pr.ID, &pr.Kind, &pr.Title, &pr.Description, &pr.Status, &pr.Mode, &pr.BaseRevision,
			db.ScanJSON(&cidsRaw), db.ScanJSON(&pr.Payload), &pr.PayloadHash, db.ScanJSON(&pr.Diff), &pr.Summary,
			&pr.AuthorID, &pr.AuthorName, &pr.ReviewerID, &pr.ReviewerName, &pr.ReviewComment,
			&pr.AppliedRevision, db.ScanTime(&pr.CreatedAt), db.ScanTime(&pr.UpdatedAt), db.ScanNullTime(&pr.ReviewedAt), db.ScanNullTime(&pr.MergedAt),
		); err != nil {
			return nil, errx.Internal("scan export pr", err)
		}
		_ = json.Unmarshal(cidsRaw, &pr.CommitIDs)
		if pr.CommitIDs == nil {
			pr.CommitIDs = []string{}
		}
		out = append(out, pr)
	}
	return out, nil
}

func (s *Service) exportDiscussions(ctx context.Context) ([]ExportDiscussion, error) {
	rows, err := s.store.Query(ctx, `
		SELECT id, title, body, status, labels_json, linked_pr_id, author_id, author_name, created_at, updated_at, closed_at
		FROM discussions ORDER BY updated_at DESC LIMIT 500
	`)
	if err != nil {
		return nil, errx.Internal("export discussions", err)
	}
	out := []ExportDiscussion{}
	idxByID := map[string]int{}
	for rows.Next() {
		var d ExportDiscussion
		var labelsRaw json.RawMessage
		if err := rows.Scan(
			&d.ID, &d.Title, &d.Body, &d.Status, db.ScanJSON(&labelsRaw), &d.LinkedPRID,
			&d.AuthorID, &d.AuthorName, db.ScanTime(&d.CreatedAt), db.ScanTime(&d.UpdatedAt), db.ScanNullTime(&d.ClosedAt),
		); err != nil {
			_ = rows.Close()
			return nil, errx.Internal("scan export discussion", err)
		}
		_ = json.Unmarshal(labelsRaw, &d.Labels)
		if d.Labels == nil {
			d.Labels = []string{}
		}
		d.Comments = []ExportDiscussionComment{}
		idxByID[d.ID] = len(out)
		out = append(out, d)
	}
	_ = rows.Close()

	if len(out) == 0 {
		return out, nil
	}

	cRows, err := s.store.Query(ctx, `
		SELECT id, discussion_id, author_id, author_name, body, created_at
		FROM discussion_comments ORDER BY id ASC
	`)
	if err != nil {
		return nil, errx.Internal("export discussion comments", err)
	}
	defer func() { _ = cRows.Close() }()
	for cRows.Next() {
		var cm ExportDiscussionComment
		var discID string
		if err := cRows.Scan(&cm.ID, &discID, &cm.AuthorID, &cm.AuthorName, &cm.Body, db.ScanTime(&cm.CreatedAt)); err != nil {
			return nil, errx.Internal("scan export discussion comment", err)
		}
		if idx, ok := idxByID[discID]; ok {
			out[idx].Comments = append(out[idx].Comments, cm)
		}
	}
	return out, nil
}

func (s *Service) exportRoles(ctx context.Context) ([]ExportRole, error) {
	rows, err := s.store.Query(ctx, `
		SELECT id, name, description, is_system, created_at, updated_at
		FROM roles ORDER BY name ASC
	`)
	if err != nil {
		return nil, errx.Internal("export roles", err)
	}
	out := []ExportRole{}
	idxByID := map[string]int{}
	for rows.Next() {
		var r ExportRole
		if err := rows.Scan(&r.ID, &r.Name, &r.Description, &r.IsSystem, db.ScanTime(&r.CreatedAt), db.ScanTime(&r.UpdatedAt)); err != nil {
			_ = rows.Close()
			return nil, errx.Internal("scan export role", err)
		}
		r.Permissions = []string{}
		idxByID[r.ID] = len(out)
		out = append(out, r)
	}
	_ = rows.Close()

	if len(out) == 0 {
		return out, nil
	}

	pRows, err := s.store.Query(ctx, `SELECT role_id, permission FROM role_permissions ORDER BY permission ASC`)
	if err != nil {
		return nil, errx.Internal("export role permissions", err)
	}
	defer func() { _ = pRows.Close() }()
	for pRows.Next() {
		var roleID, perm string
		if err := pRows.Scan(&roleID, &perm); err != nil {
			return nil, errx.Internal("scan export role permission", err)
		}
		if idx, ok := idxByID[roleID]; ok {
			out[idx].Permissions = append(out[idx].Permissions, perm)
		}
	}
	return out, nil
}

func (s *Service) exportObsConnections(ctx context.Context) ([]ExportObsConnection, error) {
	rows, err := s.store.Query(ctx, `
		SELECT id, name, signal, provider, endpoint, auth_json, tls_json, is_default, enabled, created_at, updated_at
		FROM obs_connections ORDER BY signal ASC, is_default DESC, name ASC
	`)
	if err != nil {
		return nil, errx.Internal("export obs connections", err)
	}
	defer func() { _ = rows.Close() }()
	out := []ExportObsConnection{}
	for rows.Next() {
		var conn ExportObsConnection
		if err := rows.Scan(&conn.ID, &conn.Name, &conn.Signal, &conn.Provider, &conn.Endpoint, db.ScanJSON(&conn.Auth), db.ScanJSON(&conn.TLS), &conn.IsDefault, &conn.Enabled, db.ScanTime(&conn.CreatedAt), db.ScanTime(&conn.UpdatedAt)); err != nil {
			return nil, errx.Internal("scan export obs connection", err)
		}
		out = append(out, conn)
	}
	return out, nil
}

func (s *Service) ApplyToDraft(ctx context.Context, req ImportRequest) (*ImportResult, error) {
	mode := strings.ToLower(strings.TrimSpace(req.Mode))
	if mode == "" {
		mode = "merge"
	}
	if mode != "merge" && mode != "replace" {
		return nil, errx.Validation("invalid_mode", "mode must be 'merge' or 'replace'")
	}

	for i := range req.Listeners {
		if err := listener.ValidateAndNormalize(strings.TrimSpace(req.Listeners[i].ID), &req.Listeners[i]); err != nil {
			return nil, err
		}
	}
	for i := range req.Upstreams {
		if err := upstream.ValidateAndNormalize(strings.TrimSpace(req.Upstreams[i].ID), &req.Upstreams[i]); err != nil {
			return nil, err
		}
	}
	for i := range req.TLS {
		if err := tlspkg.ValidateAndNormalize(strings.TrimSpace(req.TLS[i].ID), &req.TLS[i]); err != nil {
			return nil, err
		}
	}
	for i := range req.ETPs {
		if err := etp.ValidateAndNormalize(strings.TrimSpace(req.ETPs[i].ID), &req.ETPs[i]); err != nil {
			return nil, err
		}
	}
	phases := make([]string, len(req.Plugins))
	for i := range req.Plugins {
		p, err := plugin.ValidateAndNormalize(strings.TrimSpace(req.Plugins[i].ID), &req.Plugins[i])
		if err != nil {
			return nil, err
		}
		phases[i] = p
	}
	for i := range req.Routes {
		if err := route.ValidateAndNormalize(strings.TrimSpace(req.Routes[i].ID), &req.Routes[i]); err != nil {
			return nil, err
		}
	}

	if mode == "replace" {
		tx, err := s.store.Begin(ctx)
		if err != nil {
			return nil, errx.Internal("begin replace draft tx", err)
		}
		for _, tbl := range []string{"routes", "plugins", "etps", "tls_profiles", "upstreams", "listeners"} {
			if _, err := tx.Exec(ctx, "DELETE FROM "+tbl); err != nil {
				_ = tx.Rollback()
				return nil, errx.Internal("clear "+tbl, err)
			}
		}
		if err := tx.Commit(); err != nil {
			return nil, errx.Internal("commit replace clear", err)
		}
	}

	for _, item := range req.Listeners {
		if _, _, err := s.listeners.Upsert(ctx, strings.TrimSpace(item.ID), item, nil); err != nil {
			return nil, err
		}
	}
	for _, item := range req.Upstreams {
		if _, _, err := s.upstreams.Upsert(ctx, strings.TrimSpace(item.ID), item, nil); err != nil {
			return nil, err
		}
	}
	for _, item := range req.TLS {
		if _, _, err := s.tlsRepo.Upsert(ctx, strings.TrimSpace(item.ID), item, nil); err != nil {
			return nil, err
		}
	}
	for _, item := range req.ETPs {
		if _, _, err := s.etps.Upsert(ctx, strings.TrimSpace(item.ID), item, nil); err != nil {
			return nil, err
		}
	}
	for i, item := range req.Plugins {
		if _, _, err := s.plugins.Upsert(ctx, strings.TrimSpace(item.ID), phases[i], item, nil); err != nil {
			return nil, err
		}
	}
	for _, item := range req.Routes {
		if _, _, err := s.routes.Upsert(ctx, strings.TrimSpace(item.ID), item, nil); err != nil {
			return nil, err
		}
	}

	return &ImportResult{
		Mode:      mode,
		Listeners: len(req.Listeners),
		Upstreams: len(req.Upstreams),
		TLS:       len(req.TLS),
		ETPs:      len(req.ETPs),
		Plugins:   len(req.Plugins),
		Routes:    len(req.Routes),
		Note:      "Imported into working draft. Open and approve a Change Request (PR) to publish to velda-sync.",
	}, nil
}
