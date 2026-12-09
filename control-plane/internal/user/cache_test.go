package user_test

import (
	"bytes"
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strconv"
	"testing"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/audit"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	"github.com/phucle/velda-edge/control-plane/internal/user"
	"github.com/phucle/velda-edge/control-plane/internal/user/account"
	"github.com/phucle/velda-edge/control-plane/internal/user/auth"
	"github.com/phucle/velda-edge/control-plane/internal/user/rbac"
)

func setupAuthTest(t *testing.T) (*gin.Engine, *gin.Engine, *audit.Repository) {
	t.Helper()
	gin.SetMode(gin.TestMode)
	ctx := context.Background()

	store, err := db.Open(ctx, "", ":memory:")
	if err != nil {
		t.Fatalf("db.Open: %v", err)
	}
	t.Cleanup(store.Close)

	secrets := secretbox.New("test-cache-secret-key-32-bytes-min")
	authRepo := auth.NewRepository(store, secrets)
	authSvc := auth.NewService(authRepo, auth.Options{
		SessionTTL:            time.Hour,
		Secrets:               secrets,
		DisableLoginRateLimit: true,
	})
	if err := authSvc.Bootstrap(ctx, "admin", "admin-pass-123"); err != nil {
		t.Fatalf("bootstrap: %v", err)
	}

	auditRepo := audit.NewRepository(store)
	t.Cleanup(auditRepo.Close)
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

	syncR := gin.New()
	syncR.Use(middleware.AccessLog(middleware.PlaneSync, nil))
	syncR.GET("/api/v1/sync/ping", mw.Sync, func(c *gin.Context) {
		c.Status(http.StatusOK)
	})

	return adminR, syncR, auditRepo
}

func doJSON(r *gin.Engine, method, path string, body any, hdr map[string]string, cookies []*http.Cookie) *httptest.ResponseRecorder {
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
	for k, v := range hdr {
		req.Header.Set(k, v)
	}
	for _, ck := range cookies {
		req.AddCookie(ck)
	}
	w := httptest.NewRecorder()
	r.ServeHTTP(w, req)
	return w
}

func TestSessionCacheAndLogout(t *testing.T) {
	adminR, _, auditRepo := setupAuthTest(t)

	w := doJSON(adminR, http.MethodPost, "/api/v1/auth/login", map[string]string{
		"username": "admin",
		"password": "admin-pass-123",
	}, nil, nil)
	if w.Code != http.StatusOK {
		t.Fatalf("login failed: %d %s", w.Code, w.Body.String())
	}
	cookies := w.Result().Cookies()
	if len(cookies) == 0 {
		t.Fatalf("expected session cookie")
	}

	if w := doJSON(adminR, http.MethodGet, "/api/v1/auth/me", nil, nil, cookies); w.Code != http.StatusOK {
		t.Fatalf("first /me (cache fill): %d", w.Code)
	}
	if w := doJSON(adminR, http.MethodGet, "/api/v1/auth/me", nil, nil, cookies); w.Code != http.StatusOK {
		t.Fatalf("second /me (cache hit): %d", w.Code)
	}
	if w := doJSON(adminR, http.MethodPost, "/api/v1/auth/logout", nil, nil, cookies); w.Code != http.StatusNoContent {
		t.Fatalf("logout: %d", w.Code)
	}
	if w := doJSON(adminR, http.MethodGet, "/api/v1/auth/me", nil, nil, cookies); w.Code != http.StatusUnauthorized {
		t.Fatalf("expected 401 after logout, got %d", w.Code)
	}

	entries, total, err := auditRepo.List(context.Background(), audit.ListQuery{Limit: 20})
	if err != nil || total < 2 {
		t.Fatalf("expected AccessLog audit entries for POST mutations, got total=%d len=%d err=%v", total, len(entries), err)
	}
}

func mintAdminTokenHeader(t *testing.T, adminR *gin.Engine) map[string]string {
	t.Helper()
	wLogin := doJSON(adminR, http.MethodPost, "/api/v1/auth/login", map[string]string{
		"username": "admin",
		"password": "admin-pass-123",
	}, nil, nil)
	if wLogin.Code != http.StatusOK {
		t.Fatalf("admin login: %d %s", wLogin.Code, wLogin.Body.String())
	}
	wTok := doJSON(adminR, http.MethodPost, "/api/v1/auth/tokens", map[string]any{
		"name":        "test-admin",
		"permissions": user.AllPermissions,
	}, nil, wLogin.Result().Cookies())
	if wTok.Code != http.StatusCreated {
		t.Fatalf("create admin api token: %d %s", wTok.Code, wTok.Body.String())
	}
	var resp struct {
		APIKey    string `json:"api_key"`
		APISecret string `json:"api_secret"`
	}
	_ = json.Unmarshal(wTok.Body.Bytes(), &resp)
	return map[string]string{
		user.HeaderAPIKey:    resp.APIKey,
		user.HeaderAPISecret: resp.APISecret,
	}
}

