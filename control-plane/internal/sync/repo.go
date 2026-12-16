package sync

import (
	"bytes"
	"compress/gzip"
	"context"
	"crypto/sha256"
	"database/sql"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"strings"

	"github.com/klauspost/compress/zstd"
	"github.com/phucle/velda-edge/control-plane/internal/aigw"
	"github.com/phucle/velda-edge/control-plane/internal/container"
	"github.com/phucle/velda-edge/control-plane/internal/etp"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	"github.com/phucle/velda-edge/control-plane/internal/plugin"
	tlspkg "github.com/phucle/velda-edge/control-plane/internal/tls"
	"github.com/phucle/velda-edge/control-plane/internal/upstream"
)

type Repository struct {
	store    *db.Store
	secrets  *secretbox.Box
	dpSealer *secretbox.DPSealer
}

func NewRepository(store *db.Store, secrets *secretbox.Box, dpSealer *secretbox.DPSealer) *Repository {
	return &Repository{store: store, secrets: secrets, dpSealer: dpSealer}
}

func (r *Repository) Ping(ctx context.Context) bool {
	return r != nil && r.store != nil && r.store.Ping(ctx) == nil
}

func (r *Repository) IsPostgres() bool {
	return r != nil && r.store != nil && r.store.IsPostgres()
}

func (r *Repository) ListenReleases(ctx context.Context, onReady func(), onNotify func()) error {
	if r.store == nil || r.store.Pool == nil {
		return nil
	}
	conn, err := r.store.Pool.Acquire(ctx)
	if err != nil {
		return err
	}
	defer conn.Release()

	if _, err := conn.Exec(ctx, "LISTEN "+db.ReleaseNotifyChannel); err != nil {
		return err
	}
	if onReady != nil {
		onReady()
	}
	for {
		if _, err := conn.Conn().WaitForNotification(ctx); err != nil {
			return err
		}
		if onNotify != nil {
			onNotify()
		}
	}
}

func (r *Repository) DecryptDraft(draft WorkingDraft) (WorkingDraft, error) {
	if r == nil || (r.secrets == nil && !r.dpSealer.Enabled()) {
		return draft, nil
	}
	if r.dpSealer.Enabled() {
		return r.prepareDraftVSeal(draft)
	}
	out := draft
	if len(draft.Upstreams) > 0 {
		out.Upstreams = make([]upstream.Upstream, len(draft.Upstreams))
		copy(out.Upstreams, draft.Upstreams)
		for i := range out.Upstreams {
			opened, err := r.secrets.OpenJSON(out.Upstreams[i].TLS)
			if err != nil {
				return WorkingDraft{}, errx.Internal("decrypt upstream tls secret", err)
			}
			out.Upstreams[i].TLS = opened
		}
	}
	if len(draft.TLS) > 0 {
		out.TLS = make([]tlspkg.Profile, len(draft.TLS))
		copy(out.TLS, draft.TLS)
		for i := range out.TLS {
			opened, err := r.secrets.Open(out.TLS[i].KeyPEM)
			if err != nil {
				return WorkingDraft{}, errx.Internal("decrypt tls key_pem", err)
			}
			out.TLS[i].KeyPEM = opened
		}
	}
	if len(draft.ETPs) > 0 {
		out.ETPs = make([]etp.ETP, len(draft.ETPs))
		copy(out.ETPs, draft.ETPs)
		for i := range out.ETPs {
			sOpened, err := r.secrets.OpenJSON(out.ETPs[i].Settings)
			if err != nil {
				return WorkingDraft{}, errx.Internal("decrypt etp settings", err)
			}
			out.ETPs[i].Settings = sOpened
			tOpened, err := r.secrets.OpenJSON(out.ETPs[i].TLS)
			if err != nil {
				return WorkingDraft{}, errx.Internal("decrypt etp tls", err)
			}
			out.ETPs[i].TLS = tOpened
			connKey := strings.TrimSpace(out.ETPs[i].ConnectionKey)
			connSecret := strings.TrimSpace(out.ETPs[i].ConnectionSecret)
			if connSecret != "" {
				openedSecret, err := r.secrets.Open(connSecret)
				if err != nil {
					return WorkingDraft{}, errx.Internal("decrypt etp connection_secret", err)
				}
				connSecret = openedSecret
			}
			if connKey == "" || connSecret == "" {
				if k, sec, err := secretbox.GenerateETPCredentials(); err == nil {
					connKey, connSecret = k, sec
				}
			}
			out.ETPs[i].ConnectionKey = connKey
			out.ETPs[i].ConnectionSecret = connSecret
		}
	}
	if len(draft.Plugins) > 0 {
		out.Plugins = make([]plugin.Plugin, len(draft.Plugins))
		copy(out.Plugins, draft.Plugins)
		for i := range out.Plugins {
			opened, err := r.secrets.OpenJSON(out.Plugins[i].Config)
			if err != nil {
				return WorkingDraft{}, errx.Internal("decrypt plugin config", err)
			}
			out.Plugins[i].Config = opened
		}
	}
	if len(draft.Containers) > 0 {
		out.Containers = make([]container.Container, len(draft.Containers))
		copy(out.Containers, draft.Containers)
		for i := range out.Containers {
			opened, err := r.secrets.OpenJSON(out.Containers[i].Config)
			if err != nil {
				return WorkingDraft{}, errx.Internal("decrypt container config", err)
			}
			out.Containers[i].Config = opened
		}
	}
	if len(draft.LlmUpstreams) > 0 {
		out.LlmUpstreams = make([]aigw.LlmUpstream, len(draft.LlmUpstreams))
		copy(out.LlmUpstreams, draft.LlmUpstreams)
		for i := range out.LlmUpstreams {
			if len(out.LlmUpstreams[i].SealedHeaders) == 0 {
				continue
			}
			openedHdrs := make([]aigw.LlmSealedHeader, len(out.LlmUpstreams[i].SealedHeaders))
			for j, h := range out.LlmUpstreams[i].SealedHeaders {
				val, err := r.secrets.Open(h.ValueEnc)
				if err != nil {
					return WorkingDraft{}, errx.Internal("decrypt llm upstream header", err)
				}
				openedHdrs[j] = aigw.LlmSealedHeader{Name: h.Name, ValueEnc: val}
			}
			out.LlmUpstreams[i].SealedHeaders = openedHdrs
		}
	}
	return out, nil
}

