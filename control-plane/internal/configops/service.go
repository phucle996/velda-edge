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
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	"github.com/phucle/velda-edge/control-plane/internal/plugin"
	"github.com/phucle/velda-edge/control-plane/internal/route"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
	tlspkg "github.com/phucle/velda-edge/control-plane/internal/tls"
	"github.com/phucle/velda-edge/control-plane/internal/upstream"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

type ImportStager func(ctx context.Context, actor user.Actor, req ImportRequest) (string, error)

type Service struct {
	store        *db.Store
	syncSvc      *syncbranch.Service
	secrets      *secretbox.Box
	importStager ImportStager
}

func (s *Service) SetSecrets(box *secretbox.Box) {
	s.secrets = box
}

func (s *Service) SetImportStager(fn ImportStager) {
	s.importStager = fn
}

func NewService(store *db.Store, syncSvc *syncbranch.Service) *Service {
	return &Service{
		store:   store,
		syncSvc: syncSvc,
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

func ParseExportInclude(raw string) (map[string]bool, error) {
	trimmed := strings.TrimSpace(raw)
	if trimmed == "" {
		return map[string]bool{
			"active_release": true,
			"listeners":      true,
			"upstreams":      true,
			"tls":            true,
			"etp":            true,
			"plugins":        true,
			"routes":         true,
		}, nil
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
		include, _ = ParseExportInclude("")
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
			v := make([]upstream.Upstream, len(draft.Upstreams))
			for i, u := range draft.Upstreams {
				v[i] = upstream.Redact(u)
			}
			bundle.Upstreams = &v
		}
		if include["tls"] {
			v := make([]tlspkg.Profile, len(draft.TLS))
			for i, t := range draft.TLS {
				v[i] = tlspkg.Redact(t)
			}
			bundle.TLS = &v
		}
		if include["etp"] {
			v := make([]etp.ETP, len(draft.ETPs))
			for i, e := range draft.ETPs {
				v[i] = etp.Redact(e)
			}
			bundle.ETPs = &v
		}
		if include["plugins"] {
			v := make([]plugin.Plugin, len(draft.Plugins))
			for i, p := range draft.Plugins {
				v[i] = plugin.Redact(p)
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
		c.Payload = secretbox.RedactJSON(c.Payload, secretbox.AllConfigSecretKeys())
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
		pr.Payload = secretbox.RedactJSON(pr.Payload, secretbox.AllConfigSecretKeys())
		pr.Diff = secretbox.RedactJSON(pr.Diff, secretbox.AllConfigSecretKeys())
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
		conn.Auth = secretbox.RedactJSON(conn.Auth, secretbox.ObsSecretKeys)
		conn.TLS = secretbox.RedactJSON(conn.TLS, secretbox.TLSSecretKeys)
		out = append(out, conn)
	}
	return out, nil
}

func (s *Service) ApplyToDraft(ctx context.Context, req ImportRequest) (*ImportResult, error) {
	return s.applyDraft(ctx, req, false)
}

func (s *Service) DryRunApply(ctx context.Context, req ImportRequest) (*ImportResult, error) {
	return s.applyDraft(ctx, req, true)
}

func (s *Service) applyDraft(ctx context.Context, req ImportRequest, dryRun bool) (*ImportResult, error) {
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

	tx, err := s.store.Begin(ctx)
	if err != nil {
		return nil, errx.Internal("begin apply draft tx", err)
	}
	defer func() { _ = tx.Rollback() }()

	if mode == "replace" {
		for _, tbl := range []string{"routes", "plugins", "etps", "tls_profiles", "upstreams", "listeners"} {
			if _, err := tx.Exec(ctx, "DELETE FROM "+tbl); err != nil {
				return nil, errx.Internal("clear "+tbl, err)
			}
		}
	} else if req.Deletes != nil {
		delBatch := []struct {
			tbl string
			ids []string
		}{
			{"routes", req.Deletes.Routes},
			{"plugins", req.Deletes.Plugins},
			{"etps", req.Deletes.ETPs},
			{"tls_profiles", req.Deletes.TLS},
			{"upstreams", req.Deletes.Upstreams},
			{"listeners", req.Deletes.Listeners},
		}
		for _, d := range delBatch {
			for _, id := range d.ids {
				id = strings.TrimSpace(id)
				if id == "" {
					continue
				}
				if _, err := tx.Exec(ctx, "DELETE FROM "+d.tbl+" WHERE id = ?", id); err != nil {
					return nil, errx.Internal("delete "+d.tbl+" "+id, err)
				}
			}
		}
	}

	now := s.store.NowArg()
	for _, item := range req.Listeners {
		id := strings.TrimSpace(item.ID)
		enabled := item.Enabled == nil || *item.Enabled
		streamBytes, _ := json.Marshal(item.Streaming)
		var tsArg any
		if len(item.TelemetrySampling) > 0 && string(item.TelemetrySampling) != "null" {
			tsArg = string(item.TelemetrySampling)
		}
		if _, err := tx.Exec(ctx, `
			INSERT INTO listeners (id, address, transport_protocol, application_protocol, streaming_json, tls_enabled, telemetry_sampling_json, protocol_config_json, enabled, version, updated_at)
			VALUES (?,?,?,?,?,?,?,?,?,1,?)
			ON CONFLICT(id) DO UPDATE SET
				address = excluded.address,
				transport_protocol = excluded.transport_protocol,
				application_protocol = excluded.application_protocol,
				streaming_json = excluded.streaming_json,
				tls_enabled = excluded.tls_enabled,
				telemetry_sampling_json = excluded.telemetry_sampling_json,
				protocol_config_json = excluded.protocol_config_json,
				enabled = excluded.enabled,
				version = listeners.version + 1,
				updated_at = excluded.updated_at
		`, id, item.Address, item.TransportProtocol, item.ApplicationProtocol, string(streamBytes), item.TLSEnabled, tsArg, string(item.ProtocolConfig), enabled, now); err != nil {
			return nil, errx.Internal("upsert listener "+id, err)
		}
	}

	for _, item := range req.Upstreams {
		id := strings.TrimSpace(item.ID)
		enabled := item.Enabled == nil || *item.Enabled
		streamBytes, _ := json.Marshal(item.Streaming)
		epBytes, _ := json.Marshal(item.Endpoints)
		var existingTLS json.RawMessage
		if mode == "merge" {
			_ = tx.QueryRow(ctx, `SELECT tls_json FROM upstreams WHERE id = ?`, id).Scan(db.ScanJSON(&existingTLS))
		}
		tlsRaw, err := s.secrets.SealJSON(item.TLS, existingTLS, secretbox.TLSSecretKeys)
		if err != nil {
			return nil, errx.Internal("seal upstream tls "+id, err)
		}
		nullIfEmpty := func(raw json.RawMessage) any {
			if len(raw) == 0 || string(raw) == "null" {
				return nil
			}
			return string(raw)
		}
		if _, err := tx.Exec(ctx, `
			INSERT INTO upstreams (id, mode, transport_protocol, application_protocol, streaming_json, target_json, resolver_json, endpoints_json, load_balancer_json, timeouts_json, health_check_json, tls_json, pool_json, buffer_json, enabled, version, updated_at)
			VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,1,?)
			ON CONFLICT(id) DO UPDATE SET
				mode = excluded.mode,
				transport_protocol = excluded.transport_protocol,
				application_protocol = excluded.application_protocol,
				streaming_json = excluded.streaming_json,
				target_json = excluded.target_json,
				resolver_json = excluded.resolver_json,
				endpoints_json = excluded.endpoints_json,
				load_balancer_json = excluded.load_balancer_json,
				timeouts_json = excluded.timeouts_json,
				health_check_json = excluded.health_check_json,
				tls_json = excluded.tls_json,
				pool_json = excluded.pool_json,
				buffer_json = excluded.buffer_json,
				enabled = excluded.enabled,
				version = upstreams.version + 1,
				updated_at = excluded.updated_at
		`, id, item.Mode, item.TransportProtocol, item.ApplicationProtocol, string(streamBytes),
			nullIfEmpty(item.Target), nullIfEmpty(item.Resolver), string(epBytes),
			string(item.LoadBalancer), string(item.Timeouts), nullIfEmpty(item.HealthCheck),
			nullIfEmpty(tlsRaw), nullIfEmpty(item.Pool), nullIfEmpty(item.Buffer), enabled, now); err != nil {
			return nil, errx.Internal("upsert upstream "+id, err)
		}
	}

	for _, item := range req.TLS {
		id := strings.TrimSpace(item.ID)
		enabled := item.Enabled == nil || *item.Enabled
		sniBytes, _ := json.Marshal(item.SNI)
		verBytes, _ := json.Marshal(item.Versions)
		alpnBytes, _ := json.Marshal(item.ALPN)
		var existingKey string
		if mode == "merge" {
			_ = tx.QueryRow(ctx, `SELECT key_pem FROM tls_profiles WHERE id = ?`, id).Scan(&existingKey)
		}
		sealedKey, err := s.secrets.SealString(item.KeyPEM, existingKey)
		if err != nil {
			return nil, errx.Internal("seal tls key "+id, err)
		}
		if _, err := tx.Exec(ctx, `
			INSERT INTO tls_profiles (id, sni_json, cert_pem, key_pem, client_ca_pem, versions_json, alpn_json, enabled, version, updated_at)
			VALUES (?,?,?,?,?,?,?,?,1,?)
			ON CONFLICT(id) DO UPDATE SET
				sni_json = excluded.sni_json,
				cert_pem = excluded.cert_pem,
				key_pem = excluded.key_pem,
				client_ca_pem = excluded.client_ca_pem,
				versions_json = excluded.versions_json,
				alpn_json = excluded.alpn_json,
				enabled = excluded.enabled,
				version = tls_profiles.version + 1,
				updated_at = excluded.updated_at
		`, id, string(sniBytes), item.CertPEM, sealedKey, item.ClientCAPEM, string(verBytes), string(alpnBytes), enabled, now); err != nil {
			return nil, errx.Internal("upsert tls "+id, err)
		}
	}

	for _, item := range req.ETPs {
		id := strings.TrimSpace(item.ID)
		enabled := item.Enabled == nil || *item.Enabled
		var existingSettings, existingTLS json.RawMessage
		if mode == "merge" {
			_ = tx.QueryRow(ctx, `SELECT settings_json, tls_json FROM etps WHERE id = ?`, id).Scan(db.ScanJSON(&existingSettings), db.ScanJSON(&existingTLS))
		}
		sealedSettings, err := s.secrets.SealJSON(item.Settings, existingSettings, secretbox.ETPSecretKeys)
		if err != nil {
			return nil, errx.Internal("seal etp settings "+id, err)
		}
		sealedTLS, err := s.secrets.SealJSON(item.TLS, existingTLS, secretbox.TLSSecretKeys)
		if err != nil {
			return nil, errx.Internal("seal etp tls "+id, err)
		}
		var tlsArg any
		if len(sealedTLS) > 0 && string(sealedTLS) != "null" {
			tlsArg = string(sealedTLS)
		}
		if _, err := tx.Exec(ctx, `
			INSERT INTO etps (id, kind, security, pool_json, tls_json, settings_json, enabled, version, updated_at)
			VALUES (?,?,?,?,?,?,?,1,?)
			ON CONFLICT(id) DO UPDATE SET
				kind = excluded.kind,
				security = excluded.security,
				pool_json = excluded.pool_json,
				tls_json = excluded.tls_json,
				settings_json = excluded.settings_json,
				enabled = excluded.enabled,
				version = etps.version + 1,
				updated_at = excluded.updated_at
		`, id, item.Kind, item.Security, string(item.Pool), tlsArg, string(sealedSettings), enabled, now); err != nil {
			return nil, errx.Internal("upsert etp "+id, err)
		}
	}

	for i, item := range req.Plugins {
		id := strings.TrimSpace(item.ID)
		enabled := item.Enabled == nil || *item.Enabled
		cfg := item.Config
		if keys := secretbox.PluginSecretKeys(item.Kind); len(keys) > 0 {
			var existingCfg json.RawMessage
			if mode == "merge" {
				_ = tx.QueryRow(ctx, `SELECT config_json FROM plugins WHERE id = ?`, id).Scan(db.ScanJSON(&existingCfg))
			}
			var err error
			cfg, err = s.secrets.SealJSON(cfg, existingCfg, keys)
			if err != nil {
				return nil, errx.Internal("seal plugin config "+id, err)
			}
		}
		if _, err := tx.Exec(ctx, `
			INSERT INTO plugins (id, kind, phase, config_json, enabled, version, updated_at)
			VALUES (?,?,?,?,?,1,?)
			ON CONFLICT(id) DO UPDATE SET
				kind = excluded.kind,
				phase = excluded.phase,
				config_json = excluded.config_json,
				enabled = excluded.enabled,
				version = plugins.version + 1,
				updated_at = excluded.updated_at
		`, id, item.Kind, phases[i], string(cfg), enabled, now); err != nil {
			return nil, errx.Internal("upsert plugin "+id, err)
		}
	}

	for _, item := range req.Routes {
		id := strings.TrimSpace(item.ID)
		enabled := item.Enabled == nil || *item.Enabled
		matchBytes, _ := json.Marshal(item.Match)
		pluginsBytes, _ := json.Marshal(item.Plugins)
		var affArg any
		if len(item.SessionAffinity) > 0 && string(item.SessionAffinity) != "null" {
			affArg = string(item.SessionAffinity)
		}
		if _, err := tx.Exec(ctx, `
			INSERT INTO routes (id, kind, listener_id, upstream_id, match_json, timeouts_json, session_affinity_json, plugins_json, enabled, version, updated_at)
			VALUES (?,?,?,?,?,?,?,?,?,1,?)
			ON CONFLICT(id) DO UPDATE SET
				kind = excluded.kind,
				listener_id = excluded.listener_id,
				upstream_id = excluded.upstream_id,
				match_json = excluded.match_json,
				timeouts_json = excluded.timeouts_json,
				session_affinity_json = excluded.session_affinity_json,
				plugins_json = excluded.plugins_json,
				enabled = excluded.enabled,
				version = routes.version + 1,
				updated_at = excluded.updated_at
		`, id, item.Kind, item.ListenerID, item.UpstreamID, string(matchBytes), string(item.Timeouts), affArg, string(pluginsBytes), enabled, now); err != nil {
			return nil, errx.Internal("upsert route "+id, err)
		}
	}

	if dryRun {
		return &ImportResult{
			Mode:      mode,
			DryRun:    true,
			Listeners: len(req.Listeners),
			Upstreams: len(req.Upstreams),
			TLS:       len(req.TLS),
			ETPs:      len(req.ETPs),
			Plugins:   len(req.Plugins),
			Routes:    len(req.Routes),
			Note:      "Dry-run validation passed (no changes written to working draft).",
		}, nil
	}

	if err := tx.Commit(); err != nil {
		return nil, errx.Internal("commit apply draft tx", err)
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

func (s *Service) RekeySecrets(ctx context.Context) (*RekeyResult, error) {
	if s.secrets == nil || !s.secrets.Enabled() {
		return nil, errx.Validation("secret_key_not_configured", "VELDA_CP_SECRET_KEY must be set before rekeying secrets")
	}

	tx, err := s.store.Begin(ctx)
	if err != nil {
		return nil, errx.Internal("begin rekey tx", err)
	}
	defer func() { _ = tx.Rollback() }()

	res := &RekeyResult{}
	now := s.store.NowArg()

	type row2 struct {
		id string
		a  string
		b  string
	}
	var tlsRows []row2
	if rows, err := tx.Query(ctx, `SELECT id, key_pem FROM tls_profiles`); err == nil {
		for rows.Next() {
			var r row2
			if rows.Scan(&r.id, &r.a) == nil {
				tlsRows = append(tlsRows, r)
			}
		}
		_ = rows.Close()
	}
	for _, r := range tlsRows {
		next, changed, err := s.secrets.ReSeal(r.a)
		if err != nil {
			return nil, errx.Internal("rekey tls "+r.id, err)
		}
		if changed {
			if _, err := tx.Exec(ctx, `UPDATE tls_profiles SET key_pem = ?, updated_at = ? WHERE id = ?`, next, now, r.id); err != nil {
				return nil, errx.Internal("update rekeyed tls "+r.id, err)
			}
			res.TLS++
		}
	}

	var etpRows []row2
	if rows, err := tx.Query(ctx, `SELECT id, settings_json, COALESCE(tls_json, '') FROM etps`); err == nil {
		for rows.Next() {
			var r row2
			if rows.Scan(&r.id, &r.a, &r.b) == nil {
				etpRows = append(etpRows, r)
			}
		}
		_ = rows.Close()
	}
	for _, r := range etpRows {
		sNext, sChanged, err := s.secrets.ReSealJSON(json.RawMessage(r.a), secretbox.ETPSecretKeys)
		if err != nil {
			return nil, errx.Internal("rekey etp settings "+r.id, err)
		}
		tNext, tChanged, err := s.secrets.ReSealJSON(json.RawMessage(r.b), secretbox.TLSSecretKeys)
		if err != nil {
			return nil, errx.Internal("rekey etp tls "+r.id, err)
		}
		if sChanged || tChanged {
			var tArg any
			if len(tNext) > 0 && string(tNext) != "null" {
				tArg = string(tNext)
			}
			if _, err := tx.Exec(ctx, `UPDATE etps SET settings_json = ?, tls_json = ?, updated_at = ? WHERE id = ?`, string(sNext), tArg, now, r.id); err != nil {
				return nil, errx.Internal("update rekeyed etp "+r.id, err)
			}
			res.ETPs++
		}
	}

	var plgRows []row2
	if rows, err := tx.Query(ctx, `SELECT id, kind, config_json FROM plugins`); err == nil {
		for rows.Next() {
			var r row2
			if rows.Scan(&r.id, &r.a, &r.b) == nil {
				plgRows = append(plgRows, r)
			}
		}
		_ = rows.Close()
	}
	for _, r := range plgRows {
		keys := secretbox.PluginSecretKeys(r.a)
		if len(keys) == 0 {
			continue
		}
		cNext, changed, err := s.secrets.ReSealJSON(json.RawMessage(r.b), keys)
		if err != nil {
			return nil, errx.Internal("rekey plugin "+r.id, err)
		}
		if changed {
			if _, err := tx.Exec(ctx, `UPDATE plugins SET config_json = ?, updated_at = ? WHERE id = ?`, string(cNext), now, r.id); err != nil {
				return nil, errx.Internal("update rekeyed plugin "+r.id, err)
			}
			res.Plugins++
		}
	}

	var upsRows []row2
	if rows, err := tx.Query(ctx, `SELECT id, COALESCE(tls_json, '') FROM upstreams`); err == nil {
		for rows.Next() {
			var r row2
			if rows.Scan(&r.id, &r.a) == nil && r.a != "" {
				upsRows = append(upsRows, r)
			}
		}
		_ = rows.Close()
	}
	for _, r := range upsRows {
		tNext, changed, err := s.secrets.ReSealJSON(json.RawMessage(r.a), secretbox.TLSSecretKeys)
		if err != nil {
			return nil, errx.Internal("rekey upstream "+r.id, err)
		}
		if changed {
			if _, err := tx.Exec(ctx, `UPDATE upstreams SET tls_json = ?, updated_at = ? WHERE id = ?`, string(tNext), now, r.id); err != nil {
				return nil, errx.Internal("update rekeyed upstream "+r.id, err)
			}
			res.Upstreams++
		}
	}

	var obsRows []row2
	if rows, err := tx.Query(ctx, `SELECT id, COALESCE(auth_json, ''), COALESCE(tls_json, '') FROM obs_connections`); err == nil {
		for rows.Next() {
			var r row2
			if rows.Scan(&r.id, &r.a, &r.b) == nil {
				obsRows = append(obsRows, r)
			}
		}
		_ = rows.Close()
	}
	for _, r := range obsRows {
		aNext, aChanged, err := s.secrets.ReSealJSON(json.RawMessage(r.a), secretbox.ObsSecretKeys)
		if err != nil {
			return nil, errx.Internal("rekey obs auth "+r.id, err)
		}
		tNext, tChanged, err := s.secrets.ReSealJSON(json.RawMessage(r.b), secretbox.TLSSecretKeys)
		if err != nil {
			return nil, errx.Internal("rekey obs tls "+r.id, err)
		}
		if aChanged || tChanged {
			if _, err := tx.Exec(ctx, `UPDATE obs_connections SET auth_json = ?, tls_json = ?, updated_at = ? WHERE id = ?`, string(aNext), string(tNext), now, r.id); err != nil {
				return nil, errx.Internal("update rekeyed obs "+r.id, err)
			}
			res.ObsConnections++
		}
	}

	type blobRow struct {
		id string
		b  []byte
		b2 []byte
		s  string
	}

	var iamRoles []blobRow
	if rows, err := tx.Query(ctx, `SELECT id, payload FROM iam_roles`); err == nil {
		for rows.Next() {
			var r blobRow
			if rows.Scan(&r.id, &r.b) == nil {
				iamRoles = append(iamRoles, r)
			}
		}
		_ = rows.Close()
	}
	for _, r := range iamRoles {
		rec, err := user.OpenRecord[user.RoleRecord](s.secrets, user.TableRoles, r.id, r.b)
		if err != nil {
			return nil, errx.Internal("rekey role "+r.id, err)
		}
		nextBlob, err := user.SealRecord(s.secrets, user.TableRoles, r.id, rec)
		if err != nil {
			return nil, errx.Internal("seal rekeyed role "+r.id, err)
		}
		idx := s.secrets.BlindIndex(user.IdxDomainRole, rec.Name)
		if _, err := tx.Exec(ctx, `UPDATE iam_roles SET name_idx = ?, payload = ?, updated_at = ? WHERE id = ?`, idx, nextBlob, now, r.id); err != nil {
			return nil, errx.Internal("update rekeyed role "+r.id, err)
		}
		res.IAMRoles++
	}

	var iamUsers []blobRow
	if rows, err := tx.Query(ctx, `SELECT id, payload, avatar_payload FROM iam_users`); err == nil {
		for rows.Next() {
			var r blobRow
			if rows.Scan(&r.id, &r.b, &r.b2) == nil {
				iamUsers = append(iamUsers, r)
			}
		}
		_ = rows.Close()
	}
	for _, r := range iamUsers {
		rec, err := user.OpenRecord[user.UserRecord](s.secrets, user.TableUsers, r.id, r.b)
		if err != nil {
			return nil, errx.Internal("rekey user "+r.id, err)
		}
		if rec.TOTPSecret != "" {
			if plain, err := s.secrets.Open(rec.TOTPSecret); err == nil {
				rec.TOTPSecret = plain
			}
		}
		nextBlob, err := user.SealRecord(s.secrets, user.TableUsers, r.id, rec)
		if err != nil {
			return nil, errx.Internal("seal rekeyed user "+r.id, err)
		}
		var nextAvatar []byte
		if len(r.b2) > 0 {
			plain, err := s.secrets.OpenBlob(r.b2, user.AAD(user.TableUsersAvatar, r.id))
			if err != nil {
				return nil, errx.Internal("rekey user avatar "+r.id, err)
			}
			nextAvatar, err = s.secrets.SealBlob(plain, user.AAD(user.TableUsersAvatar, r.id))
			if err != nil {
				return nil, errx.Internal("seal rekeyed user avatar "+r.id, err)
			}
		}
		idx := s.secrets.BlindIndex(user.IdxDomainUser, rec.Username)
		if _, err := tx.Exec(ctx, `UPDATE iam_users SET username_idx = ?, payload = ?, avatar_payload = ?, updated_at = ? WHERE id = ?`, idx, nextBlob, nextAvatar, now, r.id); err != nil {
			return nil, errx.Internal("update rekeyed user "+r.id, err)
		}
		res.IAMUsers++
		res.UsersTOTP++
	}

	var iamTokens []blobRow
	if rows, err := tx.Query(ctx, `SELECT id, payload FROM iam_api_tokens`); err == nil {
		for rows.Next() {
			var r blobRow
			if rows.Scan(&r.id, &r.b) == nil {
				iamTokens = append(iamTokens, r)
			}
		}
		_ = rows.Close()
	}
	for _, r := range iamTokens {
		rec, err := user.OpenRecord[user.APITokenRecord](s.secrets, user.TableAPITokens, r.id, r.b)
		if err != nil {
			return nil, errx.Internal("rekey api token "+r.id, err)
		}
		nextBlob, err := user.SealRecord(s.secrets, user.TableAPITokens, r.id, rec)
		if err != nil {
			return nil, errx.Internal("seal rekeyed api token "+r.id, err)
		}
		idx := s.secrets.BlindIndex(user.IdxDomainAPIKey, rec.APIKey)
		if _, err := tx.Exec(ctx, `UPDATE iam_api_tokens SET key_idx = ?, payload = ? WHERE id = ?`, idx, nextBlob, r.id); err != nil {
			return nil, errx.Internal("update rekeyed api token "+r.id, err)
		}
		res.IAMAPITokens++
	}

	var iamProviders []blobRow
	if rows, err := tx.Query(ctx, `SELECT id, payload FROM iam_oidc_providers`); err == nil {
		for rows.Next() {
			var r blobRow
			if rows.Scan(&r.id, &r.b) == nil {
				iamProviders = append(iamProviders, r)
			}
		}
		_ = rows.Close()
	}
	for _, r := range iamProviders {
		rec, err := user.OpenRecord[user.OIDCProviderRecord](s.secrets, user.TableOIDCProviders, r.id, r.b)
		if err != nil {
			return nil, errx.Internal("rekey oidc provider "+r.id, err)
		}
		if rec.ClientSecret != "" {
			if plain, err := s.secrets.Open(rec.ClientSecret); err == nil {
				rec.ClientSecret = plain
			}
		}
		nextBlob, err := user.SealRecord(s.secrets, user.TableOIDCProviders, r.id, rec)
		if err != nil {
			return nil, errx.Internal("seal rekeyed oidc provider "+r.id, err)
		}
		idx := s.secrets.BlindIndex(user.IdxDomainOIDCSlug, rec.Slug)
		if _, err := tx.Exec(ctx, `UPDATE iam_oidc_providers SET slug_idx = ?, payload = ?, updated_at = ? WHERE id = ?`, idx, nextBlob, now, r.id); err != nil {
			return nil, errx.Internal("update rekeyed oidc provider "+r.id, err)
		}
		res.OIDCProviders++
	}

	var iamSessions []blobRow
	if rows, err := tx.Query(ctx, `SELECT id, payload FROM iam_sessions`); err == nil {
		for rows.Next() {
			var r blobRow
			if rows.Scan(&r.id, &r.b) == nil {
				iamSessions = append(iamSessions, r)
			}
		}
		_ = rows.Close()
	}
	for _, r := range iamSessions {
		nextBlob, _, err := s.secrets.ReSealBlob(r.b, user.AAD(user.TableSessions, r.id))
		if err != nil {
			continue
		}
		if _, err := tx.Exec(ctx, `UPDATE iam_sessions SET payload = ? WHERE id = ?`, nextBlob, r.id); err != nil {
			return nil, errx.Internal("update rekeyed session "+r.id, err)
		}
	}

	var iamIdents []blobRow
	if rows, err := tx.Query(ctx, `SELECT id, provider_id, payload FROM iam_user_identities`); err == nil {
		for rows.Next() {
			var r blobRow
			if rows.Scan(&r.id, &r.s, &r.b) == nil {
				iamIdents = append(iamIdents, r)
			}
		}
		_ = rows.Close()
	}
	for _, r := range iamIdents {
		rec, err := user.OpenRecord[user.UserIdentityRecord](s.secrets, user.TableUserIdentities, r.id, r.b)
		if err != nil {
			return nil, errx.Internal("rekey identity "+r.id, err)
		}
		nextBlob, err := user.SealRecord(s.secrets, user.TableUserIdentities, r.id, rec)
		if err != nil {
			return nil, errx.Internal("seal rekeyed identity "+r.id, err)
		}
		idx := s.secrets.BlindIndex(user.IdxDomainOIDCSub, r.s+":"+rec.Subject)
		if _, err := tx.Exec(ctx, `UPDATE iam_user_identities SET subject_idx = ?, payload = ? WHERE id = ?`, idx, nextBlob, r.id); err != nil {
			return nil, errx.Internal("update rekeyed identity "+r.id, err)
		}
	}

	var copilotRows []row2
	if rows, err := tx.Query(ctx, `SELECT id, COALESCE(api_key, '') FROM copilot_settings`); err == nil {
		for rows.Next() {
			var r row2
			if rows.Scan(&r.id, &r.a) == nil && r.a != "" {
				copilotRows = append(copilotRows, r)
			}
		}
		_ = rows.Close()
	}
	for _, r := range copilotRows {
		next, changed, err := s.secrets.ReSeal(r.a)
		if err != nil {
			return nil, errx.Internal("rekey copilot "+r.id, err)
		}
		if changed {
			if _, err := tx.Exec(ctx, `UPDATE copilot_settings SET api_key = ?, updated_at = ? WHERE id = ?`, next, now, r.id); err != nil {
				return nil, errx.Internal("update rekeyed copilot "+r.id, err)
			}
			res.Copilot++
		}
	}

	if err := tx.Commit(); err != nil {
		return nil, errx.Internal("commit rekey tx", err)
	}
	res.Note = "All stored secrets re-encrypted under current VELDA_CP_SECRET_KEY."
	return res, nil
}