func TestDisableUserEvictsCachedSession(t *testing.T) {
	adminR, _, _ := setupAuthTest(t)
	adminHdr := mintAdminTokenHeader(t, adminR)

	wCreate := doJSON(adminR, http.MethodPost, "/api/v1/users", map[string]any{
		"username": "alice",
		"password": "alice-pass-123",
		"role":     "viewer",
	}, adminHdr, nil)
	if wCreate.Code != http.StatusCreated {
		t.Fatalf("create user: %d %s", wCreate.Code, wCreate.Body.String())
	}
	var created user.User
	_ = json.Unmarshal(wCreate.Body.Bytes(), &created)

	wLogin := doJSON(adminR, http.MethodPost, "/api/v1/auth/login", map[string]string{
		"username": "alice",
		"password": "alice-pass-123",
	}, nil, nil)
	if wLogin.Code != http.StatusOK {
		t.Fatalf("alice login: %d %s", wLogin.Code, wLogin.Body.String())
	}
	cookies := wLogin.Result().Cookies()

	if w := doJSON(adminR, http.MethodGet, "/api/v1/auth/me", nil, nil, cookies); w.Code != http.StatusOK {
		t.Fatalf("alice /me before disable: %d", w.Code)
	}

	f := false
	if w := doJSON(adminR, http.MethodPut, "/api/v1/users/"+created.ID, map[string]any{"enabled": &f}, adminHdr, nil); w.Code != http.StatusOK {
		t.Fatalf("disable alice: %d %s", w.Code, w.Body.String())
	}
	if w := doJSON(adminR, http.MethodGet, "/api/v1/auth/me", nil, nil, cookies); w.Code != http.StatusUnauthorized {
		t.Fatalf("expected 401 immediately after disable, got %d", w.Code)
	}
}

func TestRevokeAPITokenEvictsCache(t *testing.T) {
	adminR, syncR, _ := setupAuthTest(t)
	adminHdr := mintAdminTokenHeader(t, adminR)

	if w := doJSON(adminR, http.MethodPost, "/api/v1/auth/tokens", map[string]any{
		"name":        "empty-perms-tok",
		"permissions": []string{},
	}, adminHdr, nil); w.Code != http.StatusBadRequest {
		t.Fatalf("expected 400 for empty permissions, got %d %s", w.Code, w.Body.String())
	}
	if w := doJSON(adminR, http.MethodPost, "/api/v1/auth/tokens", map[string]any{
		"name":        "unknown-perm-tok",
		"permissions": []string{"nonexistent:perm"},
	}, adminHdr, nil); w.Code != http.StatusBadRequest {
		t.Fatalf("expected 400 for unknown permission, got %d %s", w.Code, w.Body.String())
	}

	cases := []struct {
		name   string
		perms  []string
		isSync bool
	}{
		{name: "ci-admin", perms: user.AllPermissions, isSync: false},
		{name: "ci-sync", perms: []string{"releases:sync"}, isSync: true},
	}
	for _, tc := range cases {
		wTok := doJSON(adminR, http.MethodPost, "/api/v1/auth/tokens", map[string]any{
			"name":        tc.name,
			"permissions": tc.perms,
		}, adminHdr, nil)
		if wTok.Code != http.StatusCreated {
			t.Fatalf("create %s token: %d %s", tc.name, wTok.Code, wTok.Body.String())
		}
		var resp struct {
			Token     user.APIToken `json:"token"`
			APIKey    string        `json:"api_key"`
			APISecret string        `json:"api_secret"`
		}
		_ = json.Unmarshal(wTok.Body.Bytes(), &resp)
		if resp.APIKey == "" || resp.APISecret == "" || resp.Token.APIKey != resp.APIKey || len(resp.Token.Permissions) != 0 {
			t.Fatalf("unexpected token metadata (must not leak permissions): %+v", resp)
		}
		if wList := doJSON(adminR, http.MethodGet, "/api/v1/auth/tokens", nil, adminHdr, nil); wList.Code != http.StatusOK || bytes.Contains(wList.Body.Bytes(), []byte(`"permissions"`)) {
			t.Fatalf("token list must not leak permissions: %d %s", wList.Code, wList.Body.String())
		}
		tokHdr := map[string]string{
			user.HeaderAPIKey:    resp.APIKey,
			user.HeaderAPISecret: resp.APISecret,
		}

		targetR, path := adminR, "/api/v1/auth/me"
		if tc.isSync {
			targetR, path = syncR, "/api/v1/sync/ping"
		}
		if w := doJSON(targetR, http.MethodGet, path, nil, map[string]string{"Authorization": "Bearer " + resp.APISecret}, nil); w.Code != http.StatusUnauthorized {
			t.Fatalf("expected 401 when using Bearer instead of 2 headers, got %d", w.Code)
		}
		if w := doJSON(targetR, http.MethodGet, path, nil, map[string]string{user.HeaderAPIKey: resp.APIKey, user.HeaderAPISecret: "wrong-secret"}, nil); w.Code != http.StatusUnauthorized {
			t.Fatalf("expected 401 for wrong secret, got %d", w.Code)
		}
		if w := doJSON(targetR, http.MethodGet, path, nil, tokHdr, nil); w.Code != http.StatusOK {
			t.Fatalf("%s token cache fill: %d", tc.name, w.Code)
		}
		if w := doJSON(targetR, http.MethodGet, path, nil, tokHdr, nil); w.Code != http.StatusOK {
			t.Fatalf("%s token cache hit: %d", tc.name, w.Code)
		}
		if w := doJSON(adminR, http.MethodDelete, "/api/v1/auth/tokens/"+resp.Token.ID, nil, adminHdr, nil); w.Code != http.StatusNoContent {
			t.Fatalf("delete %s token: %d", tc.name, w.Code)
		}
		if w := doJSON(targetR, http.MethodGet, path, nil, tokHdr, nil); w.Code != http.StatusUnauthorized {
			t.Fatalf("expected 401 immediately after revoking %s token, got %d", tc.name, w.Code)
		}
	}

	// Non-admin with tokens:create cannot escalate beyond their own permissions.
	if w := doJSON(adminR, http.MethodPost, "/api/v1/roles", map[string]any{
		"name":        "token-issuer",
		"description": "Limited token issuer",
		"permissions": []string{"tokens:create", "routes:read"},
	}, adminHdr, nil); w.Code != http.StatusCreated {
		t.Fatalf("create token-issuer role: %d %s", w.Code, w.Body.String())
	}
	if w := doJSON(adminR, http.MethodPost, "/api/v1/users", map[string]any{
		"username": "bob",
		"password": "bob-pass-123",
		"role":     "token-issuer",
	}, adminHdr, nil); w.Code != http.StatusCreated {
		t.Fatalf("create bob: %d %s", w.Code, w.Body.String())
	}
	wBobLogin := doJSON(adminR, http.MethodPost, "/api/v1/auth/login", map[string]string{
		"username": "bob",
		"password": "bob-pass-123",
	}, nil, nil)
	bobCookies := wBobLogin.Result().Cookies()
	if w := doJSON(adminR, http.MethodPost, "/api/v1/auth/tokens", map[string]any{
		"name":        "escalate-wildcard",
		"permissions": []string{"*"},
	}, nil, bobCookies); w.Code != http.StatusBadRequest {
		t.Fatalf("expected 400 rejecting wildcard permission '*', got %d %s", w.Code, w.Body.String())
	}
	if w := doJSON(adminR, http.MethodPost, "/api/v1/auth/tokens", map[string]any{
		"name":        "escalate-users",
		"permissions": []string{"routes:read", "users:delete"},
	}, nil, bobCookies); w.Code != http.StatusForbidden {
		t.Fatalf("expected 403 for permission escalation, got %d %s", w.Code, w.Body.String())
	}
	if w := doJSON(adminR, http.MethodPost, "/api/v1/auth/tokens", map[string]any{
		"name":        "subset-ok",
		"permissions": []string{"routes:read"},
	}, nil, bobCookies); w.Code != http.StatusCreated {
		t.Fatalf("expected 201 for valid subset token, got %d %s", w.Code, w.Body.String())
	}
}

