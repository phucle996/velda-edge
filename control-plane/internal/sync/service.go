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
	"log"
	"strings"
	"sync/atomic"
	"time"

	"github.com/klauspost/compress/zstd"
	"github.com/phucle/velda-edge/control-plane/internal/etp"
	"github.com/phucle/velda-edge/control-plane/internal/listener"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	"github.com/phucle/velda-edge/control-plane/internal/plugin"
	"github.com/phucle/velda-edge/control-plane/internal/route"
	tlspkg "github.com/phucle/velda-edge/control-plane/internal/tls"
	"github.com/phucle/velda-edge/control-plane/internal/upstream"
)

const (
	HeaderConfigHash = "X-Velda-Config-Hash"
	HeaderRevision   = "X-Velda-Revision"
)

type Release struct {
	Revision     uint64          `json:"revision"`
	ConfigHash   string          `json:"config_hash"`
	ManifestJSON json.RawMessage `json:"manifest_json,omitempty"`
	DomainsJSON  json.RawMessage `json:"domains_json,omitempty"`
	Summary      string          `json:"summary"`
	SourcePRID   *string         `json:"source_pr_id,omitempty"`
	CreatedBy    string          `json:"created_by"`
	IsActive     bool            `json:"is_active"`
	CreatedAt    time.Time       `json:"created_at"`
}

type cachedSnapshot struct {
	Revision    uint64
	ConfigHash  string
	BundleJSON  []byte
	ZstdPayload []byte
	GzipPayload []byte
}

type Service struct {
	store     *db.Store
	listeners *listener.Repository
	upstreams *upstream.Repository
	tlsRepo   *tlspkg.Repository
	etps      *etp.Repository
	plugins   *plugin.Repository
	routes               *route.Repository
	secrets              *secretbox.Box
	cached               atomic.Pointer[cachedSnapshot]
	syncPollsOK          atomic.Uint64
	syncPollsNotModified atomic.Uint64
	syncPollsError       atomic.Uint64
}

func (s *Service) SetSecrets(box *secretbox.Box) {
	s.secrets = box
}

func (s *Service) decryptDraft(draft WorkingDraft) (WorkingDraft, error) {
	if s.secrets == nil {
		return draft, nil
	}
	out := draft
	if len(draft.Upstreams) > 0 {
		out.Upstreams = make([]upstream.Upstream, len(draft.Upstreams))
		copy(out.Upstreams, draft.Upstreams)
		for i := range out.Upstreams {
			opened, err := s.secrets.OpenJSON(out.Upstreams[i].TLS)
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
			opened, err := s.secrets.Open(out.TLS[i].KeyPEM)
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
			sOpened, err := s.secrets.OpenJSON(out.ETPs[i].Settings)
			if err != nil {
				return WorkingDraft{}, errx.Internal("decrypt etp settings", err)
			}
			out.ETPs[i].Settings = sOpened
			tOpened, err := s.secrets.OpenJSON(out.ETPs[i].TLS)
			if err != nil {
				return WorkingDraft{}, errx.Internal("decrypt etp tls", err)
			}
			out.ETPs[i].TLS = tOpened
		}
	}
	if len(draft.Plugins) > 0 {
		out.Plugins = make([]plugin.Plugin, len(draft.Plugins))
		copy(out.Plugins, draft.Plugins)
		for i := range out.Plugins {
			opened, err := s.secrets.OpenJSON(out.Plugins[i].Config)
			if err != nil {
				return WorkingDraft{}, errx.Internal("decrypt plugin config", err)
			}
			out.Plugins[i].Config = opened
		}
	}
	return out, nil
}

func NewService(
	store *db.Store,
	listeners *listener.Repository,
	upstreams *upstream.Repository,
	tlsRepo *tlspkg.Repository,
	etps *etp.Repository,
	plugins *plugin.Repository,
	routes *route.Repository,
) *Service {
	return &Service{
		store:     store,
		listeners: listeners,
		upstreams: upstreams,
		tlsRepo:   tlsRepo,
		etps:      etps,
		plugins:   plugins,
		routes:    routes,
	}
}

func (s *Service) LoadActiveCache(ctx context.Context) error {
	if s.store == nil {
		return nil
	}
	var snap cachedSnapshot
	err := s.store.QueryRow(ctx, `
		SELECT revision, config_hash, bundle_json, zstd_payload, gzip_payload
		FROM releases
		WHERE is_active = TRUE
		ORDER BY revision DESC
		LIMIT 1
	`).Scan(&snap.Revision, &snap.ConfigHash, &snap.BundleJSON, &snap.ZstdPayload, &snap.GzipPayload)
	if errors.Is(err, sql.ErrNoRows) {
		s.cached.Store(nil)
		return nil
	}
	if err != nil {
		return err
	}
	s.cached.Store(&snap)
	return nil
}

