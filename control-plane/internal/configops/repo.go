package configops

import (
	"context"
	"database/sql"
	"encoding/json"
	"sort"
	"strings"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

type Repository struct {
	store    *db.Store
	secrets  *secretbox.Box
	dpSealer *secretbox.DPSealer
}

func NewRepository(store *db.Store, secrets *secretbox.Box, dpSealer *secretbox.DPSealer) *Repository {
	return &Repository{store: store, secrets: secrets, dpSealer: dpSealer}
}

func (r *Repository) ExportCommits(ctx context.Context) ([]ExportCommit, error) {
	rows, err := r.store.Query(ctx, `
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
	if err := rows.Err(); err != nil {
		return nil, errx.Internal("iterate export commits", err)
	}
	return out, nil
}

func (r *Repository) ExportPRs(ctx context.Context) ([]ExportPR, error) {
	rows, err := r.store.Query(ctx, `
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
	if err := rows.Err(); err != nil {
		return nil, errx.Internal("iterate export prs", err)
	}
	return out, nil
}

func (r *Repository) ExportDiscussions(ctx context.Context) ([]ExportDiscussion, error) {
	rows, err := r.store.Query(ctx, `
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
	if err := rows.Err(); err != nil {
		_ = rows.Close()
		return nil, errx.Internal("iterate export discussions", err)
	}
	_ = rows.Close()

	if len(out) == 0 {
		return out, nil
	}

	cRows, err := r.store.Query(ctx, `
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
	if err := cRows.Err(); err != nil {
		return nil, errx.Internal("iterate export discussion comments", err)
	}
	return out, nil
}

func (r *Repository) ExportRoles(ctx context.Context, actor user.Actor) ([]ExportRole, error) {
	rows, err := r.store.Query(ctx, `SELECT id, payload, created_at, updated_at FROM iam_roles`)
	if err != nil {
		return nil, errx.Internal("export roles", err)
	}
	defer func() { _ = rows.Close() }()
	out := []ExportRole{}
	for rows.Next() {
		var id string
		var payload []byte
		var createdAt, updatedAt time.Time
		if err := rows.Scan(&id, &payload, db.ScanTime(&createdAt), db.ScanTime(&updatedAt)); err != nil {
			return nil, errx.Internal("scan export role", err)
		}
		rec, err := user.OpenRecord[user.RoleRecord](r.secrets, user.TableRoles, id, payload)
		if err != nil {
			return nil, errx.Internal("decrypt export role", err)
		}
		if !actor.CanManageLevel(rec.Level) {
			continue
		}
		perms := rec.Permissions
		if perms == nil {
			perms = []string{}
		}
		out = append(out, ExportRole{
			ID:          id,
			Name:        rec.Name,
			Description: rec.Description,
			IsSystem:    rec.IsSystem,
			Permissions: perms,
			CreatedAt:   createdAt,
			UpdatedAt:   updatedAt,
		})
	}
	if err := rows.Err(); err != nil {
		return nil, errx.Internal("iterate export roles", err)
	}
	sort.Slice(out, func(i, j int) bool { return out[i].Name < out[j].Name })
	return out, nil
}

func (r *Repository) ExportObsConnections(ctx context.Context) ([]ExportObsConnection, error) {
	rows, err := r.store.Query(ctx, `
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
	if err := rows.Err(); err != nil {
		return nil, errx.Internal("iterate export obs connections", err)
	}
	return out, nil
}

func (r *Repository) ApplyDraft(ctx context.Context, mode string, req ImportRequest, phases []string, dryRun bool) error {
	tx, err := r.store.Begin(ctx)
	if err != nil {
		return errx.Internal("begin apply draft tx", err)
	}
	defer func() { _ = tx.Rollback() }()

	if mode == "replace" {
		for _, tbl := range []string{"routes", "plugins", "containers", "etps", "tls_profiles", "upstreams", "listeners"} {
			if _, err := tx.Exec(ctx, "DELETE FROM "+tbl); err != nil {
				return errx.Internal("clear "+tbl, err)
			}
		}
	} else if req.Deletes != nil {
		delBatch := []struct {
			tbl string
			ids []string
		}{
			{"routes", req.Deletes.Routes},
			{"plugins", req.Deletes.Plugins},
			{"containers", req.Deletes.Containers},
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
					return errx.Internal("delete "+d.tbl+" "+id, err)
				}
			}
		}
	}

	now := r.store.NowArg()
	for _, item := range req.Listeners {
		id := strings.TrimSpace(item.ID)
		enabled := item.Enabled == nil || *item.Enabled
		streamBytes, _ := json.Marshal(item.Streaming)
		var tsArg any
		if len(item.TelemetrySampling) > 0 && string(item.TelemetrySampling) != "null" {
			tsArg = string(item.TelemetrySampling)
		}
		var xdpArg any
		if len(item.XDP) > 0 && string(item.XDP) != "null" {
			xdpArg = string(item.XDP)
		}
		if _, err := tx.Exec(ctx, `
			INSERT INTO listeners (id, address, protocol, streaming_json, tls_enabled, telemetry_sampling_json, xdp_json, protocol_config_json, enabled, version, updated_at)
			VALUES (?,?,?,?,?,?,?,?,?,1,?)
			ON CONFLICT(id) DO UPDATE SET
				address = excluded.address,
				protocol = excluded.protocol,
				streaming_json = excluded.streaming_json,
				tls_enabled = excluded.tls_enabled,
				telemetry_sampling_json = excluded.telemetry_sampling_json,
				xdp_json = excluded.xdp_json,
				protocol_config_json = excluded.protocol_config_json,
				enabled = excluded.enabled,
				version = listeners.version + 1,
				updated_at = excluded.updated_at
		`, id, item.Address, item.Protocol, string(streamBytes), item.TLSEnabled, tsArg, xdpArg, string(item.ProtocolConfig), enabled, now); err != nil {
			return errx.Internal("upsert listener "+id, err)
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
		tlsRaw, err := secretbox.SealDPJSON(r.dpSealer, r.secrets, item.TLS, existingTLS, secretbox.TLSSecretKeys, secretbox.AADUpstream(id))
		if err != nil {
			return errx.Internal("seal upstream tls "+id, err)
		}
		var targetArg, resolverArg, hcArg, tlsArg, poolArg, bufArg any
		if len(item.Target) > 0 && string(item.Target) != "null" {
			targetArg = string(item.Target)
		}
		if len(item.Resolver) > 0 && string(item.Resolver) != "null" {
			resolverArg = string(item.Resolver)
		}
		if len(item.HealthCheck) > 0 && string(item.HealthCheck) != "null" {
			hcArg = string(item.HealthCheck)
		}
		if len(tlsRaw) > 0 && string(tlsRaw) != "null" {
			tlsArg = string(tlsRaw)
		}
		if len(item.Pool) > 0 && string(item.Pool) != "null" {
			poolArg = string(item.Pool)
		}
		if len(item.Buffer) > 0 && string(item.Buffer) != "null" {
			bufArg = string(item.Buffer)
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
			targetArg, resolverArg, string(epBytes),
			string(item.LoadBalancer), string(item.Timeouts), hcArg,
			tlsArg, poolArg, bufArg, enabled, now); err != nil {
			return errx.Internal("upsert upstream "+id, err)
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
		sealedKey, err := secretbox.SealDPString(r.dpSealer, r.secrets, item.KeyPEM, existingKey, secretbox.AADTLS(id))
		if err != nil {
			return errx.Internal("seal tls key "+id, err)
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
			return errx.Internal("upsert tls "+id, err)
		}
	}

	for _, item := range req.ETPs {
		id := strings.TrimSpace(item.ID)
		enabled := item.Enabled == nil || *item.Enabled
		var existingSettings, existingTLS json.RawMessage
		var existingConnKey, existingConnSecret, existingOwnerID string
		var existingOwnerLevel int
		var hadExisting bool
		if mode == "merge" {
			if err := tx.QueryRow(ctx, `SELECT settings_json, tls_json, connection_key, connection_secret, owner_id, owner_level FROM etps WHERE id = ?`, id).
				Scan(db.ScanJSON(&existingSettings), db.ScanJSON(&existingTLS), &existingConnKey, &existingConnSecret, &existingOwnerID, &existingOwnerLevel); err == nil {
				hadExisting = true
			}
		}
		aad := secretbox.AADETP(id)
		sealedSettings, err := secretbox.SealDPJSON(r.dpSealer, r.secrets, item.Settings, existingSettings, secretbox.ETPSecretKeys, aad)
		if err != nil {
			return errx.Internal("seal etp settings "+id, err)
		}
		sealedTLS, err := secretbox.SealDPJSON(r.dpSealer, r.secrets, item.TLS, existingTLS, secretbox.TLSSecretKeys, aad)
		if err != nil {
			return errx.Internal("seal etp tls "+id, err)
		}
		connKey := strings.TrimSpace(item.ConnectionKey)
		if connKey == "" {
			connKey = strings.TrimSpace(existingConnKey)
		}
		connSecret := strings.TrimSpace(item.ConnectionSecret)
		if connSecret == "" {
			connSecret = strings.TrimSpace(existingConnSecret)
		}
		if connKey == "" || connSecret == "" {
			genKey, genSecret, err := secretbox.GenerateETPCredentials()
			if err != nil {
				return errx.Internal("generate etp credentials "+id, err)
			}
			if connKey == "" {
				connKey = genKey
			}
			if connSecret == "" {
				connSecret = genSecret
			}
		}
		sealedConnSecret, err := secretbox.SealDPString(r.dpSealer, r.secrets, connSecret, existingConnSecret, aad)
		if err != nil {
			return errx.Internal("seal etp connection_secret "+id, err)
		}
		ownerID := strings.TrimSpace(item.OwnerID)
		ownerLevel := 0
		if item.OwnerLevel != nil {
			ownerLevel = *item.OwnerLevel
		} else if hadExisting {
			ownerLevel = existingOwnerLevel
		}
		if ownerID == "" && hadExisting {
			ownerID = existingOwnerID
		}
		var tlsArg any
		if len(sealedTLS) > 0 && string(sealedTLS) != "null" {
			tlsArg = string(sealedTLS)
		}
		if _, err := tx.Exec(ctx, `
			INSERT INTO etps (id, kind, security, pool_json, tls_json, settings_json, connection_key, connection_secret, owner_id, owner_level, enabled, version, updated_at)
			VALUES (?,?,?,?,?,?,?,?,?,?,?,1,?)
			ON CONFLICT(id) DO UPDATE SET
				kind = excluded.kind,
				security = excluded.security,
				pool_json = excluded.pool_json,
				tls_json = excluded.tls_json,
				settings_json = excluded.settings_json,
				connection_key = excluded.connection_key,
				connection_secret = excluded.connection_secret,
				owner_id = excluded.owner_id,
				owner_level = excluded.owner_level,
				enabled = excluded.enabled,
				version = etps.version + 1,
				updated_at = excluded.updated_at
		`, id, item.Kind, item.Security, string(item.Pool), tlsArg, string(sealedSettings), connKey, sealedConnSecret, ownerID, ownerLevel, enabled, now); err != nil {
			return errx.Internal("upsert etp "+id, err)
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
			cfg, err = secretbox.SealDPJSON(r.dpSealer, r.secrets, cfg, existingCfg, keys, secretbox.AADPlugin(id))
			if err != nil {
				return errx.Internal("seal plugin config "+id, err)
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
			return errx.Internal("upsert plugin "+id, err)
		}
	}

	for _, item := range req.Containers {
		id := strings.TrimSpace(item.ID)
		enabled := item.Enabled == nil || *item.Enabled
		var existingCfg json.RawMessage
		if mode == "merge" {
			_ = tx.QueryRow(ctx, `SELECT config_json FROM containers WHERE id = ?`, id).Scan(db.ScanJSON(&existingCfg))
		}
		cfg, err := secretbox.SealDPJSON(r.dpSealer, r.secrets, item.Config, existingCfg, secretbox.ContainerSecretKeys, secretbox.AADContainer(id))
		if err != nil {
			return errx.Internal("seal container config "+id, err)
		}
		if _, err := tx.Exec(ctx, `
			INSERT INTO containers (id, artifact_sha256, config_json, enabled, version, updated_at)
			VALUES (?,?,?,?,1,?)
			ON CONFLICT(id) DO UPDATE SET
				artifact_sha256 = excluded.artifact_sha256,
				config_json = excluded.config_json,
				enabled = excluded.enabled,
				version = containers.version + 1,
				updated_at = excluded.updated_at
		`, id, item.ArtifactSHA256, string(cfg), enabled, now); err != nil {
			return errx.Internal("upsert container "+id, err)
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
			INSERT INTO routes (id, kind, listener_id, upstream_id, container_id, etp_id, match_json, timeouts_json, session_affinity_json, plugins_json, enabled, version, updated_at)
			VALUES (?,?,?,?,?,?,?,?,?,?,?,1,?)
			ON CONFLICT(id) DO UPDATE SET
				kind = excluded.kind,
				listener_id = excluded.listener_id,
				upstream_id = excluded.upstream_id,
				container_id = excluded.container_id,
				etp_id = excluded.etp_id,
				match_json = excluded.match_json,
				timeouts_json = excluded.timeouts_json,
				session_affinity_json = excluded.session_affinity_json,
				plugins_json = excluded.plugins_json,
				enabled = excluded.enabled,
				version = routes.version + 1,
				updated_at = excluded.updated_at
		`, id, item.Kind, item.ListenerID, item.UpstreamID, item.ContainerID, item.ETPID, string(matchBytes), string(item.Timeouts), affArg, string(pluginsBytes), enabled, now); err != nil {
			return errx.Internal("upsert route "+id, err)
		}
	}

	if dryRun {
		return nil
	}
	if err := tx.Commit(); err != nil {
		return errx.Internal("commit apply draft tx", err)
	}
	return nil
}

func (r *Repository) RekeySecrets(ctx context.Context) (*RekeyResult, error) {
	if r.secrets == nil || !r.secrets.Enabled() {
		return nil, errx.Validation("secret_key_not_configured", "VELDA_CP_SECRET_KEY must be set before rekeying secrets")
	}

	tx, err := r.store.Begin(ctx)
	if err != nil {
		return nil, errx.Internal("begin rekey tx", err)
	}
	defer func() { _ = tx.Rollback() }()

	res := &RekeyResult{}
	now := r.store.NowArg()

	type row2 struct {
		id string
		a  string
		b  string
	}
	var tlsRows []row2
	rows, err := tx.Query(ctx, `SELECT id, key_pem FROM tls_profiles`)
	if err != nil {
		return nil, errx.Internal("query rekey tls", err)
	}
	for rows.Next() {
		var row row2
		if err := rows.Scan(&row.id, &row.a); err != nil {
			_ = rows.Close()
			return nil, errx.Internal("scan rekey tls", err)
		}
		tlsRows = append(tlsRows, row)
	}
	if err := rows.Err(); err != nil {
		_ = rows.Close()
		return nil, errx.Internal("iterate rekey tls", err)
	}
	_ = rows.Close()
	for _, row := range tlsRows {
		next, changed, err := r.secrets.ReSeal(row.a)
		if err != nil {
			return nil, errx.Internal("rekey tls "+row.id, err)
		}
		if changed {
			if _, err := tx.Exec(ctx, `UPDATE tls_profiles SET key_pem = ?, updated_at = ? WHERE id = ?`, next, now, row.id); err != nil {
				return nil, errx.Internal("update rekeyed tls "+row.id, err)
			}
			res.TLS++
		}
	}

	type etpRekeyRow struct {
		id         string
		settings   string
		tls        sql.NullString
		connSecret sql.NullString
	}
	var etpRows []etpRekeyRow
	rows, err = tx.Query(ctx, `SELECT id, settings_json, tls_json, connection_secret FROM etps`)
	if err != nil {
		return nil, errx.Internal("query rekey etps", err)
	}
	for rows.Next() {
		var row etpRekeyRow
		if err := rows.Scan(&row.id, &row.settings, &row.tls, &row.connSecret); err != nil {
			_ = rows.Close()
			return nil, errx.Internal("scan rekey etps", err)
		}
		etpRows = append(etpRows, row)
	}
	if err := rows.Err(); err != nil {
		_ = rows.Close()
		return nil, errx.Internal("iterate rekey etps", err)
	}
	_ = rows.Close()
	for _, row := range etpRows {
		sNext, sChanged, err := r.secrets.ReSealJSON(json.RawMessage(row.settings), secretbox.ETPSecretKeys)
		if err != nil {
			return nil, errx.Internal("rekey etp settings "+row.id, err)
		}
		tNext, tChanged, err := r.secrets.ReSealJSON(json.RawMessage(row.tls.String), secretbox.TLSSecretKeys)
		if err != nil {
			return nil, errx.Internal("rekey etp tls "+row.id, err)
		}
		csNext, csChanged, err := r.secrets.ReSeal(row.connSecret.String)
		if err != nil {
			return nil, errx.Internal("rekey etp connection_secret "+row.id, err)
		}
		if sChanged || tChanged || csChanged {
			var tArg any
			if len(tNext) > 0 && string(tNext) != "null" {
				tArg = string(tNext)
			}
			if _, err := tx.Exec(ctx, `UPDATE etps SET settings_json = ?, tls_json = ?, connection_secret = ?, updated_at = ? WHERE id = ?`, string(sNext), tArg, csNext, now, row.id); err != nil {
				return nil, errx.Internal("update rekeyed etp "+row.id, err)
			}
			res.ETPs++
		}
	}

	type llmHeaderEnc struct {
		Name     string `json:"name"`
		ValueEnc string `json:"value_enc"`
	}
	type llmRekeyRow struct {
		id      string
		headers json.RawMessage
	}
	var llmRows []llmRekeyRow
	rows, err = tx.Query(ctx, `SELECT id, headers_json FROM llm_upstreams`)
	if err != nil {
		return nil, errx.Internal("query rekey llm_upstreams", err)
	}
	for rows.Next() {
		var row llmRekeyRow
		if err := rows.Scan(&row.id, db.ScanJSON(&row.headers)); err != nil {
			_ = rows.Close()
			return nil, errx.Internal("scan rekey llm_upstreams", err)
		}
		llmRows = append(llmRows, row)
	}
	if err := rows.Err(); err != nil {
		_ = rows.Close()
		return nil, errx.Internal("iterate rekey llm_upstreams", err)
	}
	_ = rows.Close()
	for _, row := range llmRows {
		if len(row.headers) == 0 {
			continue
		}
		var hdrs []llmHeaderEnc
		if err := json.Unmarshal(row.headers, &hdrs); err != nil || len(hdrs) == 0 {
			continue
		}
		changed := false
		for i := range hdrs {
			if strings.TrimSpace(hdrs[i].ValueEnc) == "" {
				continue
			}
			vNext, vChanged, err := r.secrets.ReSeal(hdrs[i].ValueEnc)
			if err != nil {
				return nil, errx.Internal("rekey llm_upstream "+row.id, err)
			}
			if vChanged {
				hdrs[i].ValueEnc = vNext
				changed = true
			}
		}
		if changed {
			encJSON, _ := json.Marshal(hdrs)
			if _, err := tx.Exec(ctx, `UPDATE llm_upstreams SET headers_json = ?, updated_at = ? WHERE id = ?`, string(encJSON), now, row.id); err != nil {
				return nil, errx.Internal("update rekeyed llm_upstream "+row.id, err)
			}
			res.Upstreams++
		}
	}

	var plgRows []row2
	rows, err = tx.Query(ctx, `SELECT id, kind, config_json FROM plugins`)
	if err != nil {
		return nil, errx.Internal("query rekey plugins", err)
	}
	for rows.Next() {
		var row row2
		if err := rows.Scan(&row.id, &row.a, &row.b); err != nil {
			_ = rows.Close()
			return nil, errx.Internal("scan rekey plugins", err)
		}
		plgRows = append(plgRows, row)
	}
	if err := rows.Err(); err != nil {
		_ = rows.Close()
		return nil, errx.Internal("iterate rekey plugins", err)
	}
	_ = rows.Close()
	for _, row := range plgRows {
		keys := secretbox.PluginSecretKeys(row.a)
		if len(keys) == 0 {
			continue
		}
		cNext, changed, err := r.secrets.ReSealJSON(json.RawMessage(row.b), keys)
		if err != nil {
			return nil, errx.Internal("rekey plugin "+row.id, err)
		}
		if changed {
			if _, err := tx.Exec(ctx, `UPDATE plugins SET config_json = ?, updated_at = ? WHERE id = ?`, string(cNext), now, row.id); err != nil {
				return nil, errx.Internal("update rekeyed plugin "+row.id, err)
			}
			res.Plugins++
		}
	}

	var ctrRows []row2
	rows, err = tx.Query(ctx, `SELECT id, config_json FROM containers`)
	if err != nil {
		return nil, errx.Internal("query rekey containers", err)
	}
	for rows.Next() {
		var row row2
		if err := rows.Scan(&row.id, &row.a); err != nil {
			_ = rows.Close()
			return nil, errx.Internal("scan rekey containers", err)
		}
		ctrRows = append(ctrRows, row)
	}
	if err := rows.Err(); err != nil {
		_ = rows.Close()
		return nil, errx.Internal("iterate rekey containers", err)
	}
	_ = rows.Close()
	for _, row := range ctrRows {
		cNext, changed, err := r.secrets.ReSealJSON(json.RawMessage(row.a), secretbox.ContainerSecretKeys)
		if err != nil {
			return nil, errx.Internal("rekey container "+row.id, err)
		}
		if changed {
			if _, err := tx.Exec(ctx, `UPDATE containers SET config_json = ?, updated_at = ? WHERE id = ?`, string(cNext), now, row.id); err != nil {
				return nil, errx.Internal("update rekeyed container "+row.id, err)
			}
			res.Containers++
		}
	}

	var upsRows []row2
	rows, err = tx.Query(ctx, `SELECT id, tls_json FROM upstreams WHERE tls_json IS NOT NULL`)
	if err != nil {
		return nil, errx.Internal("query rekey upstreams", err)
	}
	for rows.Next() {
		var id string
		var tlsJSON sql.NullString
		if err := rows.Scan(&id, &tlsJSON); err != nil {
			_ = rows.Close()
			return nil, errx.Internal("scan rekey upstreams", err)
		}
		if tlsJSON.Valid && tlsJSON.String != "" {
			upsRows = append(upsRows, row2{id: id, a: tlsJSON.String})
		}
	}
	if err := rows.Err(); err != nil {
		_ = rows.Close()
		return nil, errx.Internal("iterate rekey upstreams", err)
	}
	_ = rows.Close()
	for _, row := range upsRows {
		tNext, changed, err := r.secrets.ReSealJSON(json.RawMessage(row.a), secretbox.TLSSecretKeys)
		if err != nil {
			return nil, errx.Internal("rekey upstream "+row.id, err)
		}
		if changed {
			if _, err := tx.Exec(ctx, `UPDATE upstreams SET tls_json = ?, updated_at = ? WHERE id = ?`, string(tNext), now, row.id); err != nil {
				return nil, errx.Internal("update rekeyed upstream "+row.id, err)
			}
			res.Upstreams++
		}
	}

	var obsRows []row2
	rows, err = tx.Query(ctx, `SELECT id, auth_json, tls_json FROM obs_connections`)
	if err != nil {
		return nil, errx.Internal("query rekey obs", err)
	}
	for rows.Next() {
		var id string
		var authJSON, tlsJSON sql.NullString
		if err := rows.Scan(&id, &authJSON, &tlsJSON); err != nil {
			_ = rows.Close()
			return nil, errx.Internal("scan rekey obs", err)
		}
		obsRows = append(obsRows, row2{id: id, a: authJSON.String, b: tlsJSON.String})
	}
	if err := rows.Err(); err != nil {
		_ = rows.Close()
		return nil, errx.Internal("iterate rekey obs", err)
	}
	_ = rows.Close()
	for _, row := range obsRows {
		aNext, aChanged, err := r.secrets.ReSealJSON(json.RawMessage(row.a), secretbox.ObsSecretKeys)
		if err != nil {
			return nil, errx.Internal("rekey obs auth "+row.id, err)
		}
		tNext, tChanged, err := r.secrets.ReSealJSON(json.RawMessage(row.b), secretbox.TLSSecretKeys)
		if err != nil {
			return nil, errx.Internal("rekey obs tls "+row.id, err)
		}
		if aChanged || tChanged {
			var aArg, tArg any
			if len(aNext) > 0 && string(aNext) != "null" {
				aArg = string(aNext)
			}
			if len(tNext) > 0 && string(tNext) != "null" {
				tArg = string(tNext)
			}
			if _, err := tx.Exec(ctx, `UPDATE obs_connections SET auth_json = ?, tls_json = ?, updated_at = ? WHERE id = ?`, aArg, tArg, now, row.id); err != nil {
				return nil, errx.Internal("update rekeyed obs "+row.id, err)
			}
			res.ObsConnections++
		}
	}

	var alertChRows []struct {
		id  string
		sec string
	}
	if rows, err := tx.Query(ctx, `SELECT id, secrets_enc FROM obs_alert_channels WHERE secrets_enc != ''`); err == nil {
		for rows.Next() {
			var row struct {
				id  string
				sec string
			}
			if rows.Scan(&row.id, &row.sec) == nil {
				alertChRows = append(alertChRows, row)
			}
		}
		_ = rows.Close()
	}
	for _, row := range alertChRows {
		nextSec, changed, err := r.secrets.ReSeal(row.sec)
		if err != nil {
			return nil, errx.Internal("rekey obs alert channel "+row.id, err)
		}
		if changed {
			if _, err := tx.Exec(ctx, `UPDATE obs_alert_channels SET secrets_enc = ?, updated_at = ? WHERE id = ?`, nextSec, now, row.id); err != nil {
				return nil, errx.Internal("update rekeyed obs alert channel "+row.id, err)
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
			var row blobRow
			if rows.Scan(&row.id, &row.b) == nil {
				iamRoles = append(iamRoles, row)
			}
		}
		_ = rows.Close()
	}
	for _, row := range iamRoles {
		rec, err := user.OpenRecord[user.RoleRecord](r.secrets, user.TableRoles, row.id, row.b)
		if err != nil {
			return nil, errx.Internal("rekey role "+row.id, err)
		}
		nextBlob, err := user.SealRecord(r.secrets, user.TableRoles, row.id, rec)
		if err != nil {
			return nil, errx.Internal("seal rekeyed role "+row.id, err)
		}
		idx := r.secrets.BlindIndex(user.IdxDomainRole, rec.Name)
		if _, err := tx.Exec(ctx, `UPDATE iam_roles SET name_idx = ?, payload = ?, updated_at = ? WHERE id = ?`, idx, nextBlob, now, row.id); err != nil {
			return nil, errx.Internal("update rekeyed role "+row.id, err)
		}
		res.IAMRoles++
	}

	var iamUsers []blobRow
	if rows, err := tx.Query(ctx, `SELECT id, payload, avatar_payload FROM iam_users`); err == nil {
		for rows.Next() {
			var row blobRow
			if rows.Scan(&row.id, &row.b, &row.b2) == nil {
				iamUsers = append(iamUsers, row)
			}
		}
		_ = rows.Close()
	}
	for _, row := range iamUsers {
		rec, err := user.OpenRecord[user.UserRecord](r.secrets, user.TableUsers, row.id, row.b)
		if err != nil {
			return nil, errx.Internal("rekey user "+row.id, err)
		}
		nextBlob, err := user.SealRecord(r.secrets, user.TableUsers, row.id, rec)
		if err != nil {
			return nil, errx.Internal("seal rekeyed user "+row.id, err)
		}
		var nextAvatar []byte
		if len(row.b2) > 0 {
			plain, err := r.secrets.OpenBlob(row.b2, user.AAD(user.TableUsersAvatar, row.id))
			if err != nil {
				return nil, errx.Internal("rekey user avatar "+row.id, err)
			}
			nextAvatar, err = r.secrets.SealBlob(plain, user.AAD(user.TableUsersAvatar, row.id))
			if err != nil {
				return nil, errx.Internal("seal rekeyed user avatar "+row.id, err)
			}
		}
		idx := r.secrets.BlindIndex(user.IdxDomainUser, rec.Username)
		if _, err := tx.Exec(ctx, `UPDATE iam_users SET username_idx = ?, payload = ?, avatar_payload = ?, updated_at = ? WHERE id = ?`, idx, nextBlob, nextAvatar, now, row.id); err != nil {
			return nil, errx.Internal("update rekeyed user "+row.id, err)
		}
		res.IAMUsers++
	}

	var iamTokens []blobRow
	if rows, err := tx.Query(ctx, `SELECT id, payload FROM iam_api_tokens`); err == nil {
		for rows.Next() {
			var row blobRow
			if rows.Scan(&row.id, &row.b) == nil {
				iamTokens = append(iamTokens, row)
			}
		}
		_ = rows.Close()
	}
	for _, row := range iamTokens {
		rec, err := user.OpenRecord[user.APITokenRecord](r.secrets, user.TableAPITokens, row.id, row.b)
		if err != nil {
			return nil, errx.Internal("rekey api token "+row.id, err)
		}
		nextBlob, err := user.SealRecord(r.secrets, user.TableAPITokens, row.id, rec)
		if err != nil {
			return nil, errx.Internal("seal rekeyed api token "+row.id, err)
		}
		idx := r.secrets.BlindIndex(user.IdxDomainAPIKey, rec.APIKey)
		if _, err := tx.Exec(ctx, `UPDATE iam_api_tokens SET key_idx = ?, payload = ? WHERE id = ?`, idx, nextBlob, row.id); err != nil {
			return nil, errx.Internal("update rekeyed api token "+row.id, err)
		}
		res.IAMAPITokens++
	}

	var iamProviders []blobRow
	if rows, err := tx.Query(ctx, `SELECT id, payload FROM iam_oidc_providers`); err == nil {
		for rows.Next() {
			var row blobRow
			if rows.Scan(&row.id, &row.b) == nil {
				iamProviders = append(iamProviders, row)
			}
		}
		_ = rows.Close()
	}
	for _, row := range iamProviders {
		rec, err := user.OpenRecord[user.OIDCProviderRecord](r.secrets, user.TableOIDCProviders, row.id, row.b)
		if err != nil {
			return nil, errx.Internal("rekey oidc provider "+row.id, err)
		}
		nextBlob, err := user.SealRecord(r.secrets, user.TableOIDCProviders, row.id, rec)
		if err != nil {
			return nil, errx.Internal("seal rekeyed oidc provider "+row.id, err)
		}
		idx := r.secrets.BlindIndex(user.IdxDomainOIDCSlug, rec.Slug)
		if _, err := tx.Exec(ctx, `UPDATE iam_oidc_providers SET slug_idx = ?, payload = ?, updated_at = ? WHERE id = ?`, idx, nextBlob, now, row.id); err != nil {
			return nil, errx.Internal("update rekeyed oidc provider "+row.id, err)
		}
		res.OIDCProviders++
	}

	var iamSessions []blobRow
	if rows, err := tx.Query(ctx, `SELECT id, payload FROM iam_sessions`); err == nil {
		for rows.Next() {
			var row blobRow
			if rows.Scan(&row.id, &row.b) == nil {
				iamSessions = append(iamSessions, row)
			}
		}
		_ = rows.Close()
	}
	for _, row := range iamSessions {
		nextBlob, _, err := r.secrets.ReSealBlob(row.b, user.AAD(user.TableSessions, row.id))
		if err != nil {
			continue
		}
		if _, err := tx.Exec(ctx, `UPDATE iam_sessions SET payload = ? WHERE id = ?`, nextBlob, row.id); err != nil {
			return nil, errx.Internal("update rekeyed session "+row.id, err)
		}
	}

	var iamIdents []blobRow
	if rows, err := tx.Query(ctx, `SELECT id, provider_id, payload FROM iam_user_identities`); err == nil {
		for rows.Next() {
			var row blobRow
			if rows.Scan(&row.id, &row.s, &row.b) == nil {
				iamIdents = append(iamIdents, row)
			}
		}
		_ = rows.Close()
	}
	for _, row := range iamIdents {
		rec, err := user.OpenRecord[user.UserIdentityRecord](r.secrets, user.TableUserIdentities, row.id, row.b)
		if err != nil {
			return nil, errx.Internal("rekey identity "+row.id, err)
		}
		nextBlob, err := user.SealRecord(r.secrets, user.TableUserIdentities, row.id, rec)
		if err != nil {
			return nil, errx.Internal("seal rekeyed identity "+row.id, err)
		}
		idx := r.secrets.BlindIndex(user.IdxDomainOIDCSub, row.s+":"+rec.Subject)
		if _, err := tx.Exec(ctx, `UPDATE iam_user_identities SET subject_idx = ?, payload = ? WHERE id = ?`, idx, nextBlob, row.id); err != nil {
			return nil, errx.Internal("update rekeyed identity "+row.id, err)
		}
	}

	var copilotRows []row2
	if rows, err := tx.Query(ctx, `SELECT id, COALESCE(api_key, '') FROM copilot_settings`); err == nil {
		for rows.Next() {
			var row row2
			if rows.Scan(&row.id, &row.a) == nil && row.a != "" {
				copilotRows = append(copilotRows, row)
			}
		}
		_ = rows.Close()
	}
	for _, row := range copilotRows {
		next, changed, err := r.secrets.ReSeal(row.a)
		if err != nil {
			return nil, errx.Internal("rekey copilot "+row.id, err)
		}
		if changed {
			if _, err := tx.Exec(ctx, `UPDATE copilot_settings SET api_key = ?, updated_at = ? WHERE id = ?`, next, now, row.id); err != nil {
				return nil, errx.Internal("update rekeyed copilot "+row.id, err)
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