func TestProtectedAdminAccount(t *testing.T) {
	adminR, _, _ := setupAuthTest(t)
	wLogin := doJSON(adminR, http.MethodPost, "/api/v1/auth/login", map[string]string{
		"username": "admin",
		"password": "admin-pass-123",
	}, nil, nil)
	if wLogin.Code != http.StatusOK {
		t.Fatalf("root login: %d %s", wLogin.Code, wLogin.Body.String())
	}
	rootCookies := wLogin.Result().Cookies()
	adminHdr := mintAdminTokenHeader(t, adminR)

	wList := doJSON(adminR, http.MethodGet, "/api/v1/users", nil, nil, rootCookies)
	if wList.Code != http.StatusOK {
		t.Fatalf("list users: %d", wList.Code)
	}
	if bytes.Contains(wList.Body.Bytes(), []byte(`"permissions"`)) || bytes.Contains(wList.Body.Bytes(), []byte(`"role_level"`)) {
		t.Fatalf("GET /users must not leak permissions or role_level: %s", wList.Body.String())
	}
	var listResp struct {
		Items []user.User `json:"items"`
	}
	_ = json.Unmarshal(wList.Body.Bytes(), &listResp)
	var adminID string
	for _, u := range listResp.Items {
		if u.Username == "admin" {
			adminID = u.ID
			if u.Manageable {
				t.Fatalf("expected root self manageable=false")
			}
		}
	}
	if adminID == "" {
		t.Fatalf("bootstrap admin not found for L0 session")
	}

	wTokUsers := doJSON(adminR, http.MethodGet, "/api/v1/users", nil, adminHdr, nil)
	var tokListResp struct {
		Items []user.User `json:"items"`
	}
	_ = json.Unmarshal(wTokUsers.Body.Bytes(), &tokListResp)
	for _, u := range tokListResp.Items {
		if u.ID == adminID {
			t.Fatalf("L1 API token must not see L0 user in GET /users")
		}
	}

	if w := doJSON(adminR, http.MethodDelete, "/api/v1/users/"+adminID, nil, adminHdr, nil); w.Code != http.StatusForbidden {
		t.Fatalf("expected 403 deleting L0 user from L1 token, got %d %s", w.Code, w.Body.String())
	}
	if w := doJSON(adminR, http.MethodPost, "/api/v1/users/"+adminID+"/reset-password", map[string]any{
		"password": "new-password-123",
	}, adminHdr, nil); w.Code != http.StatusForbidden {
		t.Fatalf("expected 403 resetting L0 password, got %d %s", w.Code, w.Body.String())
	}
	f := false
	if w := doJSON(adminR, http.MethodPut, "/api/v1/users/"+adminID, map[string]any{
		"enabled": &f,
	}, adminHdr, nil); w.Code != http.StatusForbidden {
		t.Fatalf("expected 403 disabling L0 user, got %d %s", w.Code, w.Body.String())
	}
	viewer := "viewer"
	if w := doJSON(adminR, http.MethodPut, "/api/v1/users/"+adminID, map[string]any{
		"role": &viewer,
	}, adminHdr, nil); w.Code != http.StatusForbidden {
		t.Fatalf("expected 403 changing L0 role, got %d %s", w.Code, w.Body.String())
	}

	wRoles := doJSON(adminR, http.MethodGet, "/api/v1/roles", nil, nil, rootCookies)
	if wRoles.Code != http.StatusOK {
		t.Fatalf("list roles: %d", wRoles.Code)
	}
	if bytes.Contains(wRoles.Body.Bytes(), []byte(`"permissions"`)) || bytes.Contains(wRoles.Body.Bytes(), []byte(`"level"`)) {
		t.Fatalf("GET /roles must not leak permissions or level: %s", wRoles.Body.String())
	}
	var rolesResp struct {
		Items []user.Role `json:"items"`
	}
	_ = json.Unmarshal(wRoles.Body.Bytes(), &rolesResp)
	var adminRoleID, viewerRoleID string
	for _, r := range rolesResp.Items {
		if len(r.ID) != 36 || r.ID[14] != '7' {
			t.Fatalf("expected UUIDv7 role id for %q, got %q", r.Name, r.ID)
		}
		if r.Name == "admin" {
			adminRoleID = r.ID
			if r.Assignable {
				t.Fatalf("expected admin role assignable=false")
			}
		}
		if r.Name == "viewer" {
			viewerRoleID = r.ID
		}
	}
	if adminRoleID == "" || viewerRoleID == "" {
		t.Fatalf("missing admin or viewer role UUIDs")
	}
	if w := doJSON(adminR, http.MethodPut, "/api/v1/roles/"+adminRoleID, map[string]any{
		"name":        "admin",
		"description": "hacked",
		"permissions": []string{"releases:sync"},
	}, nil, rootCookies); w.Code != http.StatusForbidden {
		t.Fatalf("expected 403 updating L0 role, got %d %s", w.Code, w.Body.String())
	} else if bytes.Contains(bytes.ToLower(w.Body.Bytes()), []byte("level")) || bytes.Contains(bytes.ToLower(w.Body.Bytes()), []byte("rank")) {
		t.Fatalf("403 response must not leak level/rank terminology: %s", w.Body.String())
	}
	if w := doJSON(adminR, http.MethodDelete, "/api/v1/roles/"+adminRoleID, nil, nil, rootCookies); w.Code != http.StatusForbidden {
		t.Fatalf("expected 403 deleting L0 role, got %d %s", w.Code, w.Body.String())
	}
	if w := doJSON(adminR, http.MethodPut, "/api/v1/roles/"+viewerRoleID, map[string]any{
		"name":        "viewer",
		"description": "custom viewer",
		"permissions": []string{"releases:sync"},
	}, adminHdr, nil); w.Code != http.StatusOK {
		t.Fatalf("expected 200 updating viewer role from L1 token, got %d %s", w.Code, w.Body.String())
	}
	if w := doJSON(adminR, http.MethodDelete, "/api/v1/roles/"+viewerRoleID, nil, adminHdr, nil); w.Code != http.StatusNoContent {
		t.Fatalf("expected 204 deleting viewer role from L1 token, got %d %s", w.Code, w.Body.String())
	}
}

