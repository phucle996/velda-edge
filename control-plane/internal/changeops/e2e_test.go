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
	"github.com/phucle/velda-edge/control-plane/internal/changeops"
	"github.com/phucle/velda-edge/control-plane/internal/configops"
	"github.com/phucle/velda-edge/control-plane/internal/etp"
	"github.com/phucle/velda-edge/control-plane/internal/listener"
	"github.com/phucle/velda-edge/control-plane/internal/obs"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	"github.com/phucle/velda-edge/control-plane/internal/plugin"
	"github.com/phucle/velda-edge/control-plane/internal/route"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
	tlspkg "github.com/phucle/velda-edge/control-plane/internal/tls"
	"github.com/phucle/velda-edge/control-plane/internal/upstream"
	"github.com/phucle/velda-edge/control-plane/internal/user"
	"github.com/phucle/velda-edge/control-plane/internal/user/account"
	"github.com/phucle/velda-edge/control-plane/internal/user/auth"
	"github.com/phucle/velda-edge/control-plane/internal/user/rbac"
)

func TestSQLiteFullControlPlaneLifecycle(t *testing.T) {
	gin.SetMode(gin.TestMode)
	ctx := context.Background()

	store, err := db.Open(ctx, "", ":memory:")
	if err != nil {
		t.Fatalf("db.Open sqlite :memory:: %v", err)
	}
	defer store.Close()

	secrets := secretbox.New("velda-e2e-test-secret-key")
	authRepo := auth.NewRepository(store, secrets)
	authSvc := auth.NewService(authRepo, auth.Options{
		SessionTTL:            time.Hour,
		Secrets:               secrets,
		DisableLoginRateLimit: true,
	})
	if err := authSvc.Bootstrap(ctx, "admin", "supersecret123"); err != nil {
		t.Fatalf("auth bootstrap: %v", err)
	}

	auditRepo := audit.NewRepository(store)
	t.Cleanup(auditRepo.Close)
	lsnRepo := listener.NewRepository(store)
	upsRepo := upstream.NewRepository(store)
	tlsRepo := tlspkg.NewRepository(store)
	etpRepo := etp.NewRepository(store)
	plgRepo := plugin.NewRepository(store)
	rtRepo := route.NewRepository(store)

	syncSvc := syncbranch.NewService(store, lsnRepo, upsRepo, tlsRepo, etpRepo, plgRepo, rtRepo)
	syncSvc.SetSecrets(secrets)
	cfgSvc := configops.NewService(store, syncSvc)
	cfgSvc.SetSecrets(secrets)
	chgSvc := changeops.NewService(store, syncSvc, cfgSvc)
	chgSvc.SetSecrets(secrets)
	cfgSvc.SetImportStager(chgSvc.StageImportCommit)
	obsSvc := obs.NewService(store, secrets)

	mw := middleware.Set{
		Admin: authSvc.AdminMiddleware(),
		Sync:  authSvc.SyncMiddleware(),
		Perm:  authSvc.RequirePermissions,
	}

	adminR := gin.New()
	adminR.Use(middleware.AccessLog(middleware.PlaneConsole, func(ctx context.Context, e middleware.AuditEvent) {
		auditRepo.Insert(ctx, audit.Entry{
			RequestID:  e.RequestID,
			ActorID:    e.ActorID,
			ActorName:  e.ActorName,
			Method:     e.Method,
			Path:       e.Path,
			StatusCode: e.StatusCode,
			RemoteIP:   e.RemoteIP,
			DurationUs: e.DurationUs,
			DurationMs: e.DurationMs,
		})
	}))
	v1 := adminR.Group("/api/v1")
	auth.RegisterRoutes(v1, authSvc, mw)
	rbac.RegisterRoutes(v1, rbac.NewService(rbac.NewRepository(store, secrets), secrets, authSvc), mw, authSvc.RequireAnyPermission)
	account.RegisterRoutes(v1, account.NewService(account.NewRepository(store, secrets), secrets, authSvc), mw)
	audit.RegisterRoutes(v1, auditRepo, mw)
	changeops.RegisterResourceRoutes(v1, chgSvc, mw)
	syncbranch.RegisterAdminRoutes(v1, syncSvc, mw)
	configops.RegisterRoutes(v1, cfgSvc, mw)
	changeops.RegisterRoutes(v1, chgSvc, mw)
	obs.RegisterRoutes(v1, obsSvc, mw)

	syncR := gin.New()
	syncR.Use(middleware.AccessLog(middleware.PlaneSync, nil))
	syncbranch.RegisterSyncRoutes(syncR, syncSvc, mw.Sync)

	loginBody, _ := json.Marshal(map[string]string{"username": "admin", "password": "supersecret123"})
	loginReq := httptest.NewRequest(http.MethodPost, "/api/v1/auth/login", bytes.NewReader(loginBody))
	loginReq.Header.Set("Content-Type", "application/json")
	loginW := httptest.NewRecorder()
	adminR.ServeHTTP(loginW, loginReq)
	if loginW.Code != http.StatusOK {
		t.Fatalf("admin login: %d %s", loginW.Code, loginW.Body.String())
	}
	tokBody, _ := json.Marshal(map[string]any{"name": "e2e-admin", "permissions": user.AllPermissions})
	tokReq := httptest.NewRequest(http.MethodPost, "/api/v1/auth/tokens", bytes.NewReader(tokBody))
	tokReq.Header.Set("Content-Type", "application/json")
	for _, c := range loginW.Result().Cookies() {
		tokReq.AddCookie(c)
	}
	tokW := httptest.NewRecorder()
	adminR.ServeHTTP(tokW, tokReq)
	if tokW.Code != http.StatusCreated {
		t.Fatalf("create e2e admin api token: %d %s", tokW.Code, tokW.Body.String())
	}
	var tokResp struct {
		APIKey    string `json:"api_key"`
		APISecret string `json:"api_secret"`
	}
	_ = json.Unmarshal(tokW.Body.Bytes(), &tokResp)

	doAdmin := func(method, path string, body any) *httptest.ResponseRecorder {
		var rdr *bytes.Reader
		if body != nil {
			b, _ := json.Marshal(body)
			rdr = bytes.NewReader(b)
		} else {
			rdr = bytes.NewReader(nil)
		}
		req := httptest.NewRequest(method, path, rdr)
		req.Header.Set(user.HeaderAPIKey, tokResp.APIKey)
		req.Header.Set(user.HeaderAPISecret, tokResp.APISecret)
		if body != nil {
			req.Header.Set("Content-Type", "application/json")
		}
		w := httptest.NewRecorder()
		adminR.ServeHTTP(w, req)
		return w
	}

	if w := doAdmin(http.MethodPost, "/api/v1/listeners", map[string]any{
		"id":                   "incomplete-lsn",
		"address":              "0.0.0.0:8080",
		"transport_protocol":   "tcp",
		"application_protocol": "http",
		"protocol_config":      map[string]any{},
	}); w.Code != http.StatusBadRequest {
		t.Fatalf("expected 400 for incomplete listener, got %d %s", w.Code, w.Body.String())
	}
	if w := doAdmin(http.MethodPost, "/api/v1/upstreams", map[string]any{
		"id":                   "incomplete-ups",
		"mode":                 "endpoints",
		"transport_protocol":   "tcp",
		"application_protocol": "http1",
		"endpoints":            []map[string]any{{"address": "127.0.0.1:9000", "weight": 1}},
		"load_balancer":        map[string]any{"algorithm": "round_robin"},
		"timeouts":             map[string]any{"connect_ms": 500, "idle_ms": 30000},
	}); w.Code != http.StatusBadRequest {
		t.Fatalf("expected 400 for incomplete upstream, got %d %s", w.Code, w.Body.String())
	}

	var commitIDs []string
	wLsn := doAdmin(http.MethodPost, "/api/v1/listeners", map[string]any{
		"id":                   "http-8080",
		"address":              "0.0.0.0:8080",
		"transport_protocol":   "tcp",
		"application_protocol": "http",
		"streaming":            []string{"server"},
		"telemetry_sampling":   map[string]any{"rate": 1.0},
		"protocol_config": map[string]any{
			"http1": map[string]any{
				"max_body_size":           10485760,
				"max_header_size":         65536,
				"idle_timeout_ms":         60000,
				"max_keepalive_requests":  1000,
				"header_read_timeout_ms":  10000,
				"client_body_buffer_size": 65536,
				"initial_buffer_capacity": 8192,
				"shrink_threshold":        65536,
			},
			"http2": map[string]any{
				"max_body_size":                  10485760,
				"max_header_size":                65536,
				"idle_timeout_ms":                60000,
				"max_concurrent_streams":         256,
				"initial_connection_window_size": 1048576,
				"initial_stream_window_size":     262144,
				"max_frame_size":                 16384,
				"enable_push":                    false,
				"max_consecutive_resets":         100,
				"max_pending_control_frames":     1000,
				"max_continuation_frames":        16,
				"max_send_buffer_size":           524288,
				"max_requests_per_connection":    10000,
				"max_connection_duration_secs":   3600,
			},
		},
	})
	if wLsn.Code != http.StatusCreated {
		t.Fatalf("create listener: %d %s", wLsn.Code, wLsn.Body.String())
	}
	commitIDs = append(commitIDs, wLsn.Header().Get("X-Velda-Commit-ID"))

	wUps := doAdmin(http.MethodPost, "/api/v1/upstreams", map[string]any{
		"id":                   "api-v1",
		"mode":                 "endpoints",
		"transport_protocol":   "tcp",
		"application_protocol": "http1",
		"endpoints":            []map[string]any{{"address": "127.0.0.1:9000", "weight": 100}},
		"load_balancer":        map[string]any{"algorithm": "round_robin"},
		"timeouts":             map[string]any{"connect_ms": 500, "idle_ms": 30000, "request_ms": 15000},
		"pool": map[string]any{
			"concurrency_shards":     16,
			"max_idle_per_key":       64,
			"max_concurrent_streams": 256,
			"idle_timeout_ms":        60000,
			"max_lifetime_ms":        300000,
		},
		"buffer": map[string]any{
			"proxy_buffering":         true,
			"proxy_buffer_size":       16384,
			"client_body_buffer_size": 65536,
			"max_body_size":           10485760,
			"proxy_buffers_count":     8,
			"proxy_buffers_size":      16384,
		},
		"health_check": map[string]any{
			"passive": map[string]any{
				"enabled":                  true,
				"max_consecutive_failures": 3,
				"cooldown_ms":              10000,
			},
			"active": map[string]any{
				"enabled":             false,
				"interval_ms":         5000,
				"timeout_ms":          2000,
				"unhealthy_threshold": 3,
				"healthy_threshold":   2,
				"check_type":          "http",
				"path":                "/healthz",
				"expected_statuses":   []int{200},
			},
		},
	})
	if wUps.Code != http.StatusCreated {
		t.Fatalf("create upstream: %d %s", wUps.Code, wUps.Body.String())
	}
	commitIDs = append(commitIDs, wUps.Header().Get("X-Velda-Commit-ID"))

	wPlg := doAdmin(http.MethodPost, "/api/v1/plugins", map[string]any{
		"id":     "rl-main",
		"kind":   "rate_limit",
		"config": map[string]any{"rate_per_second": 500},
	})
	if wPlg.Code != http.StatusCreated {
		t.Fatalf("create plugin: %d %s", wPlg.Code, wPlg.Body.String())
	}
	commitIDs = append(commitIDs, wPlg.Header().Get("X-Velda-Commit-ID"))

	wRt := doAdmin(http.MethodPost, "/api/v1/routes", map[string]any{
		"id":          "r-api",
		"kind":        "l7",
		"listener_id": "http-8080",
		"upstream_id": "api-v1",
		"match":       map[string]any{"path_prefix": "/v1/"},
		"timeouts":    map[string]any{"downstream_idle_ms": 60000},
		"plugins":     map[string]any{"pre_upstream": []string{"rl-main"}},
	})
	if wRt.Code != http.StatusCreated {
		t.Fatalf("create route: %d %s", wRt.Code, wRt.Body.String())
	}
	commitIDs = append(commitIDs, wRt.Header().Get("X-Velda-Commit-ID"))

	wInitSyncTok := doAdmin(http.MethodPost, "/api/v1/auth/tokens", map[string]any{
		"name":        "e2e-sync-agent",
		"permissions": []string{"releases:sync"},
	})
	if wInitSyncTok.Code != http.StatusCreated {
		t.Fatalf("create sync token: %d %s", wInitSyncTok.Code, wInitSyncTok.Body.String())
	}
	var initSyncTok struct {
		APIKey    string `json:"api_key"`
		APISecret string `json:"api_secret"`
	}
	_ = json.Unmarshal(wInitSyncTok.Body.Bytes(), &initSyncTok)

	wSync := httptest.NewRecorder()
	reqSync := httptest.NewRequest(http.MethodGet, "/api/v1/sync/snapshot", nil)
	reqSync.Header.Set(user.HeaderAPIKey, initSyncTok.APIKey)
	reqSync.Header.Set(user.HeaderAPISecret, initSyncTok.APISecret)
	syncR.ServeHTTP(wSync, reqSync)
	if wSync.Code != http.StatusNotModified {
		t.Fatalf("expected 304 before PR merge, got %d", wSync.Code)
	}

	wPrev := doAdmin(http.MethodPost, "/api/v1/changes/prs/preview", map[string]any{
		"commit_ids": commitIDs,
	})
	if wPrev.Code != http.StatusOK {
		t.Fatalf("preview PR: %d %s", wPrev.Code, wPrev.Body.String())
	}

	wPR := doAdmin(http.MethodPost, "/api/v1/changes/prs", map[string]any{
		"title":      "Initial edge release",
		"kind":       "commit_bundle",
		"commit_ids": commitIDs,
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

	wSync = httptest.NewRecorder()
	reqSync = httptest.NewRequest(http.MethodGet, "/api/v1/sync/snapshot", nil)
	reqSync.Header.Set(user.HeaderAPIKey, initSyncTok.APIKey)
	reqSync.Header.Set(user.HeaderAPISecret, initSyncTok.APISecret)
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
	req304.Header.Set(user.HeaderAPIKey, initSyncTok.APIKey)
	req304.Header.Set(user.HeaderAPISecret, initSyncTok.APISecret)
	req304.Header.Set(syncbranch.HeaderConfigHash, rev1Hash)
	syncR.ServeHTTP(w304, req304)
	if w304.Code != http.StatusNotModified {
		t.Fatalf("expected 304 on matching hash, got %d", w304.Code)
	}

	wRb := doAdmin(http.MethodPost, "/api/v1/releases/1/rollback", nil)
	if wRb.Code != http.StatusCreated {
		t.Fatalf("rollback failed: %d %s", wRb.Code, wRb.Body.String())
	}
	var rbRel syncbranch.Release
	_ = json.Unmarshal(wRb.Body.Bytes(), &rbRel)
	if rbRel.Revision != 2 {
		t.Fatalf("expected rollback revision 2, got %d", rbRel.Revision)
	}

	if w := doAdmin(http.MethodGet, "/api/v1/config/export?include=listeners,upstreams,tls,etp,plugins,routes,active_release,releases", nil); w.Code != http.StatusOK {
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
	wAudit := doAdmin(http.MethodGet, "/api/v1/audit-logs?limit=20", nil)
	if wAudit.Code != http.StatusOK {
		t.Fatalf("list audit logs: %d %s", wAudit.Code, wAudit.Body.String())
	}
	var auditResp struct {
		Items []audit.Entry `json:"items"`
		Total int64         `json:"total"`
	}
	if err := json.Unmarshal(wAudit.Body.Bytes(), &auditResp); err != nil || auditResp.Total == 0 {
		t.Fatalf("expected AccessLog to record audit entries, got total=%d err=%v", auditResp.Total, err)
	}

	doWithToken := func(r *gin.Engine, apiKey, apiSecret, method, path string, body any) *httptest.ResponseRecorder {
		var rdr *bytes.Reader
		if body != nil {
			b, _ := json.Marshal(body)
			rdr = bytes.NewReader(b)
		} else {
			rdr = bytes.NewReader(nil)
		}
		req := httptest.NewRequest(method, path, rdr)
		req.Header.Set(user.HeaderAPIKey, apiKey)
		req.Header.Set(user.HeaderAPISecret, apiSecret)
		if body != nil {
			req.Header.Set("Content-Type", "application/json")
		}
		w := httptest.NewRecorder()
		r.ServeHTTP(w, req)
		return w
	}

	wSyncTok := doAdmin(http.MethodPost, "/api/v1/auth/tokens", map[string]any{
		"name":        "dp-sync-node",
		"permissions": []string{"releases:sync"},
	})
	if wSyncTok.Code != http.StatusCreated {
		t.Fatalf("issue sync token: %d %s", wSyncTok.Code, wSyncTok.Body.String())
	}
	var syncTokResp struct {
		Token     user.APIToken `json:"token"`
		APIKey    string        `json:"api_key"`
		APISecret string        `json:"api_secret"`
	}
	_ = json.Unmarshal(wSyncTok.Body.Bytes(), &syncTokResp)

	if w := doWithToken(syncR, syncTokResp.APIKey, syncTokResp.APISecret, http.MethodGet, "/api/v1/sync/snapshot", nil); w.Code != http.StatusOK && w.Code != http.StatusNotModified {
		t.Fatalf("expected sync token to pull snapshot, got %d %s", w.Code, w.Body.String())
	}
	if w := doWithToken(adminR, syncTokResp.APIKey, syncTokResp.APISecret, http.MethodPost, "/api/v1/listeners", map[string]any{"id": "x"}); w.Code != http.StatusForbidden {
		t.Fatalf("expected 403 for sync token POST /listeners, got %d %s", w.Code, w.Body.String())
	}
	if w := doAdmin(http.MethodDelete, "/api/v1/auth/tokens/"+syncTokResp.Token.ID, nil); w.Code != http.StatusNoContent {
		t.Fatalf("revoke sync token: %d", w.Code)
	}
	if w := doWithToken(syncR, syncTokResp.APIKey, syncTokResp.APISecret, http.MethodGet, "/api/v1/sync/snapshot", nil); w.Code != http.StatusUnauthorized {
		t.Fatalf("expected 401 after revoking sync token, got %d", w.Code)
	}

	wLogsTok := doAdmin(http.MethodPost, "/api/v1/auth/tokens", map[string]any{
		"name":        "logs-bot",
		"permissions": []string{"observability:logs:read"},
	})
	if wLogsTok.Code != http.StatusCreated {
		t.Fatalf("issue logs token: %d %s", wLogsTok.Code, wLogsTok.Body.String())
	}
	var logsTokResp struct {
		Token     user.APIToken `json:"token"`
		APIKey    string        `json:"api_key"`
		APISecret string        `json:"api_secret"`
	}
	_ = json.Unmarshal(wLogsTok.Body.Bytes(), &logsTokResp)

	if w := doWithToken(syncR, logsTokResp.APIKey, logsTokResp.APISecret, http.MethodGet, "/api/v1/sync/snapshot", nil); w.Code != http.StatusForbidden {
		t.Fatalf("expected 403 for logs token on sync snapshot, got %d %s", w.Code, w.Body.String())
	}
	if w := doWithToken(adminR, logsTokResp.APIKey, logsTokResp.APISecret, http.MethodGet, "/api/v1/listeners", nil); w.Code != http.StatusForbidden {
		t.Fatalf("expected 403 for logs token on listeners, got %d %s", w.Code, w.Body.String())
	}
	if w := doWithToken(adminR, logsTokResp.APIKey, logsTokResp.APISecret, http.MethodPost, "/api/v1/obs/logs/query", map[string]any{"query": "{job=\"velda\"}"}); w.Code == http.StatusUnauthorized || w.Code == http.StatusForbidden {
		t.Fatalf("expected logs token to pass RBAC on /obs/logs/query, got %d %s", w.Code, w.Body.String())
	}

	wDisc := doAdmin(http.MethodPost, "/api/v1/changes/discussions", map[string]any{
		"title":        "mTLS rollout plan",
		"body":         "Should /v1/ require client certs?",
		"labels":       []string{"security", "routing"},
		"linked_pr_id": pr.ID,
	})
	if wDisc.Code != http.StatusCreated {
		t.Fatalf("create discussion: %d %s", wDisc.Code, wDisc.Body.String())
	}
	var disc changeops.Discussion
	_ = json.Unmarshal(wDisc.Body.Bytes(), &disc)
	if disc.Status != "open" || disc.LinkedPRID == nil || *disc.LinkedPRID != pr.ID {
		t.Fatalf("unexpected discussion created: %+v", disc)
	}
	if w := doAdmin(http.MethodPost, "/api/v1/changes/discussions/"+disc.ID+"/comments", map[string]any{
		"body": "Let us phase it in per listener.",
	}); w.Code != http.StatusCreated {
		t.Fatalf("add discussion comment: %d %s", w.Code, w.Body.String())
	}
	if w := doAdmin(http.MethodPost, "/api/v1/changes/discussions/"+disc.ID+"/status", map[string]any{
		"status": "closed",
	}); w.Code != http.StatusOK {
		t.Fatalf("close discussion: %d %s", w.Code, w.Body.String())
	}
	wReopen := doAdmin(http.MethodPost, "/api/v1/changes/discussions/"+disc.ID+"/status", map[string]any{
		"status": "open",
	})
	if wReopen.Code != http.StatusOK {
		t.Fatalf("reopen discussion: %d %s", wReopen.Code, wReopen.Body.String())
	}
	wDiscDetail := doAdmin(http.MethodGet, "/api/v1/changes/discussions/"+disc.ID, nil)
	if wDiscDetail.Code != http.StatusOK {
		t.Fatalf("get discussion detail: %d %s", wDiscDetail.Code, wDiscDetail.Body.String())
	}
	var discDetail changeops.DiscussionDetail
	_ = json.Unmarshal(wDiscDetail.Body.Bytes(), &discDetail)
	if discDetail.Status != "open" || len(discDetail.Comments) != 1 {
		t.Fatalf("unexpected discussion detail: status=%q comments=%d", discDetail.Status, len(discDetail.Comments))
	}

	if w := doAdmin(http.MethodPost, "/api/v1/changes/commits", map[string]any{
		"message": "stage canary",
		"mode":    "merge",
		"payload": map[string]any{},
	}); w.Code != http.StatusCreated {
		t.Fatalf("create commit: %d %s", w.Code, w.Body.String())
	}
	if w := doAdmin(http.MethodGet, "/api/v1/config/export?include=unknown_section", nil); w.Code != http.StatusBadRequest {
		t.Fatalf("expected 400 for unknown export section, got %d %s", w.Code, w.Body.String())
	}
	wSel := doAdmin(http.MethodGet, "/api/v1/config/export?include=prs,commits,discussions", nil)
	if wSel.Code != http.StatusOK {
		t.Fatalf("selective export: %d %s", wSel.Code, wSel.Body.String())
	}
	var selMap map[string]any
	if err := json.Unmarshal(wSel.Body.Bytes(), &selMap); err != nil {
		t.Fatalf("unmarshal selective export: %v", err)
	}
	for _, want := range []string{"schema_version", "exported_at", "prs", "commits", "discussions"} {
		if _, ok := selMap[want]; !ok {
			t.Fatalf("expected key %q in selective export, got keys=%v", want, selMap)
		}
	}
	for _, omit := range []string{"listeners", "upstreams", "routes", "plugins", "etp", "tls", "active_release", "releases", "roles", "obs_connections"} {
		if _, ok := selMap[omit]; ok {
			t.Fatalf("expected key %q to be omitted from selective export", omit)
		}
	}
}