func (r *Repository) prepareDraftVSeal(draft WorkingDraft) (WorkingDraft, error) {
	out := draft
	if len(draft.Upstreams) > 0 {
		out.Upstreams = make([]upstream.Upstream, len(draft.Upstreams))
		copy(out.Upstreams, draft.Upstreams)
		for i := range out.Upstreams {
			sealed, err := secretbox.MigrateJSONToDP(r.dpSealer, r.secrets, out.Upstreams[i].TLS, secretbox.TLSSecretKeys, secretbox.AADUpstream(out.Upstreams[i].ID))
			if err != nil {
				return WorkingDraft{}, errx.Internal("seal upstream tls for sync", err)
			}
			out.Upstreams[i].TLS = sealed
		}
	}
	if len(draft.TLS) > 0 {
		out.TLS = make([]tlspkg.Profile, len(draft.TLS))
		copy(out.TLS, draft.TLS)
		for i := range out.TLS {
			sealed, err := secretbox.MigrateStringToDP(r.dpSealer, r.secrets, out.TLS[i].KeyPEM, secretbox.AADTLS(out.TLS[i].ID))
			if err != nil {
				return WorkingDraft{}, errx.Internal("seal tls key_pem for sync", err)
			}
			out.TLS[i].KeyPEM = sealed
		}
	}
	if len(draft.ETPs) > 0 {
		out.ETPs = make([]etp.ETP, len(draft.ETPs))
		copy(out.ETPs, draft.ETPs)
		for i := range out.ETPs {
			aad := secretbox.AADETP(out.ETPs[i].ID)
			sSealed, err := secretbox.MigrateJSONToDP(r.dpSealer, r.secrets, out.ETPs[i].Settings, secretbox.ETPSecretKeys, aad)
			if err != nil {
				return WorkingDraft{}, errx.Internal("seal etp settings for sync", err)
			}
			out.ETPs[i].Settings = sSealed
			tSealed, err := secretbox.MigrateJSONToDP(r.dpSealer, r.secrets, out.ETPs[i].TLS, secretbox.TLSSecretKeys, aad)
			if err != nil {
				return WorkingDraft{}, errx.Internal("seal etp tls for sync", err)
			}
			out.ETPs[i].TLS = tSealed
			connKey := strings.TrimSpace(out.ETPs[i].ConnectionKey)
			connSecret := strings.TrimSpace(out.ETPs[i].ConnectionSecret)
			if connKey == "" || connSecret == "" {
				if k, sec, err := secretbox.GenerateETPCredentials(); err == nil {
					connKey, connSecret = k, sec
				}
			}
			sealedSecret, err := secretbox.MigrateStringToDP(r.dpSealer, r.secrets, connSecret, aad)
			if err != nil {
				return WorkingDraft{}, errx.Internal("seal etp connection_secret for sync", err)
			}
			out.ETPs[i].ConnectionKey = connKey
			out.ETPs[i].ConnectionSecret = sealedSecret
		}
	}
	if len(draft.Plugins) > 0 {
		out.Plugins = make([]plugin.Plugin, len(draft.Plugins))
		copy(out.Plugins, draft.Plugins)
		for i := range out.Plugins {
			keys := secretbox.PluginSecretKeys(out.Plugins[i].Kind)
			if len(keys) > 0 {
				sealed, err := secretbox.MigrateJSONToDP(r.dpSealer, r.secrets, out.Plugins[i].Config, keys, secretbox.AADPlugin(out.Plugins[i].ID))
				if err != nil {
					return WorkingDraft{}, errx.Internal("seal plugin config for sync", err)
				}
				out.Plugins[i].Config = sealed
			}
		}
	}
	if len(draft.Containers) > 0 {
		out.Containers = make([]container.Container, len(draft.Containers))
		copy(out.Containers, draft.Containers)
		for i := range out.Containers {
			sealed, err := secretbox.MigrateJSONToDP(r.dpSealer, r.secrets, out.Containers[i].Config, secretbox.ContainerSecretKeys, secretbox.AADContainer(out.Containers[i].ID))
			if err != nil {
				return WorkingDraft{}, errx.Internal("seal container config for sync", err)
			}
			out.Containers[i].Config = sealed
		}
	}
	if len(draft.LlmUpstreams) > 0 {
		out.LlmUpstreams = make([]aigw.LlmUpstream, len(draft.LlmUpstreams))
		copy(out.LlmUpstreams, draft.LlmUpstreams)
		for i := range out.LlmUpstreams {
			if len(out.LlmUpstreams[i].SealedHeaders) == 0 {
				continue
			}
			migrated := make([]aigw.LlmSealedHeader, len(out.LlmUpstreams[i].SealedHeaders))
			aad := secretbox.AADLlmUpstream(out.LlmUpstreams[i].ID)
			for j, h := range out.LlmUpstreams[i].SealedHeaders {
				sealed, err := secretbox.MigrateStringToDP(r.dpSealer, r.secrets, h.ValueEnc, aad)
				if err != nil {
					return WorkingDraft{}, errx.Internal("seal llm upstream header for sync", err)
				}
				migrated[j] = aigw.LlmSealedHeader{Name: h.Name, ValueEnc: sealed}
			}
			out.LlmUpstreams[i].SealedHeaders = migrated
		}
	}
	return out, nil
}