func TestSessionExpiresHeaderAndRefresh(t *testing.T) {
	adminR, _, _ := setupAuthTest(t)

	wLogin := doJSON(adminR, http.MethodPost, "/api/v1/auth/login", map[string]any{
		"username": "admin",
		"password": "admin-pass-123",
	}, nil, nil)
	if wLogin.Code != http.StatusOK {
		t.Fatalf("login: %d %s", wLogin.Code, wLogin.Body.String())
	}
	var sessionCookie *http.Cookie
	for _, c := range wLogin.Result().Cookies() {
		if c.Name == user.SessionCookieName {
			sessionCookie = c
		}
	}
	if sessionCookie == nil {
		t.Fatalf("missing session cookie")
	}

	wMe := doJSON(adminR, http.MethodGet, "/api/v1/auth/me", nil, nil, []*http.Cookie{sessionCookie})
	if wMe.Code != http.StatusOK {
		t.Fatalf("me: %d %s", wMe.Code, wMe.Body.String())
	}
	expStr := wMe.Header().Get(user.SessionExpiresInHeader)
	expSecs, err := strconv.Atoi(expStr)
	if err != nil || expSecs <= 0 {
		t.Fatalf("expected positive %s header, got %q", user.SessionExpiresInHeader, expStr)
	}

	wRefresh := doJSON(adminR, http.MethodPost, "/api/v1/auth/refresh", nil, nil, []*http.Cookie{sessionCookie})
	if wRefresh.Code != http.StatusOK {
		t.Fatalf("refresh: %d %s", wRefresh.Code, wRefresh.Body.String())
	}
	if got := wRefresh.Header().Get(user.SessionExpiresInHeader); got == "" {
		t.Fatalf("expected %s header on refresh response", user.SessionExpiresInHeader)
	}

	wLogout := doJSON(adminR, http.MethodPost, "/api/v1/auth/logout", nil, nil, []*http.Cookie{sessionCookie})
	if wLogout.Code != http.StatusNoContent {
		t.Fatalf("logout: %d", wLogout.Code)
	}
	wExpiredRefresh := doJSON(adminR, http.MethodPost, "/api/v1/auth/refresh", nil, nil, []*http.Cookie{sessionCookie})
	if wExpiredRefresh.Code != http.StatusUnauthorized {
		t.Fatalf("expected 401 refreshing invalidated session, got %d", wExpiredRefresh.Code)
	}
}