// StartReplicaListener subscribes to PostgreSQL LISTEN/NOTIFY so every replica refreshes its
// pre-compressed zstd/gzip snapshot cache immediately when any instance publishes a release.
// In embedded SQLite (single-node) mode this is a no-op.
func (s *Service) StartReplicaListener(ctx context.Context) {
	if !s.store.IsPostgres() {
		return
	}
	go func() {
		for {
			if ctx.Err() != nil {
				return
			}
			if err := s.listenLoop(ctx); err != nil && ctx.Err() == nil {
				log.Printf("[Sync] PG LISTEN error (reconnecting in 2s): %v", err)
				select {
				case <-time.After(2 * time.Second):
				case <-ctx.Done():
					return
				}
			}
		}
	}()
}

func (s *Service) listenLoop(ctx context.Context) error {
	if s.store.Pool == nil {
		return nil
	}
	conn, err := s.store.Pool.Acquire(ctx)
	if err != nil {
		return err
	}
	defer conn.Release()

	if _, err := conn.Exec(ctx, "LISTEN "+db.ReleaseNotifyChannel); err != nil {
		return err
	}
	if err := s.LoadActiveCache(ctx); err != nil {
		log.Printf("[Sync] cache reload warning: %v", err)
	}

	for {
		_, err := conn.Conn().WaitForNotification(ctx)
		if err != nil {
			return err
		}
		if err := s.LoadActiveCache(ctx); err != nil {
			log.Printf("[Sync] cache reload after NOTIFY failed: %v", err)
		}
	}
}

func (s *Service) ReadWorkingDraft(ctx context.Context) (WorkingDraft, error) {
	lsns, _, err := s.listeners.List(ctx, 10_000, 0, nil)
	if err != nil {
		return WorkingDraft{}, err
	}
	ups, _, err := s.upstreams.List(ctx, 10_000, 0, nil)
	if err != nil {
		return WorkingDraft{}, err
	}
	tlsItems, _, err := s.tlsRepo.List(ctx, 10_000, 0, nil)
	if err != nil {
		return WorkingDraft{}, err
	}
	etpItems, _, err := s.etps.List(ctx, 10_000, 0, nil)
	if err != nil {
		return WorkingDraft{}, err
	}
	plgs, _, err := s.plugins.List(ctx, 10_000, 0, nil)
	if err != nil {
		return WorkingDraft{}, err
	}
	rts, _, err := s.routes.List(ctx, 10_000, 0, nil)
	if err != nil {
		return WorkingDraft{}, err
	}
	return WorkingDraft{
		Listeners: lsns,
		Upstreams: ups,
		TLS:       tlsItems,
		ETPs:      etpItems,
		Plugins:   plgs,
		Routes:    rts,
	}, nil
}

func (s *Service) CompilePreview(ctx context.Context, draft WorkingDraft, nextRev uint64) (*CompiledBundle, error) {
	dec, err := s.decryptDraft(draft)
	if err != nil {
		return nil, err
	}
	return Compile(dec, nextRev)
}

func (s *Service) ValidateDryRun(ctx context.Context) (*CompiledBundle, error) {
	draft, err := s.ReadWorkingDraft(ctx)
	if err != nil {
		return nil, err
	}
	draft, err = s.decryptDraft(draft)
	if err != nil {
		return nil, err
	}
	nextRev := uint64(1)
	if cur := s.cached.Load(); cur != nil {
		nextRev = cur.Revision + 1
	}
	return Compile(draft, nextRev)
}

func (s *Service) PublishWorkingDraft(ctx context.Context, summary string, sourcePRID *string, createdBy string) (*Release, error) {
	return s.PublishWorkingDraftAtBase(ctx, nil, summary, sourcePRID, createdBy)
}

func (s *Service) PublishWorkingDraftAtBase(ctx context.Context, expectedBaseRev *uint64, summary string, sourcePRID *string, createdBy string) (*Release, error) {
	draft, err := s.ReadWorkingDraft(ctx)
	if err != nil {
		return nil, err
	}
	return s.PublishDraftAtBase(ctx, draft, expectedBaseRev, summary, sourcePRID, createdBy)
}

func (s *Service) PublishDraft(ctx context.Context, draft WorkingDraft, summary string, sourcePRID *string, createdBy string) (*Release, error) {
	return s.PublishDraftAtBase(ctx, draft, nil, summary, sourcePRID, createdBy)
}