func (r *Repository) LoadActiveSnapshot(ctx context.Context) (*cachedSnapshot, error) {
	if r == nil || r.store == nil {
		return nil, nil
	}
	var snap cachedSnapshot
	err := r.store.QueryRow(ctx, `
		SELECT revision, config_hash, bundle_json, zstd_payload, gzip_payload
		FROM releases
		WHERE is_active = TRUE
		ORDER BY revision DESC
		LIMIT 1
	`).Scan(&snap.Revision, &snap.ConfigHash, &snap.BundleJSON, &snap.ZstdPayload, &snap.GzipPayload)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	return &snap, nil
}

func (r *Repository) PublishDraftAtBase(ctx context.Context, draft WorkingDraft, expectedBaseRev *uint64, summary string, sourcePRID *string, createdBy string) (*Release, *CompiledBundle, error) {
	var err error
	draft, err = r.DecryptDraft(draft)
	if err != nil {
		return nil, nil, err
	}

	var rel Release
	var compiled *CompiledBundle
	err = r.store.WithReleaseLock(ctx, func(tx *db.Tx) error {
		var maxRev uint64
		if err := tx.QueryRow(ctx, `SELECT COALESCE(MAX(revision), 0) FROM releases`).Scan(&maxRev); err != nil {
			return errx.Internal("read max release revision", err)
		}
		if expectedBaseRev != nil && maxRev > *expectedBaseRev {
			return errx.Conflict(
				"stale_pr_base",
				fmt.Sprintf("change request base revision (%d) is behind live revision (%d); rebase and re-approve before merging", *expectedBaseRev, maxRev),
				nil,
			)
		}
		nextRev := maxRev + 1

		compiled, err = Compile(draft, nextRev)
		if err != nil {
			return err
		}
		if strings.TrimSpace(summary) == "" {
			summary = compiled.Summary
		}

		if _, err := tx.Exec(ctx, `UPDATE releases SET is_active = FALSE WHERE is_active = TRUE`); err != nil {
			return errx.Internal("deactivate old release", err)
		}
		err = tx.QueryRow(ctx, `
			INSERT INTO releases (
				revision, config_hash, manifest_json, domains_json,
				bundle_json, zstd_payload, gzip_payload, summary,
				source_pr_id, created_by, is_active
			) VALUES (?,?,?,?,?,?,?,?,?,?,TRUE)
			RETURNING revision, config_hash, manifest_json, domains_json, summary, source_pr_id, created_by, is_active, created_at
		`, compiled.Revision, compiled.ConfigHash, string(compiled.ManifestJSON), string(compiled.DomainsJSON),
			compiled.BundleJSON, compiled.ZstdPayload, compiled.GzipPayload, summary, sourcePRID, createdBy,
		).Scan(&rel.Revision, &rel.ConfigHash, db.ScanJSON(&rel.ManifestJSON), db.ScanJSON(&rel.DomainsJSON), &rel.Summary, &rel.SourcePRID, &rel.CreatedBy, &rel.IsActive, db.ScanTime(&rel.CreatedAt))
		if err != nil {
			return errx.Internal("insert release", err)
		}
		if err := r.store.NotifyRelease(ctx, tx, rel.Revision); err != nil {
			return errx.Internal("notify release published", err)
		}
		return nil
	})
	if err != nil {
		return nil, nil, err
	}
	return &rel, compiled, nil
}