func TestUnassignedUserAndRolesAssignSeparation(t *testing.T) {
	adminR, _, _ := setupAuthTest(t)
	adminHdr := mintAdminTokenHeader(t, adminR)

	wUserMgrTok := doJSON(adminR, http.MethodPost, "/api/v1/auth/tokens", map[string]any{
		"name":        "user-provisioner",
		"permissions": []string{"users:read", "users:create", "users:update"},
	}, adminHdr, nil)
	if wUserMgrTok.Code != http.StatusCreated {
		t.Fatalf("mint user-provisioner token: %d %s", wUserMgrTok.Code, wUserMgrTok.Body.String())
	}
	var userMgrResp struct {
		APIKey    string `json:"api_key"`
		APISecret string `json:"api_secret"`
	}
	_ = json.Unmarshal(wUserMgrTok.Body.Bytes(), &userMgrResp)
	userMgrHdr := map[string]string{user.HeaderAPIKey: userMgrResp.APIKey, user.HeaderAPISecret: userMgrResp.APISecret}

	if w := doJSON(adminR, http.MethodPost, "/api/v1/users", map[string]any{
		"username": "nope_role",
		"password": "Password123!",
		"role":     "viewer",
	}, userMgrHdr, nil); w.Code != http.StatusForbidden {
		t.Fatalf("expected 403 creating user with role without roles:assign, got %d %s", w.Code, w.Body.String())
	}

	wNew := doJSON(adminR, http.MethodPost, "/api/v1/users", map[string]any{
		"username": "fresh_unassigned",
		"password": "Password123!",
	}, userMgrHdr, nil)
	if wNew.Code != http.StatusCreated {
		t.Fatalf("create unassigned user: %d %s", wNew.Code, wNew.Body.String())
	}
	var created user.User
	_ = json.Unmarshal(wNew.Body.Bytes(), &created)
	if created.Role != "" || len(created.Permissions) != 0 {
		t.Fatalf("expected unassigned user with 0 perms, got role=%q perms=%v", created.Role, created.Permissions)
	}

	wFreshLogin := doJSON(adminR, http.MethodPost, "/api/v1/auth/login", map[string]string{
		"username": "fresh_unassigned",
		"password": "Password123!",
	}, nil, nil)
	if wFreshLogin.Code != http.StatusOK {
		t.Fatalf("unassigned login: %d %s", wFreshLogin.Code, wFreshLogin.Body.String())
	}
	freshCookies := wFreshLogin.Result().Cookies()
	if w := doJSON(adminR, http.MethodGet, "/api/v1/auth/me", nil, nil, freshCookies); w.Code != http.StatusOK {
		t.Fatalf("unassigned /me: %d", w.Code)
	}
	if w := doJSON(adminR, http.MethodGet, "/api/v1/users", nil, nil, freshCookies); w.Code != http.StatusForbidden {
		t.Fatalf("expected 403 for unassigned user on /users, got %d", w.Code)
	}

	if w := doJSON(adminR, http.MethodPut, "/api/v1/users/"+created.ID, map[string]any{"role": "viewer"}, userMgrHdr, nil); w.Code != http.StatusForbidden {
		t.Fatalf("expected 403 assigning role without roles:assign, got %d %s", w.Code, w.Body.String())
	}
	f, tr := false, true
	if w := doJSON(adminR, http.MethodPut, "/api/v1/users/"+created.ID, map[string]any{"enabled": &f}, userMgrHdr, nil); w.Code != http.StatusOK {
		t.Fatalf("disable unassigned user: %d %s", w.Code, w.Body.String())
	}
	if w := doJSON(adminR, http.MethodGet, "/api/v1/auth/me", nil, nil, freshCookies); w.Code != http.StatusUnauthorized {
		t.Fatalf("expected 401 after disable, got %d", w.Code)
	}
	if w := doJSON(adminR, http.MethodPut, "/api/v1/users/"+created.ID, map[string]any{"enabled": &tr}, userMgrHdr, nil); w.Code != http.StatusOK {
		t.Fatalf("re-enable unassigned user: %d %s", w.Code, w.Body.String())
	}

	wRoleAssignTok := doJSON(adminR, http.MethodPost, "/api/v1/auth/tokens", map[string]any{
		"name":        "role-assigner",
		"permissions": []string{"roles:assign", "releases:sync"},
	}, adminHdr, nil)
	var assignerResp struct {
		APIKey    string `json:"api_key"`
		APISecret string `json:"api_secret"`
	}
	_ = json.Unmarshal(wRoleAssignTok.Body.Bytes(), &assignerResp)
	assignerHdr := map[string]string{user.HeaderAPIKey: assignerResp.APIKey, user.HeaderAPISecret: assignerResp.APISecret}

	if w := doJSON(adminR, http.MethodPut, "/api/v1/users/"+created.ID, map[string]any{"enabled": &f}, assignerHdr, nil); w.Code != http.StatusForbidden {
		t.Fatalf("expected 403 disabling user without users:update, got %d %s", w.Code, w.Body.String())
	}
	if w := doJSON(adminR, http.MethodPut, "/api/v1/users/"+created.ID, map[string]any{"role": "admin"}, assignerHdr, nil); w.Code != http.StatusForbidden {
		t.Fatalf("expected 403 escalating to admin via roles:assign, got %d %s", w.Code, w.Body.String())
	}
	if w := doJSON(adminR, http.MethodPut, "/api/v1/users/"+created.ID, map[string]any{"role": "sync-agent"}, assignerHdr, nil); w.Code != http.StatusOK {
		t.Fatalf("expected 200 assigning subset role sync-agent, got %d %s", w.Code, w.Body.String())
	}
	if w := doJSON(adminR, http.MethodPut, "/api/v1/users/"+created.ID, map[string]any{"role": ""}, assignerHdr, nil); w.Code != http.StatusOK {
		t.Fatalf("expected 200 unassigning role back to empty, got %d %s", w.Code, w.Body.String())
	}
}

