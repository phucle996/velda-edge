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

	authRepo := auth.NewRepository(store)
	authSvc := auth.NewService(authRepo, auth.Options{
		SessionTTL:            time.Hour,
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
	rbac.RegisterRoutes(v1, rbac.NewService(rbac.NewRepository(store), nil, authSvc), mw, authSvc.RequireAnyPermission)
	account.RegisterRoutes(v1, account.NewService(account.NewRepository(store), nil, authSvc), mw)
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
	if bytes.Contains(wList.Body.Bytes(), []byte(`"permissions"`)) {
		t.Fatalf("GET /users must not leak permissions: %s", wList.Body.String())
	}
	var listResp struct {
		Items []user.User `json:"items"`
	}
	_ = json.Unmarshal(wList.Body.Bytes(), &listResp)
	var adminID string
	for _, u := range listResp.Items {
		if u.Username == "admin" {
			adminID = u.ID
			if u.RoleLevel == nil || *u.RoleLevel != 0 {
				t.Fatalf("expected root user level=0, got %v", u.RoleLevel)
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
	if bytes.Contains(wRoles.Body.Bytes(), []byte(`"permissions"`)) {
		t.Fatalf("GET /roles must not leak permissions: %s", wRoles.Body.String())
	}
	var rolesResp struct {
		Items []user.Role `json:"items"`
	}
	_ = json.Unmarshal(wRoles.Body.Bytes(), &rolesResp)
	for _, r := range rolesResp.Items {
		if r.Name == "admin" && (r.Level != 0 || r.Assignable) {
			t.Fatalf("expected admin role level=0 assignable=false, got level=%d assignable=%v", r.Level, r.Assignable)
		}
	}
	if w := doJSON(adminR, http.MethodPost, "/api/v1/roles", map[string]any{
		"name":        "shadow-king",
		"level":       0,
		"permissions": []string{"releases:sync"},
	}, nil, rootCookies); w.Code != http.StatusForbidden {
		t.Fatalf("expected 403 creating level 0 role even by L0, got %d %s", w.Code, w.Body.String())
	}
	if w := doJSON(adminR, http.MethodPost, "/api/v1/auth/tokens", map[string]any{
		"name":        "shadow-king-tok",
		"level":       0,
		"permissions": []string{"releases:sync"},
	}, nil, rootCookies); w.Code != http.StatusForbidden {
		t.Fatalf("expected 403 creating level 0 token even by L0, got %d %s", w.Code, w.Body.String())
	}
	if w := doJSON(adminR, http.MethodPut, "/api/v1/roles/role_admin", map[string]any{
		"name":        "admin",
		"description": "hacked",
		"permissions": []string{"releases:sync"},
	}, nil, rootCookies); w.Code != http.StatusForbidden {
		t.Fatalf("expected 403 updating L0 role, got %d %s", w.Code, w.Body.String())
	}
	if w := doJSON(adminR, http.MethodDelete, "/api/v1/roles/role_admin", nil, nil, rootCookies); w.Code != http.StatusForbidden {
		t.Fatalf("expected 403 deleting L0 role, got %d %s", w.Code, w.Body.String())
	}
	if w := doJSON(adminR, http.MethodPut, "/api/v1/roles/role_viewer", map[string]any{
		"name":        "viewer",
		"description": "custom viewer",
		"permissions": []string{"releases:sync"},
	}, adminHdr, nil); w.Code != http.StatusOK {
		t.Fatalf("expected 200 updating viewer role from L1 token, got %d %s", w.Code, w.Body.String())
	}
	if w := doJSON(adminR, http.MethodDelete, "/api/v1/roles/role_viewer", nil, adminHdr, nil); w.Code != http.StatusNoContent {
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

	iamPerms := []string{
		"users:read", "users:create", "users:update", "users:delete",
		"roles:read", "roles:create", "roles:update", "roles:delete", "roles:assign",
		"tokens:create", "tokens:delete", "releases:sync",
	}
	for _, spec := range []struct {
		name  string
		level int
	}{
		{"sub-admin", 1},
		{"team-lead", 2},
		{"junior-op", 3},
	} {
		if w := doJSON(adminR, http.MethodPost, "/api/v1/roles", map[string]any{
			"name":        spec.name,
			"level":       spec.level,
			"permissions": iamPerms,
		}, nil, rootCookies); w.Code != http.StatusCreated {
			t.Fatalf("create role %s: %d %s", spec.name, w.Code, w.Body.String())
		}
	}

	createUser := func(username, role string) user.User {
		w := doJSON(adminR, http.MethodPost, "/api/v1/users", map[string]any{
			"username": username,
			"password": "Password123!",
			"role":     role,
		}, nil, rootCookies)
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

	l1a := createUser("l1-alice", "sub-admin")
	l1b := createUser("l1-bob", "sub-admin")
	l2 := createUser("l2-carol", "team-lead")
	l3 := createUser("l3-dave", "junior-op")

	l1aCookies := loginUser("l1-alice")
	l2Cookies := loginUser("l2-carol")

	wL2Users := doJSON(adminR, http.MethodGet, "/api/v1/users", nil, nil, l2Cookies)
	var l2Users struct {
		Items []user.User `json:"items"`
	}
	_ = json.Unmarshal(wL2Users.Body.Bytes(), &l2Users)
	seen := map[string]bool{}
	for _, u := range l2Users.Items {
		seen[u.Username] = true
	}
	if seen["admin"] || seen["l1-alice"] || seen["l1-bob"] {
		t.Fatalf("L2 user must not see L0 or L1 users, got %v", seen)
	}
	if !seen["l2-carol"] || !seen["l3-dave"] {
		t.Fatalf("L2 user should see L2 peers and L3 subordinates, got %v", seen)
	}

	if w := doJSON(adminR, http.MethodDelete, "/api/v1/users/"+l1a.ID, nil, nil, l2Cookies); w.Code != http.StatusForbidden {
		t.Fatalf("L2 must not delete L1 user: got %d", w.Code)
	}
	if w := doJSON(adminR, http.MethodDelete, "/api/v1/users/"+l1b.ID, nil, nil, l1aCookies); w.Code != http.StatusForbidden {
		t.Fatalf("L1 must not delete L1 peer: got %d", w.Code)
	}
	if w := doJSON(adminR, http.MethodPost, "/api/v1/roles", map[string]any{
		"name":        "peer-role",
		"level":       1,
		"permissions": []string{"releases:sync"},
	}, nil, l1aCookies); w.Code != http.StatusForbidden {
		t.Fatalf("L1 must not create L1 role: got %d", w.Code)
	}
	if w := doJSON(adminR, http.MethodPut, "/api/v1/roles/role_junior-op", map[string]any{
		"name":        "junior-op",
		"level":       2,
		"permissions": []string{"releases:sync"},
	}, nil, l2Cookies); w.Code != http.StatusForbidden {
		t.Fatalf("L2 must not promote L3 role to L2: got %d", w.Code)
	}

	wRootTok := doJSON(adminR, http.MethodPost, "/api/v1/auth/tokens", map[string]any{
		"name":        "l1-infra-sync",
		"permissions": []string{"releases:sync"},
	}, nil, rootCookies)
	if wRootTok.Code != http.StatusCreated {
		t.Fatalf("mint L1 token from L0: %d %s", wRootTok.Code, wRootTok.Body.String())
	}
	var rootTokResp struct {
		Token user.APIToken `json:"token"`
	}
	_ = json.Unmarshal(wRootTok.Body.Bytes(), &rootTokResp)
	if rootTokResp.Token.Level != 1 {
		t.Fatalf("expected default token level=1 for L0 creator, got %d", rootTokResp.Token.Level)
	}

	if w := doJSON(adminR, http.MethodDelete, "/api/v1/auth/tokens/"+rootTokResp.Token.ID, nil, nil, l1aCookies); w.Code != http.StatusForbidden {
		t.Fatalf("L1 must not revoke L1 token created by L0: got %d", w.Code)
	}
	if w := doJSON(adminR, http.MethodPost, "/api/v1/auth/tokens", map[string]any{
		"name":        "l2-trying-l2",
		"level":       2,
		"permissions": []string{"releases:sync"},
	}, nil, l2Cookies); w.Code != http.StatusForbidden {
		t.Fatalf("L2 must not mint L2 token: got %d", w.Code)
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
	if l2TokResp.Token.Level != 3 {
		t.Fatalf("expected default token level=3 for L2 creator, got %d", l2TokResp.Token.Level)
	}
	if w := doJSON(adminR, http.MethodDelete, "/api/v1/auth/tokens/"+l2TokResp.Token.ID, nil, nil, l2Cookies); w.Code != http.StatusNoContent {
		t.Fatalf("L2 should revoke L3 token: got %d", w.Code)
	}

	if w := doJSON(adminR, http.MethodDelete, "/api/v1/users/"+l3.ID, nil, nil, l2Cookies); w.Code != http.StatusNoContent {
		t.Fatalf("L2 should delete L3 subordinate: got %d %s", w.Code, w.Body.String())
	}
	if w := doJSON(adminR, http.MethodDelete, "/api/v1/users/"+l2.ID, nil, nil, l1aCookies); w.Code != http.StatusNoContent {
		t.Fatalf("L1 should delete L2 subordinate: got %d %s", w.Code, w.Body.String())
	}
}