func (r *Repository) PatchActiveDomains(
	ctx context.Context,
	summary string,
	createdBy string,
	patch func(domains map[string]json.RawMessage) (bool, error),
) (*Release, *CompiledBundle, error) {
	var rel Release
	var compiled *CompiledBundle
	var skipped bool

	err := r.store.WithReleaseLock(ctx, func(tx *db.Tx) error {
		var domainsRaw json.RawMessage
		var maxRev uint64
		err := tx.QueryRow(ctx, `
			WITH active AS (
				SELECT domains_json FROM releases WHERE is_active = TRUE ORDER BY revision DESC LIMIT 1
			)
			SELECT active.domains_json, (SELECT COALESCE(MAX(revision), 0) FROM releases)
			FROM active
		`).Scan(db.ScanJSON(&domainsRaw), &maxRev)
		if errors.Is(err, sql.ErrNoRows) {
			skipped = true
			return nil
		}
		if err != nil {
			return errx.Internal("load active release domains", err)
		}

		var domains map[string]json.RawMessage
		if err := json.Unmarshal(domainsRaw, &domains); err != nil {
			return errx.Internal("decode active domains", err)
		}
		changed, err := patch(domains)
		if err != nil {
			return err
		}
		if !changed {
			skipped = true
			return nil
		}

		nextRev := maxRev + 1
		manifest := ManifestConfig{
			SchemaVersion: 1,
			Revision:      nextRev,
			Configuration: ManifestFiles{
				Files: []ManifestFileEntry{
					{Name: "listeners", Path: "listeners.json", Required: true},
					{Name: "upstreams", Path: "upstreams.json", Required: true},
					{Name: "containers", Path: "containers.json", Required: false},
					{Name: "tls", Path: "tls.json", Required: false},
					{Name: "etp", Path: "etp.json", Required: false},
					{Name: "routes", Path: "routes.json", Required: true},
					{Name: "plugins", Path: "plugins.json", Required: false},
					{Name: "ai", Path: "ai.json", Required: false},
				},
			},
		}
		manifestBytes, _ := json.Marshal(manifest)
		domainsBytes, _ := json.Marshal(domains)
		bundleBytes, err := json.Marshal(SnapshotEnvelope{
			SchemaVersion: 1,
			Revision:      nextRev,
			Manifest:      manifestBytes,
			Domains:       domains,
		})
		if err != nil {
			return errx.Internal("marshal patched bundle", err)
		}
		sum := sha256.Sum256(bundleBytes)
		zstdEnc, err := zstd.NewWriter(nil, zstd.WithEncoderLevel(zstd.SpeedDefault))
		if err != nil {
			return errx.Internal("create zstd encoder", err)
		}
		zstdBytes := zstdEnc.EncodeAll(bundleBytes, make([]byte, 0, len(bundleBytes)/2))
		_ = zstdEnc.Close()

		var gzBuf bytes.Buffer
		gzW, err := gzip.NewWriterLevel(&gzBuf, gzip.DefaultCompression)
		if err != nil {
			return errx.Internal("create gzip encoder", err)
		}
		_, _ = gzW.Write(bundleBytes)
		_ = gzW.Close()

		compiled = &CompiledBundle{
			Revision:     nextRev,
			ConfigHash:   hex.EncodeToString(sum[:]),
			ManifestJSON: manifestBytes,
			DomainsJSON:  domainsBytes,
			BundleJSON:   bundleBytes,
			ZstdPayload:  zstdBytes,
			GzipPayload:  gzBuf.Bytes(),
			Summary:      summary,
		}
		if _, err := tx.Exec(ctx, `UPDATE releases SET is_active = FALSE WHERE is_active = TRUE`); err != nil {
			return errx.Internal("deactivate old release", err)
		}
		err = tx.QueryRow(ctx, `
			INSERT INTO releases (
				revision, config_hash, manifest_json, domains_json,
				bundle_json, zstd_payload, gzip_payload, summary,
				source_pr_id, created_by, is_active
			) VALUES (?,?,?,?,?,?,?,?,NULL,?,TRUE)
			RETURNING revision, config_hash, manifest_json, domains_json, summary, source_pr_id, created_by, is_active, created_at
		`, compiled.Revision, compiled.ConfigHash, string(compiled.ManifestJSON), string(compiled.DomainsJSON),
			compiled.BundleJSON, compiled.ZstdPayload, compiled.GzipPayload, summary, createdBy,
		).Scan(&rel.Revision, &rel.ConfigHash, db.ScanJSON(&rel.ManifestJSON), db.ScanJSON(&rel.DomainsJSON), &rel.Summary, &rel.SourcePRID, &rel.CreatedBy, &rel.IsActive, db.ScanTime(&rel.CreatedAt))
		if err != nil {
			return errx.Internal("insert patched release", err)
		}
		if err := r.store.NotifyRelease(ctx, tx, rel.Revision); err != nil {
			return errx.Internal("notify patched release", err)
		}
		return nil
	})
	if err != nil || skipped {
		return nil, nil, err
	}
	return &rel, compiled, nil
}