func TestRoleLevelHierarchy(t *testing.T) {
	adminR, _, _ := setupAuthTest(t)
	wLogin := doJSON(adminR, http.MethodPost, "/api/v1/auth/login", map[string]string{
		"username": "admin",
		"password": "admin-pass-123",
	}, nil, nil)
	rootCookies := wLogin.Result().Cookies()

	wMe := doJSON(adminR, http.MethodGet, "/api/v1/auth/me", nil, nil, rootCookies)
	if bytes.Contains(wMe.Body.Bytes(), []byte(`"role_level"`)) || bytes.Contains(wMe.Body.Bytes(), []byte(`"level"`)) {
		t.Fatalf("GET /auth/me must not leak level: %s", wMe.Body.String())
	}

	iamPerms := []string{
		"users:read", "users:create", "users:update", "users:delete",
		"roles:read", "roles:create", "roles:update", "roles:delete", "roles:assign",
		"tokens:create", "tokens:delete", "releases:sync",
	}

	if w := doJSON(adminR, http.MethodPost, "/api/v1/roles", map[string]any{
		"name":        "inject-level",
		"level":       0,
		"permissions": iamPerms,
	}, nil, rootCookies); w.Code != http.StatusBadRequest {
		t.Fatalf("expected 400 rejecting unknown field level on POST /roles, got %d %s", w.Code, w.Body.String())
	}
	if w := doJSON(adminR, http.MethodPost, "/api/v1/auth/tokens", map[string]any{
		"name":        "inject-level-tok",
		"level":       0,
		"permissions": []string{"releases:sync"},
	}, nil, rootCookies); w.Code != http.StatusBadRequest {
		t.Fatalf("expected 400 rejecting unknown field level on POST /auth/tokens, got %d %s", w.Code, w.Body.String())
	}

	createRole := func(name string, cookies []*http.Cookie) user.Role {
		w := doJSON(adminR, http.MethodPost, "/api/v1/roles", map[string]any{
			"name":        name,
			"permissions": iamPerms,
		}, nil, cookies)
		if w.Code != http.StatusCreated {
			t.Fatalf("create role %s: %d %s", name, w.Code, w.Body.String())
		}
		if bytes.Contains(w.Body.Bytes(), []byte(`"level"`)) {
			t.Fatalf("POST /roles must not leak level: %s", w.Body.String())
		}
		var ro user.Role
		_ = json.Unmarshal(w.Body.Bytes(), &ro)
		return ro
	}
	createUser := func(username, role string, cookies []*http.Cookie) user.User {
		w := doJSON(adminR, http.MethodPost, "/api/v1/users", map[string]any{
			"username": username,
			"password": "Password123!",
			"role":     role,
		}, nil, cookies)
		if w.Code != http.StatusCreated {
			t.Fatalf("create user %s: %d %s", username, w.Code, w.Body.String())
		}
		var u user.User
		_ = json.Unmarshal(w.Body.Bytes(), &u)
		return u
	}
	loginUser := func(username string) []*http.Cookie {
		w := doJSON(adminR, http.MethodPost, "/api/v1/auth/login", map[string]string{
			"username": username,
			"password": "Password123!",
		}, nil, nil)
		if w.Code != http.StatusOK {
			t.Fatalf("login %s: %d %s", username, w.Code, w.Body.String())
		}
		return w.Result().Cookies()
	}

	// Delegation tree: L0 -> sub-admin (L1) -> team-lead (L2) -> junior-op (L3).
	subAdminRole := createRole("sub-admin", rootCookies)
	l1a := createUser("l1-alice", "sub-admin", rootCookies)
	l1b := createUser("l1-bob", "sub-admin", rootCookies)
	l1aCookies := loginUser("l1-alice")

	_ = createRole("team-lead", l1aCookies)
	l2 := createUser("l2-carol", "team-lead", l1aCookies)
	l2Cookies := loginUser("l2-carol")

	_ = createRole("junior-op", l2Cookies)
	l3 := createUser("l3-dave", "junior-op", l2Cookies)

	wL2Users := doJSON(adminR, http.MethodGet, "/api/v1/users", nil, nil, l2Cookies)
	var l2Users struct {
		Items []user.User `json:"items"`
	}
	_ = json.Unmarshal(wL2Users.Body.Bytes(), &l2Users)
	seen := map[string]bool{}
	manageable := map[string]bool{}
	for _, u := range l2Users.Items {
		seen[u.Username] = true
		manageable[u.Username] = u.Manageable
	}
	if seen["admin"] || seen["l1-alice"] || seen["l1-bob"] {
		t.Fatalf("L2 user must not see L0 or L1 users, got %v", seen)
	}
	if !seen["l2-carol"] || !seen["l3-dave"] || manageable["l2-carol"] || !manageable["l3-dave"] {
		t.Fatalf("unexpected L2 visibility/manageable: seen=%v manageable=%v", seen, manageable)
	}

	if w := doJSON(adminR, http.MethodDelete, "/api/v1/users/"+l1a.ID, nil, nil, l2Cookies); w.Code != http.StatusForbidden {
		t.Fatalf("L2 must not delete L1 user: got %d", w.Code)
	}
	if w := doJSON(adminR, http.MethodDelete, "/api/v1/users/"+l1b.ID, nil, nil, l1aCookies); w.Code != http.StatusForbidden {
		t.Fatalf("L1 must not delete L1 peer: got %d", w.Code)
	}
	if w := doJSON(adminR, http.MethodPut, "/api/v1/roles/"+subAdminRole.ID, map[string]any{
		"name":        "sub-admin",
		"permissions": []string{"releases:sync"},
	}, nil, l1aCookies); w.Code != http.StatusForbidden {
		t.Fatalf("L1 must not modify same-level role: got %d", w.Code)
	}

	wRootTok := doJSON(adminR, http.MethodPost, "/api/v1/auth/tokens", map[string]any{
		"name":        "l1-infra-sync",
		"permissions": []string{"releases:sync"},
	}, nil, rootCookies)
	if wRootTok.Code != http.StatusCreated {
		t.Fatalf("mint L1 token from L0: %d %s", wRootTok.Code, wRootTok.Body.String())
	}
	if bytes.Contains(wRootTok.Body.Bytes(), []byte(`"level"`)) {
		t.Fatalf("POST /auth/tokens must not leak level: %s", wRootTok.Body.String())
	}
	var rootTokResp struct {
		Token user.APIToken `json:"token"`
	}
	_ = json.Unmarshal(wRootTok.Body.Bytes(), &rootTokResp)

	if w := doJSON(adminR, http.MethodDelete, "/api/v1/auth/tokens/"+rootTokResp.Token.ID, nil, nil, l1aCookies); w.Code != http.StatusForbidden {
		t.Fatalf("L1 must not revoke L1 token created by L0: got %d", w.Code)
	}
	wL2Tok := doJSON(adminR, http.MethodPost, "/api/v1/auth/tokens", map[string]any{
		"name":        "l3-worker-tok",
		"permissions": []string{"releases:sync"},
	}, nil, l2Cookies)
	if wL2Tok.Code != http.StatusCreated {
		t.Fatalf("L2 mint L3 token: %d %s", wL2Tok.Code, wL2Tok.Body.String())
	}
	var l2TokResp struct {
		Token user.APIToken `json:"token"`
	}
	_ = json.Unmarshal(wL2Tok.Body.Bytes(), &l2TokResp)
	if w := doJSON(adminR, http.MethodDelete, "/api/v1/auth/tokens/"+l2TokResp.Token.ID, nil, nil, l1aCookies); w.Code != http.StatusNoContent {
		t.Fatalf("L1 grandparent should revoke L3 token: got %d", w.Code)
	}

	// Grandparent L1 can delete L3 grandchild directly, and also L2 child.
	if w := doJSON(adminR, http.MethodDelete, "/api/v1/users/"+l3.ID, nil, nil, l1aCookies); w.Code != http.StatusNoContent {
		t.Fatalf("L1 grandparent should delete L3 grandchild: got %d %s", w.Code, w.Body.String())
	}
	if w := doJSON(adminR, http.MethodDelete, "/api/v1/users/"+l2.ID, nil, nil, l1aCookies); w.Code != http.StatusNoContent {
		t.Fatalf("L1 should delete L2 subordinate: got %d %s", w.Code, w.Body.String())
	}
}

