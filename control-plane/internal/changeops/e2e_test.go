package changeops_test

import (
	"bytes"
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"testing"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/klauspost/compress/zstd"
	"github.com/phucle/velda-edge/control-plane/internal/audit"
	"github.com/phucle/velda-edge/control-plane/internal/auth"
	"github.com/phucle/velda-edge/control-plane/internal/changeops"
	"github.com/phucle/velda-edge/control-plane/internal/configops"
	"github.com/phucle/velda-edge/control-plane/internal/etp"
	"github.com/phucle/velda-edge/control-plane/internal/listener"
	"github.com/phucle/velda-edge/control-plane/internal/obs"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
	"github.com/phucle/velda-edge/control-plane/internal/plugin"
	"github.com/phucle/velda-edge/control-plane/internal/route"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
	tlspkg "github.com/phucle/velda-edge/control-plane/internal/tls"
	"github.com/phucle/velda-edge/control-plane/internal/upstream"
)

func TestSQLiteFullControlPlaneLifecycle(t *testing.T) {
	gin.SetMode(gin.TestMode)
	ctx := context.Background()

	store, err := db.Open(ctx, "", ":memory:")
	if err != nil {
		t.Fatalf("db.Open sqlite :memory:: %v", err)
	}
	defer store.Close()

	authRepo := auth.NewRepository(store)
	authSvc := auth.NewService(authRepo, auth.Options{
		SessionTTL: time.Hour,
		AdminToken: "admin-secret",
		SyncToken:  "sync-secret",
	})
	if err := authSvc.Bootstrap(ctx, "admin", "supersecret123"); err != nil {
		t.Fatalf("auth bootstrap: %v", err)
	}

	auditRepo := audit.NewRepository(store)
	lsnRepo := listener.NewRepository(store)
	upsRepo := upstream.NewRepository(store)
	tlsRepo := tlspkg.NewRepository(store)
	etpRepo := etp.NewRepository(store)
	plgRepo := plugin.NewRepository(store)
	rtRepo := route.NewRepository(store)

	syncSvc := syncbranch.NewService(store, lsnRepo, upsRepo, tlsRepo, etpRepo, plgRepo, rtRepo)
	cfgSvc := configops.NewService(store, syncSvc, lsnRepo, upsRepo, tlsRepo, etpRepo, plgRepo, rtRepo)
	chgSvc := changeops.NewService(store, syncSvc, cfgSvc)
	obsSvc := obs.NewService(store)

	mw := middleware.Set{
		Admin:          authSvc.AdminMiddleware(),
		Sync:           authSvc.SyncMiddleware(),
		Audit:          audit.Middleware(auditRepo),
		LoginRateLimit: middleware.Noop,
		Perm:           authSvc.RequirePermissions,
	}

	adminR := gin.New()
	v1 := adminR.Group("/api/v1")
	auth.RegisterRoutes(v1, authSvc, mw)
	audit.RegisterRoutes(v1, auditRepo, mw)
	listener.RegisterRoutes(v1, lsnRepo, mw)
	upstream.RegisterRoutes(v1, upsRepo, mw)
	route.RegisterRoutes(v1, rtRepo, mw)
	plugin.RegisterRoutes(v1, plgRepo, mw)
	tlspkg.RegisterRoutes(v1, tlsRepo, mw)
	etp.RegisterRoutes(v1, etpRepo, mw)
	syncbranch.RegisterAdminRoutes(v1, syncSvc, mw)
	configops.RegisterRoutes(v1, cfgSvc, mw)
	changeops.RegisterRoutes(v1, chgSvc, mw)
	obs.RegisterRoutes(v1, obsSvc, mw)

	syncR := gin.New()
	syncbranch.RegisterSyncRoutes(syncR, syncSvc, mw.Sync)

	doAdmin := func(method, path string, body any) *httptest.ResponseRecorder {
		var rdr *bytes.Reader
		if body != nil {
			b, _ := json.Marshal(body)
			rdr = bytes.NewReader(b)
		} else {
			rdr = bytes.NewReader(nil)
		}
		req := httptest.NewRequest(method, path, rdr)
		req.Header.Set("Authorization", "Bearer admin-secret")
		if body != nil {
			req.Header.Set("Content-Type", "application/json")
		}
		w := httptest.NewRecorder()
		adminR.ServeHTTP(w, req)
		return w
	}

	// 1. Seed Working Draft across listener, upstream, plugin, route.
	if w := doAdmin(http.MethodPost, "/api/v1/listeners", map[string]any{
		"id":                   "http-8080",
		"address":              "0.0.0.0:8080",
		"transport_protocol":   "tcp",
		"application_protocol": "http",
		"streaming":            []string{"server"},
	}); w.Code != http.StatusCreated {
		t.Fatalf("create listener: %d %s", w.Code, w.Body.String())
	}

	if w := doAdmin(http.MethodPost, "/api/v1/upstreams", map[string]any{
		"id":                   "api-v1",
		"mode":                 "endpoints",
		"transport_protocol":   "tcp",
		"application_protocol": "http1",
		"endpoints":            []map[string]any{{"address": "127.0.0.1:9000", "weight": 1}},
		"load_balancer":        map[string]any{"algorithm": "round_robin"},
		"timeouts":             map[string]any{"connect_ms": 500, "idle_ms": 30000},
	}); w.Code != http.StatusCreated {
		t.Fatalf("create upstream: %d %s", w.Code, w.Body.String())
	}

	if w := doAdmin(http.MethodPost, "/api/v1/plugins", map[string]any{
		"id":     "rl-main",
		"kind":   "rate_limit",
		"config": map[string]any{"rate_per_second": 500},
	}); w.Code != http.StatusCreated {
		t.Fatalf("create plugin: %d %s", w.Code, w.Body.String())
	}

	if w := doAdmin(http.MethodPost, "/api/v1/routes", map[string]any{
		"id":          "r-api",
		"kind":        "l7",
		"listener_id": "http-8080",
		"upstream_id": "api-v1",
		"match":       map[string]any{"path_prefix": "/v1/"},
		"plugins":     map[string]any{"pre_upstream": []string{"rl-main"}},
	}); w.Code != http.StatusCreated {
		t.Fatalf("create route: %d %s", w.Code, w.Body.String())
	}

	// 2. Verify NO auto-release: Sync port still returns 304 (no published release).
	wSync := httptest.NewRecorder()
	reqSync := httptest.NewRequest(http.MethodGet, "/api/v1/sync/snapshot", nil)
	reqSync.Header.Set("Authorization", "Bearer sync-secret")
	syncR.ServeHTTP(wSync, reqSync)
	if wSync.Code != http.StatusNotModified {
		t.Fatalf("expected 304 before PR merge, got %d", wSync.Code)
	}

	// 3. Open PR -> Approve -> Merge (publishes rev #1).
	wPR := doAdmin(http.MethodPost, "/api/v1/changes/prs", map[string]any{
		"title": "Initial edge release",
		"kind":  "draft_release",
	})
	if wPR.Code != http.StatusCreated {
		t.Fatalf("create PR: %d %s", wPR.Code, wPR.Body.String())
	}
	var pr changeops.ChangeRequest
	_ = json.Unmarshal(wPR.Body.Bytes(), &pr)

	if w := doAdmin(http.MethodPost, "/api/v1/changes/prs/"+pr.ID+"/approve", map[string]any{"comment": "LGTM"}); w.Code != http.StatusOK {
		t.Fatalf("approve PR: %d %s", w.Code, w.Body.String())
	}
	if w := doAdmin(http.MethodPost, "/api/v1/changes/prs/"+pr.ID+"/merge", nil); w.Code != http.StatusOK {
		t.Fatalf("merge PR: %d %s", w.Code, w.Body.String())
	}

	// 4. Sync port now serves rev #1 compressed with zstd, then 304 on matching hash.
	wSync = httptest.NewRecorder()
	reqSync = httptest.NewRequest(http.MethodGet, "/api/v1/sync/snapshot", nil)
	reqSync.Header.Set("Authorization", "Bearer sync-secret")
	reqSync.Header.Set("Accept-Encoding", "zstd, gzip")
	syncR.ServeHTTP(wSync, reqSync)
	if wSync.Code != http.StatusOK || wSync.Header().Get("Content-Encoding") != "zstd" || wSync.Header().Get(syncbranch.HeaderRevision) != "1" {
		t.Fatalf("unexpected sync response: code=%d enc=%q rev=%q", wSync.Code, wSync.Header().Get("Content-Encoding"), wSync.Header().Get(syncbranch.HeaderRevision))
	}
	rev1Hash := wSync.Header().Get(syncbranch.HeaderConfigHash)
	dec, _ := zstd.NewReader(nil)
	plain, err := dec.DecodeAll(wSync.Body.Bytes(), nil)
	dec.Close()
	if err != nil || !bytes.Contains(plain, []byte(`"http-8080"`)) {
		t.Fatalf("decoded zstd snapshot invalid: err=%v", err)
	}

	w304 := httptest.NewRecorder()
	req304 := httptest.NewRequest(http.MethodGet, "/api/v1/sync/snapshot", nil)
	req304.Header.Set("Authorization", "Bearer sync-secret")
	req304.Header.Set(syncbranch.HeaderConfigHash, rev1Hash)
	syncR.ServeHTTP(w304, req304)
	if w304.Code != http.StatusNotModified {
		t.Fatalf("expected 304 on matching hash, got %d", w304.Code)
	}

	// 5. Rollback to rev #1 creates monotonic rev #2.
	wRb := doAdmin(http.MethodPost, "/api/v1/releases/1/rollback", nil)
	if wRb.Code != http.StatusCreated {
		t.Fatalf("rollback failed: %d %s", wRb.Code, wRb.Body.String())
	}
	var rbRel syncbranch.Release
	_ = json.Unmarshal(wRb.Body.Bytes(), &rbRel)
	if rbRel.Revision != 2 {
		t.Fatalf("expected rollback revision 2, got %d", rbRel.Revision)
	}

	// 6. Export, Obs connection, and Audit trail work on SQLite.
	if w := doAdmin(http.MethodGet, "/api/v1/config/export?include_releases=true", nil); w.Code != http.StatusOK {
		t.Fatalf("config export: %d %s", w.Code, w.Body.String())
	}
	if w := doAdmin(http.MethodPost, "/api/v1/obs/connections", map[string]any{
		"name":     "Prom Local",
		"signal":   "metrics",
		"provider": "prometheus",
		"endpoint": "http://127.0.0.1:9090",
	}); w.Code != http.StatusCreated {
		t.Fatalf("create obs conn: %d %s", w.Code, w.Body.String())
	}
	if w := doAdmin(http.MethodGet, "/api/v1/audit-logs?limit=20", nil); w.Code != http.StatusOK {
		t.Fatalf("list audit logs: %d %s", w.Code, w.Body.String())
	}
}