func (r *Repository) RollbackToRevision(ctx context.Context, targetRev uint64, createdBy string) (*Release, *CompiledBundle, error) {
	var rel Release
	var compiled *CompiledBundle

	err := r.store.WithReleaseLock(ctx, func(tx *db.Tx) error {
		var domainsRaw json.RawMessage
		var oldSummary string
		var maxRev uint64
		err := tx.QueryRow(ctx, `
			WITH target AS (
				SELECT domains_json, summary FROM releases WHERE revision = ?
			)
			SELECT target.domains_json, target.summary, (SELECT COALESCE(MAX(revision), 0) FROM releases)
			FROM target
		`, targetRev).Scan(db.ScanJSON(&domainsRaw), &oldSummary, &maxRev)
		if errors.Is(err, sql.ErrNoRows) {
			return errx.NotFound("release_not_found", fmt.Sprintf("release revision %d not found", targetRev))
		}
		if err != nil {
			return errx.Internal("load target release", err)
		}

		var domains map[string]json.RawMessage
		if err := json.Unmarshal(domainsRaw, &domains); err != nil {
			return errx.Internal("decode target domains", err)
		}
		nextRev := maxRev + 1

		manifest := ManifestConfig{
			SchemaVersion: 1,
			Revision:      nextRev,
			Configuration: ManifestFiles{
				Files: []ManifestFileEntry{
					{Name: "listeners", Path: "listeners.json", Required: true},
					{Name: "upstreams", Path: "upstreams.json", Required: true},
					{Name: "containers", Path: "containers.json", Required: false},
					{Name: "tls", Path: "tls.json", Required: false},
					{Name: "etp", Path: "etp.json", Required: false},
					{Name: "routes", Path: "routes.json", Required: true},
					{Name: "plugins", Path: "plugins.json", Required: false},
				},
			},
		}
		manifestBytes, _ := json.Marshal(manifest)
		domainsBytes, _ := json.Marshal(domains)
		bundleBytes, err := json.Marshal(SnapshotEnvelope{
			SchemaVersion: 1,
			Revision:      nextRev,
			Manifest:      manifestBytes,
			Domains:       domains,
		})
		if err != nil {
			return errx.Internal("marshal rollback bundle", err)
		}

		curSummary := strings.TrimSpace(oldSummary)
		for strings.HasPrefix(curSummary, "Rollback to rev ") && strings.HasSuffix(curSummary, ")") {
			open := strings.IndexByte(curSummary, '(')
			if open < 0 || open+1 >= len(curSummary)-1 {
				break
			}
			curSummary = strings.TrimSpace(curSummary[open+1 : len(curSummary)-1])
		}

		sum := sha256.Sum256(bundleBytes)
		zstdEnc, err := zstd.NewWriter(nil, zstd.WithEncoderLevel(zstd.SpeedDefault))
		if err != nil {
			return errx.Internal("create zstd encoder", err)
		}
		zstdBytes := zstdEnc.EncodeAll(bundleBytes, make([]byte, 0, len(bundleBytes)/2))
		_ = zstdEnc.Close()

		var gzBuf bytes.Buffer
		gzW, err := gzip.NewWriterLevel(&gzBuf, gzip.DefaultCompression)
		if err != nil {
			return errx.Internal("create gzip encoder", err)
		}
		_, _ = gzW.Write(bundleBytes)
		_ = gzW.Close()

		compiled = &CompiledBundle{
			Revision:     nextRev,
			ConfigHash:   hex.EncodeToString(sum[:]),
			ManifestJSON: manifestBytes,
			DomainsJSON:  domainsBytes,
			BundleJSON:   bundleBytes,
			ZstdPayload:  zstdBytes,
			GzipPayload:  gzBuf.Bytes(),
			Summary:      fmt.Sprintf("Rollback to rev %d (%s)", targetRev, curSummary),
		}

		if _, err := tx.Exec(ctx, `UPDATE releases SET is_active = FALSE WHERE is_active = TRUE`); err != nil {
			return errx.Internal("deactivate old release", err)
		}
		err = tx.QueryRow(ctx, `
			INSERT INTO releases (
				revision, config_hash, manifest_json, domains_json,
				bundle_json, zstd_payload, gzip_payload, summary,
				source_pr_id, created_by, is_active
			) VALUES (?,?,?,?,?,?,?,?,NULL,?,TRUE)
			RETURNING revision, config_hash, manifest_json, domains_json, summary, source_pr_id, created_by, is_active, created_at
		`, compiled.Revision, compiled.ConfigHash, string(compiled.ManifestJSON), string(compiled.DomainsJSON),
			compiled.BundleJSON, compiled.ZstdPayload, compiled.GzipPayload, compiled.Summary, createdBy,
		).Scan(&rel.Revision, &rel.ConfigHash, db.ScanJSON(&rel.ManifestJSON), db.ScanJSON(&rel.DomainsJSON), &rel.Summary, &rel.SourcePRID, &rel.CreatedBy, &rel.IsActive, db.ScanTime(&rel.CreatedAt))
		if err != nil {
			return errx.Internal("insert rollback release", err)
		}

		type etpOwner struct {
			id    string
			level int
		}
		prevETPOwners := map[string]etpOwner{}
		if ownerRows, qErr := tx.Query(ctx, `SELECT id, owner_id, owner_level FROM etps`); qErr == nil {
			for ownerRows.Next() {
				var eid, oid string
				var olvl int
				if ownerRows.Scan(&eid, &oid, &olvl) == nil {
					prevETPOwners[eid] = etpOwner{id: oid, level: olvl}
				}
			}
			_ = ownerRows.Close()
		}

		for _, tbl := range []string{"routes", "plugins", "containers", "etps", "tls_profiles", "upstreams", "listeners"} {
			if _, err := tx.Exec(ctx, "DELETE FROM "+tbl); err != nil {
				return errx.Internal("clear "+tbl+" during rollback", err)
			}
		}

		if raw, ok := domains["listeners"]; ok && len(raw) > 0 {
			var doc struct {
				Listeners []map[string]any `json:"listeners"`
			}
			if err := json.Unmarshal(raw, &doc); err != nil {
				return errx.Internal("decode rollback listeners", err)
			}
			for _, item := range doc.Listeners {
				id, _ := item["id"].(string)
				addr, _ := item["address"].(string)
				app, _ := item["application"].(map[string]any)
				proto, _ := app["protocol"].(string)
				streamingBytes, _ := json.Marshal(app["streaming"])
				if string(streamingBytes) == "null" {
					streamingBytes = []byte("[]")
				}
				tlsObj, _ := item["tls"].(map[string]any)
				tlsEnabled, _ := tlsObj["enabled"].(bool)
				var tsArg any
				if ts, ok := item["telemetry_sampling"]; ok && ts != nil {
					b, _ := json.Marshal(ts)
					tsArg = string(b)
				}
				var xdpArg any
				if xdpVal, ok := item["xdp"]; ok && xdpVal != nil {
					b, _ := json.Marshal(xdpVal)
					xdpArg = string(b)
				}
				pc := map[string]any{}
				for _, k := range []string{"http1", "http2", "http3", "grpc", "tcp", "ai"} {
					if v, ok := item[k]; ok && v != nil {
						pc[k] = v
					}
				}
				pcBytes, _ := json.Marshal(pc)
				if _, err := tx.Exec(ctx, `
					INSERT INTO listeners (id, address, protocol, streaming_json, tls_enabled, telemetry_sampling_json, xdp_json, protocol_config_json, enabled, version)
					VALUES (?,?,?,?,?,?,?,?,TRUE,1)
				`, id, addr, proto, string(streamingBytes), tlsEnabled, tsArg, xdpArg, string(pcBytes)); err != nil {
					return errx.Internal("restore listener "+id, err)
				}
			}
		}

		if raw, ok := domains["upstreams"]; ok && len(raw) > 0 {
			var doc struct {
				Upstreams []map[string]any `json:"upstreams"`
			}
			if err := json.Unmarshal(raw, &doc); err != nil {
				return errx.Internal("decode rollback upstreams", err)
			}
			for _, item := range doc.Upstreams {
				id, _ := item["id"].(string)
				mode, _ := item["mode"].(string)
				proto, _ := item["protocol"].(map[string]any)
				trProto, _ := proto["transport"].(string)
				appProto, _ := proto["application"].(string)
				streamingBytes, _ := json.Marshal(proto["streaming"])
				if string(streamingBytes) == "null" {
					streamingBytes = []byte("[]")
				}
				epBytes, _ := json.Marshal(item["endpoints"])
				if string(epBytes) == "null" {
					epBytes = []byte("[]")
				}
				lbBytes, _ := json.Marshal(item["load_balancer"])
				toBytes, _ := json.Marshal(item["timeouts"])
				var targetArg, resolverArg, hcArg, poolArg, bufArg, tlsArg any
				if v, ok := item["target"]; ok && v != nil {
					b, _ := json.Marshal(v)
					targetArg = string(b)
				}
				if v, ok := item["resolver"]; ok && v != nil {
					b, _ := json.Marshal(v)
					resolverArg = string(b)
				}
				if v, ok := item["health_check"]; ok && v != nil {
					b, _ := json.Marshal(v)
					hcArg = string(b)
				}
				if v, ok := item["pool"]; ok && v != nil {
					b, _ := json.Marshal(v)
					poolArg = string(b)
				}
				if v, ok := item["buffer"]; ok && v != nil {
					b, _ := json.Marshal(v)
					bufArg = string(b)
				}
				if v, ok := item["tls"]; ok && v != nil {
					b, _ := json.Marshal(v)
					sealed, err := secretbox.SealDPJSON(r.dpSealer, r.secrets, b, nil, secretbox.TLSSecretKeys, secretbox.AADUpstream(id))
					if err != nil {
						return errx.Internal("seal rollback upstream tls", err)
					}
					tlsArg = string(sealed)
				}
				if _, err := tx.Exec(ctx, `
					INSERT INTO upstreams (id, mode, transport_protocol, application_protocol, streaming_json, target_json, resolver_json, endpoints_json, load_balancer_json, timeouts_json, health_check_json, tls_json, pool_json, buffer_json, enabled, version)
					VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,TRUE,1)
				`, id, mode, trProto, appProto, string(streamingBytes), targetArg, resolverArg, string(epBytes), string(lbBytes), string(toBytes), hcArg, tlsArg, poolArg, bufArg); err != nil {
					return errx.Internal("restore upstream "+id, err)
				}
			}
		}

		if raw, ok := domains["tls"]; ok && len(raw) > 0 {
			var doc struct {
				TLS []struct {
					ID          string   `json:"id"`
					SNI         []string `json:"sni"`
					CertPEM     string   `json:"cert_pem"`
					KeyPEM      string   `json:"key_pem"`
					ClientCAPEM *string  `json:"client_ca_pem"`
					Versions    []string `json:"versions"`
					ALPN        []string `json:"alpn"`
				} `json:"tls"`
			}
			if err := json.Unmarshal(raw, &doc); err != nil {
				return errx.Internal("decode rollback tls", err)
			}
			for _, item := range doc.TLS {
				id := strings.TrimSpace(item.ID)
				keyPEM, err := secretbox.SealDPString(r.dpSealer, r.secrets, item.KeyPEM, "", secretbox.AADTLS(id))
				if err != nil {
					return errx.Internal("seal rollback tls key_pem", err)
				}
				sniBytes, _ := json.Marshal(item.SNI)
				verBytes, _ := json.Marshal(item.Versions)
				alpnBytes, _ := json.Marshal(item.ALPN)
				if _, err := tx.Exec(ctx, `
					INSERT INTO tls_profiles (id, sni_json, cert_pem, key_pem, client_ca_pem, versions_json, alpn_json, enabled, version)
					VALUES (?,?,?,?,?,?,?,TRUE,1)
				`, id, string(sniBytes), item.CertPEM, keyPEM, item.ClientCAPEM, string(verBytes), string(alpnBytes)); err != nil {
					return errx.Internal("restore tls "+id, err)
				}
			}
		}

		if raw, ok := domains["etp"]; ok && len(raw) > 0 {
			var doc struct {
				ETPs []struct {
					ID               string          `json:"id"`
					Kind             string          `json:"kind"`
					Security         string          `json:"security"`
					Pool             json.RawMessage `json:"pool"`
					TLS              json.RawMessage `json:"tls"`
					Settings         json.RawMessage `json:"settings"`
					ConnectionKey    string          `json:"connection_key"`
					ConnectionSecret string          `json:"connection_secret"`
				} `json:"etps"`
			}
			if err := json.Unmarshal(raw, &doc); err != nil {
				return errx.Internal("decode rollback etp", err)
			}
			for _, item := range doc.ETPs {
				connKey := strings.TrimSpace(item.ConnectionKey)
				connSecret := strings.TrimSpace(item.ConnectionSecret)
				if connKey == "" || connSecret == "" {
					genKey, genSecret, err := secretbox.GenerateETPCredentials()
					if err != nil {
						return errx.Internal("generate rollback etp credentials", err)
					}
					if connKey == "" {
						connKey = genKey
					}
					if connSecret == "" {
						connSecret = genSecret
					}
				}
				aad := secretbox.AADETP(item.ID)
				sealedConnSecret, err := secretbox.SealDPString(r.dpSealer, r.secrets, connSecret, "", aad)
				if err != nil {
					return errx.Internal("seal rollback etp connection_secret", err)
				}
				sealedSettings, err := secretbox.SealDPJSON(r.dpSealer, r.secrets, item.Settings, nil, secretbox.ETPSecretKeys, aad)
				if err != nil {
					return errx.Internal("seal rollback etp settings", err)
				}
				var tlsArg any
				if len(bytes.TrimSpace(item.TLS)) > 0 && string(bytes.TrimSpace(item.TLS)) != "null" {
					sealedTLS, err := secretbox.SealDPJSON(r.dpSealer, r.secrets, item.TLS, nil, secretbox.TLSSecretKeys, aad)
					if err != nil {
						return errx.Internal("seal rollback etp tls", err)
					}
					tlsArg = string(sealedTLS)
				}
				poolStr := string(item.Pool)
				if strings.TrimSpace(poolStr) == "" || strings.TrimSpace(poolStr) == "null" {
					poolStr = `{"prewarm":0,"connect_timeout_ms":2000,"idle_timeout_ms":60000}`
				}
				owner := prevETPOwners[item.ID]
				if _, err := tx.Exec(ctx, `
					INSERT INTO etps (id, kind, security, pool_json, tls_json, settings_json, connection_key, connection_secret, owner_id, owner_level, enabled, version)
					VALUES (?,?,?,?,?,?,?,?,?,?,TRUE,1)
				`, item.ID, item.Kind, item.Security, poolStr, tlsArg, string(sealedSettings), connKey, sealedConnSecret, owner.id, owner.level); err != nil {
					return errx.Internal("restore etp "+item.ID, err)
				}
			}
		}

		if raw, ok := domains["plugins"]; ok && len(raw) > 0 {
			var doc struct {
				Plugins []struct {
					ID     string          `json:"id"`
					Kind   string          `json:"kind"`
					Config json.RawMessage `json:"config"`
				} `json:"plugins"`
			}
			if err := json.Unmarshal(raw, &doc); err != nil {
				return errx.Internal("decode rollback plugins", err)
			}
			for _, item := range doc.Plugins {
				phase, _ := plugin.PhaseForKind(item.Kind)
				if phase == "" {
					phase = "pre_upstream"
				}
				cfg := item.Config
				if keys := secretbox.PluginSecretKeys(item.Kind); len(keys) > 0 {
					var err error
					cfg, err = secretbox.SealDPJSON(r.dpSealer, r.secrets, cfg, nil, keys, secretbox.AADPlugin(item.ID))
					if err != nil {
						return errx.Internal("seal rollback plugin config", err)
					}
				}
				if _, err := tx.Exec(ctx, `
					INSERT INTO plugins (id, kind, phase, config_json, enabled, version)
					VALUES (?,?,?,?,TRUE,1)
				`, item.ID, item.Kind, phase, string(cfg)); err != nil {
					return errx.Internal("restore plugin "+item.ID, err)
				}
			}
		}

		if raw, ok := domains["containers"]; ok && len(raw) > 0 {
			var doc struct {
				Containers []map[string]any `json:"containers"`
			}
			if err := json.Unmarshal(raw, &doc); err != nil {
				return errx.Internal("decode rollback containers", err)
			}
			for _, item := range doc.Containers {
				id, _ := item["id"].(string)
				sha, _ := item["artifact_sha256"].(string)
				cfgMap := make(map[string]any, len(item))
				for k, v := range item {
					if k == "id" || k == "artifact_sha256" {
						continue
					}
					cfgMap[k] = v
				}
				cfgBytes, _ := json.Marshal(cfgMap)
				sealed, err := secretbox.SealDPJSON(r.dpSealer, r.secrets, cfgBytes, nil, secretbox.ContainerSecretKeys, secretbox.AADContainer(id))
				if err != nil {
					return errx.Internal("seal rollback container config", err)
				}
				if _, err := tx.Exec(ctx, `
					INSERT INTO containers (id, artifact_sha256, config_json, enabled, version)
					VALUES (?,?,?,TRUE,1)
				`, id, sha, string(sealed)); err != nil {
					return errx.Internal("restore container "+id, err)
				}
			}
		}

		if raw, ok := domains["routes"]; ok && len(raw) > 0 {
			var doc struct {
				Routes []struct {
					ID              string          `json:"id"`
					Kind            string          `json:"kind"`
					Listener        string          `json:"listener"`
					Upstream        string          `json:"upstream"`
					Container       string          `json:"container"`
					ETP             string          `json:"etp"`
					Match           json.RawMessage `json:"match"`
					Timeouts        json.RawMessage `json:"timeouts"`
					SessionAffinity json.RawMessage `json:"session_affinity"`
					Plugins         json.RawMessage `json:"plugins"`
				} `json:"routes"`
			}
			if err := json.Unmarshal(raw, &doc); err != nil {
				return errx.Internal("decode rollback routes", err)
			}
			for _, item := range doc.Routes {
				toStr := string(item.Timeouts)
				if strings.TrimSpace(toStr) == "" || strings.TrimSpace(toStr) == "null" {
					toStr = `{"downstream_idle_ms":60000}`
				}
				var affArg any
				if len(bytes.TrimSpace(item.SessionAffinity)) > 0 && string(bytes.TrimSpace(item.SessionAffinity)) != "null" {
					affArg = string(item.SessionAffinity)
				}
				plgStr := string(item.Plugins)
				if strings.TrimSpace(plgStr) == "" || strings.TrimSpace(plgStr) == "null" {
					plgStr = `{}`
				}
				if _, err := tx.Exec(ctx, `
					INSERT INTO routes (id, kind, listener_id, upstream_id, container_id, etp_id, match_json, timeouts_json, session_affinity_json, plugins_json, enabled, version)
					VALUES (?,?,?,?,?,?,?,?,?,?,TRUE,1)
				`, item.ID, item.Kind, item.Listener, item.Upstream, item.Container, item.ETP, string(item.Match), toStr, affArg, plgStr); err != nil {
					return errx.Internal("restore route "+item.ID, err)
				}
			}
		}

		if err := r.store.NotifyRelease(ctx, tx, rel.Revision); err != nil {
			return errx.Internal("notify release rollback", err)
		}
		return nil
	})
	if err != nil {
		return nil, nil, err
	}
	return &rel, compiled, nil
}