func TestZeroTrustDBSealedEnvelopes(t *testing.T) {
	ctx := context.Background()
	store, err := db.Open(ctx, "", ":memory:")
	if err != nil {
		t.Fatalf("db.Open: %v", err)
	}
	t.Cleanup(store.Close)

	// Missing secret key must fail fast (no insecure fallback).
	if err := auth.NewRepository(store, secretbox.New("")).EnsureAdminRole(ctx); err == nil {
		t.Fatalf("expected EnsureAdminRole to fail when secret key is empty")
	}

	keyV1 := secretbox.New("zero-trust-master-key-v1")
	authRepo := auth.NewRepository(store, keyV1)
	authSvc := auth.NewService(authRepo, auth.Options{
		SessionTTL:            time.Hour,
		Secrets:               keyV1,
		DisableLoginRateLimit: true,
	})
	if err := authSvc.Bootstrap(ctx, "admin", "admin-pass-123"); err != nil {
		t.Fatalf("bootstrap: %v", err)
	}

	// Legacy plaintext tables must be completely dropped.
	for _, legacy := range []string{"roles", "role_permissions", "users", "user_roles", "api_tokens", "oidc_providers", "sessions", "user_identities"} {
		var name string
		if err := store.QueryRow(ctx, `SELECT name FROM sqlite_master WHERE type='table' AND name = ?`, legacy).Scan(&name); err == nil {
			t.Fatalf("legacy plaintext table %q must be dropped", legacy)
		}
	}

	// Raw sealed blobs must contain zero plaintext and use UUIDv7 IDs.
	rows, err := store.Query(ctx, `SELECT id, name_idx, payload FROM iam_roles`)
	if err != nil {
		t.Fatalf("query iam_roles: %v", err)
	}
	type rawRow struct {
		id      string
		payload []byte
	}
	var roleRows []rawRow
	for rows.Next() {
		var id, idx string
		var payload []byte
		if err := rows.Scan(&id, &idx, &payload); err != nil {
			t.Fatalf("scan iam_roles: %v", err)
		}
		if len(id) != 36 || id[14] != '7' {
			t.Fatalf("expected UUIDv7 id in iam_roles, got %q", id)
		}
		if bytes.Contains(payload, []byte("admin")) || bytes.Contains(payload, []byte("releases:sync")) {
			t.Fatalf("iam_roles payload leaked plaintext!")
		}
		roleRows = append(roleRows, rawRow{id: id, payload: payload})
	}
	_ = rows.Close()
	if len(roleRows) < 2 {
		t.Fatalf("expected seeded roles, got %d", len(roleRows))
	}

	// Cross-row blob swap attack must fail AAD authentication.
	if _, err := user.OpenRecord[user.RoleRecord](keyV1, user.TableRoles, roleRows[1].id, roleRows[0].payload); err == nil {
		t.Fatalf("expected cross-row AAD swap attack to fail")
	}

	// Rotate master key and verify login + lookup work with new-key-only box.
	rotBox := secretbox.NewWithFallbacks("zero-trust-master-key-v2", []string{"zero-trust-master-key-v1"})
	tx, err := store.Begin(ctx)
	if err != nil {
		t.Fatalf("begin rekey: %v", err)
	}
	stats, err := user.RekeyIAM(ctx, tx, rotBox)
	if err != nil {
		_ = tx.Rollback()
		t.Fatalf("RekeyIAM: %v", err)
	}
	if err := tx.Commit(); err != nil {
		t.Fatalf("commit rekey: %v", err)
	}
	if stats.Roles < 6 || stats.Users < 1 {
		t.Fatalf("expected rekeyed IAM rows, got %+v", stats)
	}

	keyV2Only := secretbox.New("zero-trust-master-key-v2")
	authRepoV2 := auth.NewRepository(store, keyV2Only)
	u, _, err := authRepoV2.FindUserByUsername(ctx, "admin")
	if err != nil || u == nil || u.Username != "admin" || u.Role != "admin" {
		t.Fatalf("expected admin lookup under v2-only key after rekey, got u=%+v err=%v", u, err)
	}
}
