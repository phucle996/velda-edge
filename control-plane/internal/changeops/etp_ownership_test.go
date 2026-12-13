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
	"github.com/phucle/velda-edge/control-plane/internal/changeops"
	"github.com/phucle/velda-edge/control-plane/internal/configops"
	"github.com/phucle/velda-edge/control-plane/internal/etp"
	"github.com/phucle/velda-edge/control-plane/internal/listener"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	"github.com/phucle/velda-edge/control-plane/internal/plugin"
	"github.com/phucle/velda-edge/control-plane/internal/route"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
	tlspkg "github.com/phucle/velda-edge/control-plane/internal/tls"
	"github.com/phucle/velda-edge/control-plane/internal/upstream"
	"github.com/phucle/velda-edge/control-plane/internal/user"
	"github.com/phucle/velda-edge/control-plane/internal/user/auth"
	"github.com/phucle/velda-edge/control-plane/internal/user/rbac"
)

func TestETPOwnershipAndHierarchy(t *testing.T) {
	gin.SetMode(gin.TestMode)
	ctx := context.Background()

	store, err := db.Open(ctx, "", ":memory:")
	if err != nil {
		t.Fatalf("db.Open: %v", err)
	}
	defer store.Close()

	secrets := secretbox.New("velda-etp-ownership-test-key-32b")
	authRepo := auth.NewRepository(store, secrets)
	authSvc := auth.NewService(authRepo, auth.Options{
		SessionTTL:            time.Hour,
		DisableLoginRateLimit: true,
	})
	if err := authSvc.Bootstrap(ctx, "admin", "admin-pass-123"); err != nil {
		t.Fatalf("bootstrap: %v", err)
	}
	rbacSvc := rbac.NewService(rbac.NewRepository(store, secrets), authSvc)

	syncSvc := syncbranch.NewService(
		store,
		secrets,
		nil,
		listener.NewRepository(store),
		upstream.NewRepository(store),
		tlspkg.NewRepository(store),
		etp.NewRepository(store),
		plugin.NewRepository(store),
		route.NewRepository(store),
	)
	cfgSvc := configops.NewService(store, secrets, nil, syncSvc)
	chgSvc := changeops.NewService(store, secrets, nil, syncSvc, cfgSvc, rbacSvc)
	cfgSvc.SetImportStager(chgSvc.StageImportCommit)

	mw := middleware.Set{
		Admin: authSvc.AdminMiddleware(),
		Sync:  authSvc.SyncMiddleware(),
		Perm:  authSvc.RequirePermissions,
	}
	r := gin.New()
	v1 := r.Group("/api/v1")
	auth.RegisterRoutes(v1, authSvc, mw)
	rbac.RegisterRoutes(v1, rbacSvc, mw, authSvc.RequireAnyPermission)
	changeops.RegisterResourceRoutes(v1, chgSvc, mw)
	changeops.RegisterRoutes(v1, chgSvc, mw)
	configops.RegisterRoutes(v1, cfgSvc, mw)

	doReq := func(method, path string, body any, cookies []*http.Cookie, hdr map[string]string) *httptest.ResponseRecorder {
		var rdr *bytes.Reader
		if body != nil {
			b, _ := json.Marshal(body)
			rdr = bytes.NewReader(b)
		} else {
			rdr = bytes.NewReader(nil)
		}
		req := httptest.NewRequest(method, path, rdr)
		if body != nil {
			req.Header.Set("Content-Type", "application/json")
		}
		for _, ck := range cookies {
			req.AddCookie(ck)
		}
		for k, v := range hdr {
			req.Header.Set(k, v)
		}
		w := httptest.NewRecorder()
		r.ServeHTTP(w, req)
		return w
	}
	login := func(username, password string) []*http.Cookie {
		w := doReq(http.MethodPost, "/api/v1/auth/login", map[string]string{
			"username": username,
			"password": password,
		}, nil, nil)
		if w.Code != http.StatusOK {
			t.Fatalf("login %s: %d %s", username, w.Code, w.Body.String())
		}
		return w.Result().Cookies()
	}

	rootCookies := login("admin", "admin-pass-123")
	teamPerms := []string{
		"users:read", "users:create", "users:update", "users:delete",
		"roles:read", "roles:create", "roles:assign",
		"tokens:create", "etp:read", "etp:write",
		"containers:read", "containers:write", "routes:read", "routes:write",
		"plugins:read", "plugins:write", "config:export",
		"changes:read", "changes:commit", "changes:pr:create", "changes:pr:review", "changes:pr:merge",
	}

	mustRole := func(name string, ck []*http.Cookie) {
		if w := doReq(http.MethodPost, "/api/v1/roles", map[string]any{"name": name, "permissions": teamPerms}, ck, nil); w.Code != http.StatusCreated {
			t.Fatalf("create role %s: %d %s", name, w.Code, w.Body.String())
		}
	}
	mustUser := func(username, role string, ck []*http.Cookie) user.User {
		w := doReq(http.MethodPost, "/api/v1/users", map[string]any{
			"username": username,
			"password": "Password123!",
			"role":     role,
		}, ck, nil)
		if w.Code != http.StatusCreated {
			t.Fatalf("create user %s: %d %s", username, w.Code, w.Body.String())
		}
		var u user.User
		_ = json.Unmarshal(w.Body.Bytes(), &u)
		return u
	}

	// Hierarchy: admin(L0) -> lead(L1) -> alice(L2), bob(L2) -> junior(L3).
	mustRole("lead-role", rootCookies)
	lead := mustUser("lead", "lead-role", rootCookies)
	leadCookies := login("lead", "Password123!")

	mustRole("dev-role", leadCookies)
	alice := mustUser("alice", "dev-role", leadCookies)
	bob := mustUser("bob", "dev-role", leadCookies)
	aliceCookies := login("alice", "Password123!")
	bobCookies := login("bob", "Password123!")

	mustRole("junior-role", aliceCookies)
	_ = mustUser("junior", "junior-role", aliceCookies)
	juniorCookies := login("junior", "Password123!")

	// Alice mints an L3 API key.
	wTok := doReq(http.MethodPost, "/api/v1/auth/tokens", map[string]any{
		"name":        "alice-ci",
		"permissions": []string{"etp:read", "etp:write", "changes:commit", "routes:write"},
	}, aliceCookies, nil)
	if wTok.Code != http.StatusCreated {
		t.Fatalf("mint alice token: %d %s", wTok.Code, wTok.Body.String())
	}
	var aliceTok struct {
		APIKey    string `json:"api_key"`
		APISecret string `json:"api_secret"`
	}
	_ = json.Unmarshal(wTok.Body.Bytes(), &aliceTok)
	aliceTokHdr := map[string]string{user.HeaderAPIKey: aliceTok.APIKey, user.HeaderAPISecret: aliceTok.APISecret}

	// Alice creates pg-alice; response must show connection_secret ONCE.
	etpPayload := map[string]any{
		"id":       "pg-alice",
		"kind":     "postgres",
		"security": "plain",
		"settings": map[string]any{"host": "127.0.0.1", "port": 5432, "database": "app", "user": "app"},
	}
	wCreate := doReq(http.MethodPost, "/api/v1/etps", etpPayload, aliceCookies, nil)
	if wCreate.Code != http.StatusCreated {
		t.Fatalf("create pg-alice: %d %s", wCreate.Code, wCreate.Body.String())
	}
	commitID := wCreate.Header().Get("X-Velda-Commit-ID")
	var createResp struct {
		ID               string `json:"id"`
		OwnerID          string `json:"owner_id"`
		ConnectionKey    string `json:"connection_key"`
		ConnectionSecret string `json:"connection_secret"`
	}
	_ = json.Unmarshal(wCreate.Body.Bytes(), &createResp)
	if createResp.OwnerID != alice.ID || createResp.ConnectionKey == "" || createResp.ConnectionSecret == "" {
		t.Fatalf("expected owner_id and one-time credentials on create, got %+v", createResp)
	}

	// Merge Alice's commit via PR approved & merged by lead.
	wPR := doReq(http.MethodPost, "/api/v1/changes/prs", map[string]any{
		"title":      "add pg-alice",
		"kind":       "commit_bundle",
		"commit_ids": []string{commitID},
	}, aliceCookies, nil)
	if wPR.Code != http.StatusCreated {
		t.Fatalf("create PR: %d %s", wPR.Code, wPR.Body.String())
	}
	var pr changeops.ChangeRequest
	_ = json.Unmarshal(wPR.Body.Bytes(), &pr)
	if w := doReq(http.MethodPost, "/api/v1/changes/prs/"+pr.ID+"/approve", nil, leadCookies, nil); w.Code != http.StatusOK {
		t.Fatalf("approve PR: %d %s", w.Code, w.Body.String())
	}
	if w := doReq(http.MethodPost, "/api/v1/changes/prs/"+pr.ID+"/merge", nil, leadCookies, nil); w.Code != http.StatusOK {
		t.Fatalf("merge PR: %d %s", w.Code, w.Body.String())
	}

	// Subsequent GET must hide connection_secret (shown once only).
	wGetAlice := doReq(http.MethodGet, "/api/v1/etps/pg-alice", nil, aliceCookies, nil)
	if wGetAlice.Code != http.StatusOK || bytes.Contains(wGetAlice.Body.Bytes(), []byte(createResp.ConnectionSecret)) {
		t.Fatalf("alice GET pg-alice must succeed without secret: %d %s", wGetAlice.Code, wGetAlice.Body.String())
	}
	if w := doReq(http.MethodGet, "/api/v1/etps/pg-alice", nil, leadCookies, nil); w.Code != http.StatusOK {
		t.Fatalf("superior lead must see pg-alice: %d %s", w.Code, w.Body.String())
	}
	if w := doReq(http.MethodGet, "/api/v1/etps/pg-alice", nil, rootCookies, nil); w.Code != http.StatusOK {
		t.Fatalf("root admin must see pg-alice: %d %s", w.Code, w.Body.String())
	}

	// Peer (bob), subordinate (junior), and alice's L3 API key must NOT see or touch pg-alice (404).
	for _, tc := range []struct {
		name string
		ck   []*http.Cookie
		hdr  map[string]string
	}{
		{"peer-bob", bobCookies, nil},
		{"subordinate-junior", juniorCookies, nil},
		{"alice-l3-apikey", nil, aliceTokHdr},
	} {
		wList := doReq(http.MethodGet, "/api/v1/etps", nil, tc.ck, tc.hdr)
		if wList.Code != http.StatusOK || bytes.Contains(wList.Body.Bytes(), []byte("pg-alice")) {
			t.Fatalf("%s must not see pg-alice in GET /etps: %d %s", tc.name, wList.Code, wList.Body.String())
		}
		if w := doReq(http.MethodGet, "/api/v1/etps/pg-alice", nil, tc.ck, tc.hdr); w.Code != http.StatusNotFound {
			t.Fatalf("%s GET /etps/pg-alice want 404, got %d", tc.name, w.Code)
		}
		if w := doReq(http.MethodPut, "/api/v1/etps/pg-alice", etpPayload, tc.ck, tc.hdr); w.Code != http.StatusNotFound {
			t.Fatalf("%s PUT /etps/pg-alice want 404, got %d", tc.name, w.Code)
		}
		if w := doReq(http.MethodDelete, "/api/v1/etps/pg-alice", nil, tc.ck, tc.hdr); w.Code != http.StatusNotFound {
			t.Fatalf("%s DELETE /etps/pg-alice want 404, got %d", tc.name, w.Code)
		}
		if w := doReq(http.MethodPost, "/api/v1/etps/pg-alice/rotate-key", nil, tc.ck, tc.hdr); w.Code != http.StatusNotFound {
			t.Fatalf("%s rotate-key want 404, got %d", tc.name, w.Code)
		}
		if w := doReq(http.MethodPost, "/api/v1/etps/pg-alice/transfer", map[string]string{"owner_id": bob.ID}, tc.ck, tc.hdr); w.Code != http.StatusNotFound {
			t.Fatalf("%s transfer want 404, got %d", tc.name, w.Code)
		}
	}

	// Config export & Change Requests (commits, commit diffs, PRs) must hide pg-alice completely from bob.
	wExp := doReq(http.MethodGet, "/api/v1/config/export?include=etp", nil, bobCookies, nil)
	if wExp.Code != http.StatusOK || bytes.Contains(wExp.Body.Bytes(), []byte("pg-alice")) {
		t.Fatalf("bob config export must not leak pg-alice: %d %s", wExp.Code, wExp.Body.String())
	}
	wCmtList := doReq(http.MethodGet, "/api/v1/changes/commits", nil, bobCookies, nil)
	if wCmtList.Code != http.StatusOK || bytes.Contains(wCmtList.Body.Bytes(), []byte("pg-alice")) || bytes.Contains(wCmtList.Body.Bytes(), []byte(createResp.ConnectionKey)) {
		t.Fatalf("bob commit list must not leak pg-alice: %d %s", wCmtList.Code, wCmtList.Body.String())
	}
	if w := doReq(http.MethodGet, "/api/v1/changes/commits/"+commitID+"/diff", nil, bobCookies, nil); w.Code != http.StatusNotFound {
		t.Fatalf("bob commit diff on inaccessible ETP-only commit want 404, got %d %s", w.Code, w.Body.String())
	}
	wPRList := doReq(http.MethodGet, "/api/v1/changes/prs", nil, bobCookies, nil)
	if wPRList.Code != http.StatusOK || bytes.Contains(wPRList.Body.Bytes(), []byte("pg-alice")) || bytes.Contains(wPRList.Body.Bytes(), []byte(createResp.ConnectionKey)) {
		t.Fatalf("bob PR list must not leak pg-alice: %d %s", wPRList.Code, wPRList.Body.String())
	}
	if w := doReq(http.MethodGet, "/api/v1/changes/prs/"+pr.ID, nil, bobCookies, nil); w.Code != http.StatusNotFound {
		t.Fatalf("bob GET inaccessible ETP-only PR want 404, got %d %s", w.Code, w.Body.String())
	}

	// Commit-time blocking: bob cannot attach pg-alice via container, L4 route, plugin, or direct ETP commit.
	commitAttacks := []struct {
		name    string
		payload map[string]any
	}{
		{
			"container-etp-attach",
			map[string]any{
				"containers": []map[string]any{{
					"id":              "ctr-steal",
					"artifact_sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
					"config":          map[string]any{"etps": []string{"pg-alice"}},
				}},
			},
		},
		{
			"route-l4-etp",
			map[string]any{
				"routes": []map[string]any{{
					"id":          "rt-steal",
					"kind":        "l4",
					"listener_id": "lsn-1",
					"etp_id":      "pg-alice",
				}},
			},
		},
		{
			"plugin-etp-ref",
			map[string]any{
				"plugins": []map[string]any{{
					"id":     "plg-steal",
					"kind":   "rate_limit",
					"config": map[string]any{"store": map[string]any{"etp_id": "pg-alice"}},
				}},
			},
		},
		{
			"etp-delete",
			map[string]any{
				"deletes": map[string]any{"etp": []string{"pg-alice"}},
			},
		},
	}
	for _, atk := range commitAttacks {
		w := doReq(http.MethodPost, "/api/v1/changes/commits", map[string]any{
			"message": "attempt " + atk.name,
			"mode":    "merge",
			"payload": atk.payload,
		}, bobCookies, nil)
		if w.Code != http.StatusNotFound {
			t.Fatalf("bob commit %s must be blocked immediately with 404, got %d %s", atk.name, w.Code, w.Body.String())
		}
	}

	// Deleting alice while she owns pg-alice must fail with 409 Conflict.
	if w := doReq(http.MethodDelete, "/api/v1/users/"+alice.ID, nil, leadCookies, nil); w.Code != http.StatusConflict {
		t.Fatalf("deleting user owning ETP must return 409, got %d %s", w.Code, w.Body.String())
	}

	// Lead transfers pg-alice ownership to bob -> bob can now access, alice gets 404, alice can be deleted.
	if w := doReq(http.MethodPost, "/api/v1/etps/pg-alice/transfer", map[string]string{"owner_id": bob.ID}, leadCookies, nil); w.Code != http.StatusOK {
		t.Fatalf("transfer pg-alice to bob: %d %s", w.Code, w.Body.String())
	}
	if w := doReq(http.MethodGet, "/api/v1/etps/pg-alice", nil, bobCookies, nil); w.Code != http.StatusOK {
		t.Fatalf("bob should access pg-alice after transfer: %d %s", w.Code, w.Body.String())
	}
	if w := doReq(http.MethodGet, "/api/v1/etps/pg-alice", nil, aliceCookies, nil); w.Code != http.StatusNotFound {
		t.Fatalf("alice must get 404 after transfer: %d", w.Code)
	}
	if w := doReq(http.MethodDelete, "/api/v1/users/"+alice.ID, nil, leadCookies, nil); w.Code != http.StatusNoContent {
		t.Fatalf("deleting alice after transfer must succeed, got %d %s", w.Code, w.Body.String())
	}

	// Demoting bob from L2 (dev-role) to L3 (junior-role) immediately revokes his access to L2 pg-alice.
	juniorRole := "junior-role"
	if w := doReq(http.MethodPut, "/api/v1/users/"+bob.ID, map[string]any{"role": &juniorRole}, leadCookies, nil); w.Code != http.StatusOK {
		t.Fatalf("demote bob: %d %s", w.Code, w.Body.String())
	}
	bobDemotedCookies := login("bob", "Password123!")
	if w := doReq(http.MethodGet, "/api/v1/etps/pg-alice", nil, bobDemotedCookies, nil); w.Code != http.StatusNotFound {
		t.Fatalf("demoted bob must get 404 on L2 pg-alice, got %d", w.Code)
	}

	// Creator-only ownership on create: spoofed owner_id is ignored and owner is always the creator (lead).
	wOwn := doReq(http.MethodPost, "/api/v1/etps", map[string]any{
		"id":       "pg-creator-only",
		"kind":     "postgres",
		"security": "plain",
		"owner_id": bob.ID,
		"settings": map[string]any{"host": "127.0.0.1", "port": 5432, "database": "sub", "user": "sub"},
	}, leadCookies, nil)
	if wOwn.Code != http.StatusCreated {
		t.Fatalf("lead create ETP: %d %s", wOwn.Code, wOwn.Body.String())
	}
	var ownResp struct {
		OwnerID string `json:"owner_id"`
	}
	_ = json.Unmarshal(wOwn.Body.Bytes(), &ownResp)
	if ownResp.OwnerID != lead.ID {
		t.Fatalf("created ETP must always be owned by creator %s, got %s (%s)", lead.ID, ownResp.OwnerID, wOwn.Body.String())
	}
}