func (r *Repository) GetActiveRelease(ctx context.Context) (*Release, error) {
	var rel Release
	err := r.store.QueryRow(ctx, `
		SELECT revision, config_hash, manifest_json, domains_json, summary, source_pr_id, created_by, is_active, created_at
		FROM releases WHERE is_active = TRUE ORDER BY revision DESC LIMIT 1
	`).Scan(&rel.Revision, &rel.ConfigHash, db.ScanJSON(&rel.ManifestJSON), db.ScanJSON(&rel.DomainsJSON), &rel.Summary, &rel.SourcePRID, &rel.CreatedBy, &rel.IsActive, db.ScanTime(&rel.CreatedAt))
	if errors.Is(err, sql.ErrNoRows) {
		return nil, nil
	}
	if err != nil {
		return nil, errx.Internal("get active release", err)
	}
	return &rel, nil
}

func (r *Repository) ListReleases(ctx context.Context, limit int) ([]Release, error) {
	rows, err := r.store.Query(ctx, `
		SELECT revision, config_hash, summary, source_pr_id, created_by, is_active, created_at
		FROM releases ORDER BY revision DESC LIMIT ?
	`, limit)
	if err != nil {
		return nil, errx.Internal("list releases", err)
	}
	defer func() { _ = rows.Close() }()

	out := []Release{}
	for rows.Next() {
		var rel Release
		if err := rows.Scan(&rel.Revision, &rel.ConfigHash, &rel.Summary, &rel.SourcePRID, &rel.CreatedBy, &rel.IsActive, db.ScanTime(&rel.CreatedAt)); err != nil {
			return nil, errx.Internal("scan release", err)
		}
		out = append(out, rel)
	}
	if err := rows.Err(); err != nil {
		return nil, errx.Internal("iterate releases", err)
	}
	return out, nil
}

func (r *Repository) GetRelease(ctx context.Context, rev uint64) (*Release, error) {
	var rel Release
	err := r.store.QueryRow(ctx, `
		SELECT revision, config_hash, manifest_json, domains_json, summary, source_pr_id, created_by, is_active, created_at
		FROM releases WHERE revision = ?
	`, rev).Scan(&rel.Revision, &rel.ConfigHash, db.ScanJSON(&rel.ManifestJSON), db.ScanJSON(&rel.DomainsJSON), &rel.Summary, &rel.SourcePRID, &rel.CreatedBy, &rel.IsActive, db.ScanTime(&rel.CreatedAt))
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("release_not_found", fmt.Sprintf("release revision %d not found", rev))
	}
	if err != nil {
		return nil, errx.Internal("get release", err)
	}
	return &rel, nil
}