func (s *Service) PublishDraftAtBase(ctx context.Context, draft WorkingDraft, expectedBaseRev *uint64, summary string, sourcePRID *string, createdBy string) (*Release, error) {
	var rel Release
	var compiled *CompiledBundle

	var err error
	draft, err = s.decryptDraft(draft)
	if err != nil {
		return nil, err
	}

	err = s.store.WithReleaseLock(ctx, func(tx *db.Tx) error {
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

		var err error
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

		if err := s.store.NotifyRelease(ctx, tx, rel.Revision); err != nil {
			return errx.Internal("notify release published", err)
		}
		return nil
	})
	if err != nil {
		return nil, err
	}

	s.cached.Store(&cachedSnapshot{
		Revision:    compiled.Revision,
		ConfigHash:  compiled.ConfigHash,
		BundleJSON:  compiled.BundleJSON,
		ZstdPayload: compiled.ZstdPayload,
		GzipPayload: compiled.GzipPayload,
	})
	rel.DomainsJSON = secretbox.RedactJSON(rel.DomainsJSON, secretbox.AllConfigSecretKeys())
	return &rel, nil
}

// RollbackToRevision publishes a new monotonically increasing revision whose domain content
// matches targetRev so velda-sync accepts the rollback cleanly without violating anti-rollback checks.
func (s *Service) RollbackToRevision(ctx context.Context, targetRev uint64, createdBy string) (*Release, error) {
	var rel Release
	var compiled *CompiledBundle

	err := s.store.WithReleaseLock(ctx, func(tx *db.Tx) error {
		var domainsRaw json.RawMessage
		var oldSummary string
		err := tx.QueryRow(ctx, `SELECT domains_json, summary FROM releases WHERE revision = ?`, targetRev).
			Scan(db.ScanJSON(&domainsRaw), &oldSummary)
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

		var maxRev uint64
		if err := tx.QueryRow(ctx, `SELECT COALESCE(MAX(revision), 0) FROM releases`).Scan(&maxRev); err != nil {
			return errx.Internal("read max revision", err)
		}
		nextRev := maxRev + 1

		if etpRaw, ok := domains["etp"]; ok {
			var etpMap map[string]any
			if json.Unmarshal(etpRaw, &etpMap) == nil {
				delete(etpMap, "revision")
				if updated, err := json.Marshal(etpMap); err == nil {
					domains["etp"] = updated
				}
			}
		}

		manifest := ManifestConfig{
			SchemaVersion: 1,
			Revision:      nextRev,
			Configuration: ManifestFiles{
				Files: []ManifestFileEntry{
					{Name: "listeners", Path: "listeners.json", Required: true},
					{Name: "upstreams", Path: "upstreams.json", Required: true},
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

		compiled, err = compressPrebuilt(nextRev, manifestBytes, domainsBytes, bundleBytes, fmt.Sprintf("Rollback to rev %d (%s)", targetRev, unwrapRollbackSummary(oldSummary)))
		if err != nil {
			return err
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

		if err := s.restoreDraftFromDomainsTx(ctx, tx, domains); err != nil {
			return err
		}

		if err := s.store.NotifyRelease(ctx, tx, rel.Revision); err != nil {
			return errx.Internal("notify release rollback", err)
		}
		return nil
	})
	if err != nil {
		return nil, err
	}

	s.cached.Store(&cachedSnapshot{
		Revision:    compiled.Revision,
		ConfigHash:  compiled.ConfigHash,
		BundleJSON:  compiled.BundleJSON,
		ZstdPayload: compiled.ZstdPayload,
		GzipPayload: compiled.GzipPayload,
	})
	rel.DomainsJSON = secretbox.RedactJSON(rel.DomainsJSON, secretbox.AllConfigSecretKeys())
	return &rel, nil
}

func (s *Service) restoreDraftFromDomainsTx(ctx context.Context, tx *db.Tx, domains map[string]json.RawMessage) error {
	for _, tbl := range []string{"routes", "plugins", "etps", "tls_profiles", "upstreams", "listeners"} {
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
			tr, _ := item["transport"].(map[string]any)
			trProto, _ := tr["protocol"].(string)
			app, _ := item["application"].(map[string]any)
			appProto, _ := app["protocol"].(string)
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
			pc := map[string]any{}
			for _, k := range []string{"http1", "http2", "http3", "grpc", "raw"} {
				if v, ok := item[k]; ok && v != nil {
					pc[k] = v
				}
			}
			pcBytes, _ := json.Marshal(pc)
			if _, err := tx.Exec(ctx, `
				INSERT INTO listeners (id, address, transport_protocol, application_protocol, streaming_json, tls_enabled, telemetry_sampling_json, protocol_config_json, enabled, version)
				VALUES (?,?,?,?,?,?,?,?,TRUE,1)
			`, id, addr, trProto, appProto, string(streamingBytes), tlsEnabled, tsArg, string(pcBytes)); err != nil {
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
			optJSON := func(key string) any {
				v, ok := item[key]
				if !ok || v == nil {
					return nil
				}
				b, _ := json.Marshal(v)
				return string(b)
			}
			var tlsArg any
			if v, ok := item["tls"]; ok && v != nil {
				b, _ := json.Marshal(v)
				sealed, err := s.secrets.SealJSON(b, nil, secretbox.TLSSecretKeys)
				if err != nil {
					return errx.Internal("seal rollback upstream tls", err)
				}
				tlsArg = string(sealed)
			}
			if _, err := tx.Exec(ctx, `
				INSERT INTO upstreams (id, mode, transport_protocol, application_protocol, streaming_json, target_json, resolver_json, endpoints_json, load_balancer_json, timeouts_json, health_check_json, tls_json, pool_json, buffer_json, enabled, version)
				VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,TRUE,1)
			`, id, mode, trProto, appProto, string(streamingBytes), optJSON("target"), optJSON("resolver"), string(epBytes), string(lbBytes), string(toBytes), optJSON("health_check"), tlsArg, optJSON("pool"), optJSON("buffer")); err != nil {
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
		for idx, item := range doc.TLS {
			id := strings.TrimSpace(item.ID)
			if id == "" {
				if len(item.SNI) > 0 {
					clean := strings.NewReplacer("*", "wild", ".", "-", "_", "-").Replace(strings.ToLower(item.SNI[0]))
					id = fmt.Sprintf("tls-%s", clean)
				} else {
					id = fmt.Sprintf("tls-%d", idx+1)
				}
			}
			keyPEM := item.KeyPEM
			if s.secrets != nil {
				sealed, err := s.secrets.Seal(keyPEM)
				if err != nil {
					return errx.Internal("seal rollback tls key_pem", err)
				}
				keyPEM = sealed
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
				ID       string          `json:"id"`
				Kind     string          `json:"kind"`
				Security string          `json:"security"`
				Pool     json.RawMessage `json:"pool"`
				TLS      json.RawMessage `json:"tls"`
				Settings json.RawMessage `json:"settings"`
			} `json:"etps"`
		}
		if err := json.Unmarshal(raw, &doc); err != nil {
			return errx.Internal("decode rollback etp", err)
		}
		for _, item := range doc.ETPs {
			sealedSettings, err := s.secrets.SealJSON(item.Settings, nil, secretbox.ETPSecretKeys)
			if err != nil {
				return errx.Internal("seal rollback etp settings", err)
			}
			var tlsArg any
			if len(bytes.TrimSpace(item.TLS)) > 0 && string(bytes.TrimSpace(item.TLS)) != "null" {
				sealedTLS, err := s.secrets.SealJSON(item.TLS, nil, secretbox.TLSSecretKeys)
				if err != nil {
					return errx.Internal("seal rollback etp tls", err)
				}
				tlsArg = string(sealedTLS)
			}
			poolStr := string(item.Pool)
			if strings.TrimSpace(poolStr) == "" || strings.TrimSpace(poolStr) == "null" {
				poolStr = `{"pool_size":4,"connect_timeout_ms":2000,"idle_timeout_ms":60000}`
			}
			if _, err := tx.Exec(ctx, `
				INSERT INTO etps (id, kind, security, pool_json, tls_json, settings_json, enabled, version)
				VALUES (?,?,?,?,?,?,TRUE,1)
			`, item.ID, item.Kind, item.Security, poolStr, tlsArg, string(sealedSettings)); err != nil {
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
				cfg, err = s.secrets.SealJSON(cfg, nil, keys)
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

	if raw, ok := domains["routes"]; ok && len(raw) > 0 {
		var doc struct {
			Routes []struct {
				ID              string          `json:"id"`
				Kind            string          `json:"kind"`
				Listener        string          `json:"listener"`
				Upstream        string          `json:"upstream"`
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
				INSERT INTO routes (id, kind, listener_id, upstream_id, match_json, timeouts_json, session_affinity_json, plugins_json, enabled, version)
				VALUES (?,?,?,?,?,?,?,?,TRUE,1)
			`, item.ID, item.Kind, item.Listener, item.Upstream, string(item.Match), toStr, affArg, plgStr); err != nil {
				return errx.Internal("restore route "+item.ID, err)
			}
		}
	}

	return nil
}

func unwrapRollbackSummary(s string) string {
	cur := strings.TrimSpace(s)
	for strings.HasPrefix(cur, "Rollback to rev ") && strings.HasSuffix(cur, ")") {
		open := strings.IndexByte(cur, '(')
		if open < 0 || open+1 >= len(cur)-1 {
			break
		}
		cur = strings.TrimSpace(cur[open+1 : len(cur)-1])
	}
	return cur
}

func compressPrebuilt(rev uint64, manifestBytes, domainsBytes, bundleBytes []byte, summary string) (*CompiledBundle, error) {
	sum := sha256.Sum256(bundleBytes)
	zstdEnc, err := zstd.NewWriter(nil, zstd.WithEncoderLevel(zstd.SpeedDefault))
	if err != nil {
		return nil, errx.Internal("create zstd encoder", err)
	}
	zstdBytes := zstdEnc.EncodeAll(bundleBytes, make([]byte, 0, len(bundleBytes)/2))
	_ = zstdEnc.Close()

	var gzBuf bytes.Buffer
	gzW, err := gzip.NewWriterLevel(&gzBuf, gzip.DefaultCompression)
	if err != nil {
		return nil, errx.Internal("create gzip encoder", err)
	}
	_, _ = gzW.Write(bundleBytes)
	_ = gzW.Close()

	return &CompiledBundle{
		Revision:     rev,
		ConfigHash:   hex.EncodeToString(sum[:]),
		ManifestJSON: manifestBytes,
		DomainsJSON:  domainsBytes,
		BundleJSON:   bundleBytes,
		ZstdPayload:  zstdBytes,
		GzipPayload:  gzBuf.Bytes(),
		Summary:      summary,
	}, nil
}

func (s *Service) GetActiveRelease(ctx context.Context) (*Release, error) {
	var rel Release
	err := s.store.QueryRow(ctx, `
		SELECT revision, config_hash, manifest_json, domains_json, summary, source_pr_id, created_by, is_active, created_at
		FROM releases WHERE is_active = TRUE ORDER BY revision DESC LIMIT 1
	`).Scan(&rel.Revision, &rel.ConfigHash, db.ScanJSON(&rel.ManifestJSON), db.ScanJSON(&rel.DomainsJSON), &rel.Summary, &rel.SourcePRID, &rel.CreatedBy, &rel.IsActive, db.ScanTime(&rel.CreatedAt))
	if errors.Is(err, sql.ErrNoRows) {
		return nil, nil
	}
	if err != nil {
		return nil, errx.Internal("get active release", err)
	}
	rel.DomainsJSON = secretbox.RedactJSON(rel.DomainsJSON, secretbox.AllConfigSecretKeys())
	return &rel, nil
}

func (s *Service) ListReleases(ctx context.Context, limit int) ([]Release, error) {
	if limit <= 0 || limit > 200 {
		limit = 50
	}
	rows, err := s.store.Query(ctx, `
		SELECT revision, config_hash, summary, source_pr_id, created_by, is_active, created_at
		FROM releases ORDER BY revision DESC LIMIT ?
	`, limit)
	if err != nil {
		return nil, errx.Internal("list releases", err)
	}
	defer func() { _ = rows.Close() }()

	var out []Release
	for rows.Next() {
		var rel Release
		if err := rows.Scan(&rel.Revision, &rel.ConfigHash, &rel.Summary, &rel.SourcePRID, &rel.CreatedBy, &rel.IsActive, db.ScanTime(&rel.CreatedAt)); err != nil {
			return nil, errx.Internal("scan release", err)
		}
		out = append(out, rel)
	}
	if out == nil {
		out = []Release{}
	}
	return out, nil
}

func (s *Service) GetRelease(ctx context.Context, rev uint64) (*Release, error) {
	var rel Release
	err := s.store.QueryRow(ctx, `
		SELECT revision, config_hash, manifest_json, domains_json, summary, source_pr_id, created_by, is_active, created_at
		FROM releases WHERE revision = ?
	`, rev).Scan(&rel.Revision, &rel.ConfigHash, db.ScanJSON(&rel.ManifestJSON), db.ScanJSON(&rel.DomainsJSON), &rel.Summary, &rel.SourcePRID, &rel.CreatedBy, &rel.IsActive, db.ScanTime(&rel.CreatedAt))
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errx.NotFound("release_not_found", fmt.Sprintf("release revision %d not found", rev))
	}
	if err != nil {
		return nil, errx.Internal("get release", err)
	}
	rel.DomainsJSON = secretbox.RedactJSON(rel.DomainsJSON, secretbox.AllConfigSecretKeys())
	return &rel, nil
}
