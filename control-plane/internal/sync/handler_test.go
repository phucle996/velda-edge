package sync

import (
	"compress/gzip"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"testing"

	"github.com/gin-gonic/gin"
	"github.com/klauspost/compress/zstd"
	"github.com/phucle/velda-edge/control-plane/internal/listener"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	"github.com/phucle/velda-edge/control-plane/internal/route"
	"github.com/phucle/velda-edge/control-plane/internal/upstream"
	"github.com/phucle/velda-edge/control-plane/internal/user"
	"github.com/phucle/velda-edge/control-plane/internal/user/auth"
)

func TestSyncSnapshotHandlerContract(t *testing.T) {
	gin.SetMode(gin.TestMode)

	prefix := "/v1/"
	compiled, err := Compile(WorkingDraft{
		Listeners: []listener.Listener{{
			ID:                  "http-8080",
			Address:             "0.0.0.0:8080",
			TransportProtocol:   "tcp",
			ApplicationProtocol: "http",
			Streaming:           []string{},
			ProtocolConfig:      json.RawMessage(`{}`),
			Enabled:             true,
		}},
		Upstreams: []upstream.Upstream{{
			ID:                  "api-up",
			Mode:                "endpoints",
			TransportProtocol:   "tcp",
			ApplicationProtocol: "http1",
			Streaming:           []string{},
			Endpoints:           []upstream.Endpoint{{Address: "127.0.0.1:9000", Weight: 1}},
			LoadBalancer:        json.RawMessage(`{"algorithm":"round_robin"}`),
			Timeouts:            json.RawMessage(`{"connect_ms":1000}`),
			Enabled:             true,
		}},
		Routes: []route.Route{{
			ID:         "r1",
			Kind:       "l7",
			ListenerID: "http-8080",
			UpstreamID: "api-up",
			Match:      route.MatchRule{PathPrefix: &prefix},
			Timeouts:   json.RawMessage(`{}`),
			Enabled:    true,
		}},
	}, 7)
	if err != nil {
		t.Fatalf("Compile: %v", err)
	}

	svc := &Service{}
	svc.cached.Store(&cachedSnapshot{
		Revision:    compiled.Revision,
		ConfigHash:  compiled.ConfigHash,
		BundleJSON:  compiled.BundleJSON,
		ZstdPayload: compiled.ZstdPayload,
		GzipPayload: compiled.GzipPayload,
	})

	store, err := db.Open(context.Background(), "", ":memory:")
	if err != nil {
		t.Fatalf("db.Open: %v", err)
	}
	t.Cleanup(store.Close)
	secrets := secretbox.New("test-sync-handler-secret-key")
	authRepo := auth.NewRepository(store, secrets)
	authSvc := auth.NewService(authRepo, auth.Options{Secrets: secrets, DisableLoginRateLimit: true})
	if err := authSvc.Bootstrap(context.Background(), "admin", "admin-pass-123"); err != nil {
		t.Fatalf("auth bootstrap: %v", err)
	}
	const testAPIKey = "vld_ak_test_sync_0001"
	const testAPISecret = "vld_sk_secret_sync_token"
	sum := sha256.Sum256([]byte(testAPISecret))
	if _, err := authRepo.CreateAPIToken(context.Background(), "tok-sync-1", "edge-sync", testAPIKey, hex.EncodeToString(sum[:]), 1, []string{"releases:sync"}, "admin", nil); err != nil {
		t.Fatalf("create sync api token: %v", err)
	}
	r := gin.New()
	RegisterSyncRoutes(r, svc, authSvc.SyncMiddleware())

	w := httptest.NewRecorder()
	req := httptest.NewRequest(http.MethodGet, "/api/v1/sync/snapshot", nil)
	r.ServeHTTP(w, req)
	if w.Code != http.StatusUnauthorized {
		t.Fatalf("expected 401 without token, got %d", w.Code)
	}

	w = httptest.NewRecorder()
	req = httptest.NewRequest(http.MethodGet, "/api/v1/sync/snapshot", nil)
	req.Header.Set(user.HeaderAPIKey, testAPIKey)
	req.Header.Set(user.HeaderAPISecret, testAPISecret)
	req.Header.Set("Accept-Encoding", "zstd, gzip")
	r.ServeHTTP(w, req)
	if w.Code != http.StatusOK {
		t.Fatalf("expected 200, got %d", w.Code)
	}
	if w.Header().Get("Content-Encoding") != "zstd" {
		t.Fatalf("expected zstd encoding, got %q", w.Header().Get("Content-Encoding"))
	}
	if w.Header().Get(HeaderConfigHash) != compiled.ConfigHash {
		t.Fatalf("hash header mismatch: %q != %q", w.Header().Get(HeaderConfigHash), compiled.ConfigHash)
	}
	if w.Header().Get(HeaderRevision) != "7" {
		t.Fatalf("expected rev 7, got %q", w.Header().Get(HeaderRevision))
	}

	dec, err := zstd.NewReader(nil)
	if err != nil {
		t.Fatalf("zstd reader: %v", err)
	}
	plain, err := dec.DecodeAll(w.Body.Bytes(), nil)
	dec.Close()
	if err != nil {
		t.Fatalf("zstd decode: %v", err)
	}
	var env SnapshotEnvelope
	if err := json.Unmarshal(plain, &env); err != nil {
		t.Fatalf("unmarshal envelope: %v", err)
	}
	if env.SchemaVersion != 1 || env.Revision != 7 {
		t.Fatalf("unexpected envelope header: schema_version=%d revision=%d", env.SchemaVersion, env.Revision)
	}
	if _, ok := env.Domains["listeners"]; !ok {
		t.Fatalf("missing listeners domain in envelope")
	}

	w = httptest.NewRecorder()
	req = httptest.NewRequest(http.MethodGet, "/api/v1/sync/snapshot", nil)
	req.Header.Set(user.HeaderAPIKey, testAPIKey)
	req.Header.Set(user.HeaderAPISecret, testAPISecret)
	req.Header.Set(HeaderConfigHash, compiled.ConfigHash)
	r.ServeHTTP(w, req)
	if w.Code != http.StatusNotModified {
		t.Fatalf("expected 304, got %d", w.Code)
	}

	w = httptest.NewRecorder()
	req = httptest.NewRequest(http.MethodGet, "/api/v1/sync/snapshot", nil)
	req.Header.Set(user.HeaderAPIKey, testAPIKey)
	req.Header.Set(user.HeaderAPISecret, testAPISecret)
	req.Header.Set("Accept-Encoding", "gzip")
	r.ServeHTTP(w, req)
	if w.Code != http.StatusOK || w.Header().Get("Content-Encoding") != "gzip" {
		t.Fatalf("expected 200 gzip, got %d %q", w.Code, w.Header().Get("Content-Encoding"))
	}
	gz, err := gzip.NewReader(w.Body)
	if err != nil {
		t.Fatalf("gzip reader: %v", err)
	}
	gzPlain, err := io.ReadAll(gz)
	_ = gz.Close()
	if err != nil || len(gzPlain) != len(compiled.BundleJSON) {
		t.Fatalf("gzip decode mismatch: len=%d want=%d err=%v", len(gzPlain), len(compiled.BundleJSON), err)
	}
}
