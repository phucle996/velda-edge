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
	"net/http"
	"strconv"
	"strings"
	"sync/atomic"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/jackc/pgx/v5"
	"github.com/klauspost/compress/zstd"
	"github.com/phucle/velda-edge/control-plane/internal/auth"
	"github.com/phucle/velda-edge/control-plane/internal/etp"
	"github.com/phucle/velda-edge/control-plane/internal/listener"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/httpx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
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
	routes    *route.Repository
	cached    atomic.Pointer[cachedSnapshot]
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
	conn, err := pgx.Connect(ctx, s.store.DSN)
	if err != nil {
		return err
	}
	defer func() { _ = conn.Close(context.Background()) }()

	if _, err := conn.Exec(ctx, "LISTEN "+db.ReleaseNotifyChannel); err != nil {
		return err
	}
	if err := s.LoadActiveCache(ctx); err != nil {
		log.Printf("[Sync] cache reload warning: %v", err)
	}

	for {
		_, err := conn.WaitForNotification(ctx)
		if err != nil {
			return err
		}
		if err := s.LoadActiveCache(ctx); err != nil {
			log.Printf("[Sync] cache reload after NOTIFY failed: %v", err)
		}
	}
}

func (s *Service) ReadWorkingDraft(ctx context.Context) (WorkingDraft, error) {
	all := httpx.PageQuery{Limit: 10_000, Offset: 0}
	lsns, _, err := s.listeners.List(ctx, all)
	if err != nil {
		return WorkingDraft{}, err
	}
	ups, _, err := s.upstreams.List(ctx, all)
	if err != nil {
		return WorkingDraft{}, err
	}
	tlsItems, _, err := s.tlsRepo.List(ctx, all)
	if err != nil {
		return WorkingDraft{}, err
	}
	etpItems, _, err := s.etps.List(ctx, all)
	if err != nil {
		return WorkingDraft{}, err
	}
	plgs, _, err := s.plugins.List(ctx, all)
	if err != nil {
		return WorkingDraft{}, err
	}
	rts, _, err := s.routes.List(ctx, all)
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

func (s *Service) ValidateDryRun(ctx context.Context) (*CompiledBundle, error) {
	draft, err := s.ReadWorkingDraft(ctx)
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
	draft, err := s.ReadWorkingDraft(ctx)
	if err != nil {
		return nil, err
	}
	return s.PublishDraft(ctx, draft, summary, sourcePRID, createdBy)
}

func (s *Service) PublishDraft(ctx context.Context, draft WorkingDraft, summary string, sourcePRID *string, createdBy string) (*Release, error) {
	var rel Release
	var compiled *CompiledBundle

	err := s.store.WithReleaseLock(ctx, func(tx *db.Tx) error {
		var maxRev uint64
		if err := tx.QueryRow(ctx, `SELECT COALESCE(MAX(revision), 0) FROM releases`).Scan(&maxRev); err != nil {
			return httpx.Internal("read max release revision", err)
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
			return httpx.Internal("deactivate old release", err)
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
			return httpx.Internal("insert release", err)
		}

		if err := s.store.NotifyRelease(ctx, tx, rel.Revision); err != nil {
			return httpx.Internal("notify release published", err)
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
			return httpx.NotFound("release_not_found", fmt.Sprintf("release revision %d not found", targetRev))
		}
		if err != nil {
			return httpx.Internal("load target release", err)
		}

		var domains map[string]json.RawMessage
		if err := json.Unmarshal(domainsRaw, &domains); err != nil {
			return httpx.Internal("decode target domains", err)
		}

		var maxRev uint64
		if err := tx.QueryRow(ctx, `SELECT COALESCE(MAX(revision), 0) FROM releases`).Scan(&maxRev); err != nil {
			return httpx.Internal("read max revision", err)
		}
		nextRev := maxRev + 1

		if etpRaw, ok := domains["etp"]; ok {
			var etpMap map[string]any
			if json.Unmarshal(etpRaw, &etpMap) == nil {
				etpMap["revision"] = nextRev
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
			return httpx.Internal("marshal rollback bundle", err)
		}

		compiled, err = compressPrebuilt(nextRev, manifestBytes, domainsBytes, bundleBytes, fmt.Sprintf("Rollback to rev %d (%s)", targetRev, oldSummary))
		if err != nil {
			return err
		}

		if _, err := tx.Exec(ctx, `UPDATE releases SET is_active = FALSE WHERE is_active = TRUE`); err != nil {
			return httpx.Internal("deactivate old release", err)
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
			return httpx.Internal("insert rollback release", err)
		}

		_ = s.store.NotifyRelease(ctx, tx, rel.Revision)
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
	return &rel, nil
}

func compressPrebuilt(rev uint64, manifestBytes, domainsBytes, bundleBytes []byte, summary string) (*CompiledBundle, error) {
	sum := sha256.Sum256(bundleBytes)
	zstdEnc, err := zstd.NewWriter(nil, zstd.WithEncoderLevel(zstd.SpeedDefault))
	if err != nil {
		return nil, httpx.Internal("create zstd encoder", err)
	}
	zstdBytes := zstdEnc.EncodeAll(bundleBytes, make([]byte, 0, len(bundleBytes)/2))
	_ = zstdEnc.Close()

	var gzBuf bytes.Buffer
	gzW, err := gzip.NewWriterLevel(&gzBuf, gzip.DefaultCompression)
	if err != nil {
		return nil, httpx.Internal("create gzip encoder", err)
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
		return nil, httpx.Internal("get active release", err)
	}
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
		return nil, httpx.Internal("list releases", err)
	}
	defer func() { _ = rows.Close() }()

	var out []Release
	for rows.Next() {
		var rel Release
		if err := rows.Scan(&rel.Revision, &rel.ConfigHash, &rel.Summary, &rel.SourcePRID, &rel.CreatedBy, &rel.IsActive, db.ScanTime(&rel.CreatedAt)); err != nil {
			return nil, httpx.Internal("scan release", err)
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
		return nil, httpx.NotFound("release_not_found", fmt.Sprintf("release revision %d not found", rev))
	}
	if err != nil {
		return nil, httpx.Internal("get release", err)
	}
	return &rel, nil
}

// RegisterSyncRoutes mounts the stateless velda-sync snapshot API on the dedicated Sync port.
func RegisterSyncRoutes(r *gin.Engine, svc *Service, syncAuth gin.HandlerFunc) {
	r.GET("/healthz", func(c *gin.Context) {
		c.JSON(http.StatusOK, gin.H{"status": "ok", "plane": "sync"})
	})
	r.GET("/api/v1/sync/snapshot", syncAuth, func(c *gin.Context) {
		snap := svc.cached.Load()
		if snap == nil {
			if err := svc.LoadActiveCache(c.Request.Context()); err != nil {
				httpx.WriteError(c, err)
				return
			}
			snap = svc.cached.Load()
		}
		if snap == nil {
			c.Status(http.StatusNotModified)
			return
		}

		reqHash := strings.TrimSpace(c.GetHeader(HeaderConfigHash))
		if reqHash == "" {
			reqHash = parseIfNoneMatch(c.GetHeader("If-None-Match"))
		}

		c.Header("ETag", `"`+snap.ConfigHash+`"`)
		c.Header(HeaderConfigHash, snap.ConfigHash)
		c.Header(HeaderRevision, strconv.FormatUint(snap.Revision, 10))
		c.Header("Vary", "Accept-Encoding")
		c.Header("Cache-Control", "no-store")

		if reqHash != "" && strings.EqualFold(reqHash, snap.ConfigHash) {
			c.Status(http.StatusNotModified)
			return
		}

		ae := strings.ToLower(c.GetHeader("Accept-Encoding"))
		if strings.Contains(ae, "zstd") && len(snap.ZstdPayload) > 0 {
			c.Header("Content-Encoding", "zstd")
			c.Data(http.StatusOK, "application/json", snap.ZstdPayload)
			return
		}
		if strings.Contains(ae, "gzip") && len(snap.GzipPayload) > 0 {
			c.Header("Content-Encoding", "gzip")
			c.Data(http.StatusOK, "application/json", snap.GzipPayload)
			return
		}
		c.Data(http.StatusOK, "application/json", snap.BundleJSON)
	})
}

func RegisterAdminRoutes(v1 *gin.RouterGroup, svc *Service, mw middleware.Set) {
	v1.GET("/sync/status", mw.Admin, mw.Perm("release:read"), func(c *gin.Context) {
		active, err := svc.GetActiveRelease(c.Request.Context())
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		hasUnpublished := false
		var validationErr string
		draft, derr := svc.ReadWorkingDraft(c.Request.Context())
		if derr == nil {
			rev := uint64(1)
			if active != nil {
				rev = active.Revision
			}
			compiled, cerr := Compile(draft, rev)
			if cerr != nil {
				validationErr = cerr.Error()
				hasUnpublished = true
			} else if active == nil {
				hasUnpublished = len(draft.Listeners)+len(draft.Upstreams)+len(draft.Routes)+len(draft.Plugins)+len(draft.TLS)+len(draft.ETPs) > 0
			} else {
				hasUnpublished = !bytes.Equal(compiled.DomainsJSON, active.DomainsJSON)
			}
		}
		c.JSON(http.StatusOK, gin.H{
			"active_release":          active,
			"has_unpublished_changes": hasUnpublished,
			"draft_validation_error":  validationErr,
		})
	})

	v1.POST("/sync/validate", mw.Admin, mw.Perm("config:read"), func(c *gin.Context) {
		compiled, err := svc.ValidateDryRun(c.Request.Context())
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.JSON(http.StatusOK, gin.H{
			"valid":        true,
			"config_hash":  compiled.ConfigHash,
			"content_hash": compiled.ContentHash,
			"summary":      compiled.Summary,
		})
	})

	rels := v1.Group("/releases", mw.Admin)
	rels.GET("", mw.Perm("release:read"), func(c *gin.Context) {
		limit := 50
		if raw := strings.TrimSpace(c.Query("limit")); raw != "" {
			if n, err := strconv.Atoi(raw); err == nil {
				limit = n
			}
		}
		items, err := svc.ListReleases(c.Request.Context(), limit)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.JSON(http.StatusOK, gin.H{"items": items, "total": len(items)})
	})
	rels.GET("/:revision", mw.Perm("release:read"), func(c *gin.Context) {
		rev, err := strconv.ParseUint(c.Param("revision"), 10, 64)
		if err != nil {
			httpx.WriteError(c, httpx.Validation("invalid_revision", "revision must be a positive integer"))
			return
		}
		rel, err := svc.GetRelease(c.Request.Context(), rev)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.JSON(http.StatusOK, rel)
	})
	rels.POST("/:revision/rollback", mw.Perm("release:rollback"), mw.Audit, func(c *gin.Context) {
		rev, err := strconv.ParseUint(c.Param("revision"), 10, 64)
		if err != nil {
			httpx.WriteError(c, httpx.Validation("invalid_revision", "revision must be a positive integer"))
			return
		}
		actor := auth.ActorFromContext(c)
		rel, err := svc.RollbackToRevision(c.Request.Context(), rev, actor.Username)
		if err != nil {
			httpx.WriteError(c, err)
			return
		}
		c.JSON(http.StatusCreated, rel)
	})
}

func parseIfNoneMatch(raw string) string {
	raw = strings.TrimSpace(raw)
	if raw == "" {
		return ""
	}
	raw = strings.TrimPrefix(raw, "W/")
	raw = strings.TrimPrefix(raw, "w/")
	return strings.Trim(strings.TrimSpace(raw), `"`)
}
