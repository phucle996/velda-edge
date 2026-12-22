package user_test

import (
	"bytes"
	"context"
	"crypto/hmac"
	"crypto/sha1"
	"encoding/base32"
	"encoding/binary"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"net/url"
	"testing"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/middleware"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	"github.com/phucle/velda-edge/control-plane/internal/user"
	"github.com/phucle/velda-edge/control-plane/internal/user/account"
	"github.com/phucle/velda-edge/control-plane/internal/user/auth"
	"github.com/phucle/velda-edge/control-plane/internal/user/rbac"
)

func setupAccountTest(t *testing.T) *gin.Engine {
	t.Helper()
	gin.SetMode(gin.TestMode)
	ctx := context.Background()

	store, err := db.Open(ctx, "", ":memory:")
	if err != nil {
		t.Fatalf("db.Open: %v", err)
	}
	t.Cleanup(store.Close)

	secrets := secretbox.New("test-secret-key-32-bytes-minimum")
	authRepo := auth.NewRepository(store, secrets)
	authSvc := auth.NewService(authRepo, auth.Options{
		SessionTTL:            time.Hour,
		DisableLoginRateLimit: true,
	})
	if err := authSvc.Bootstrap(ctx, "admin", "admin-pass-123"); err != nil {
		t.Fatalf("bootstrap: %v", err)
	}
	mw := middleware.Set{
		Admin: authSvc.AdminMiddleware(),
		Sync:  authSvc.SyncMiddleware(),
		Perm:  authSvc.RequirePermissions,
	}
	r := gin.New()
	v1 := r.Group("/api/v1")
	auth.RegisterRoutes(v1, authSvc, mw)
	rbac.RegisterRoutes(v1, rbac.NewService(rbac.NewRepository(store, secrets), authSvc), mw, authSvc.RequireAnyPermission)
	account.RegisterRoutes(v1, account.NewService(account.NewRepository(store, secrets), authSvc), mw)
	return r
}

func totpCodeNow(t *testing.T, secret string) string {
	t.Helper()
	key, err := base32.StdEncoding.WithPadding(base32.NoPadding).DecodeString(secret)
	if err != nil {
		t.Fatalf("decode base32: %v", err)
	}
	var msg [8]byte
	binary.BigEndian.PutUint64(msg[:], uint64(time.Now().UTC().Unix()/30))
	mac := hmac.New(sha1.New, key)
	_, _ = mac.Write(msg[:])
	sum := mac.Sum(nil)
	off := sum[len(sum)-1] & 0x0f
	code := (binary.BigEndian.Uint32(sum[off:off+4]) & 0x7fffffff) % 1_000_000
	return fmt.Sprintf("%06d", code)
}

func TestProfileAvatarSessionsAnd2FA(t *testing.T) {
	r := setupAccountTest(t)

	w1 := doJSON(r, http.MethodPost, "/api/v1/auth/login", map[string]any{
		"username": "admin",
		"password": "admin-pass-123",
	}, nil, nil)
	if w1.Code != http.StatusOK {
		t.Fatalf("login 1: %d %s", w1.Code, w1.Body.String())
	}
	c1 := w1.Result().Cookies()

	w2 := doJSON(r, http.MethodPost, "/api/v1/auth/login", map[string]any{
		"username": "admin",
		"password": "admin-pass-123",
	}, nil, nil)
	if w2.Code != http.StatusOK {
		t.Fatalf("login 2: %d", w2.Code)
	}
	c2 := w2.Result().Cookies()

	wProf := doJSON(r, http.MethodPut, "/api/v1/auth/me/profile", map[string]any{
		"first_name": "Phuc",
		"last_name":  "Le",
		"email":      "phuc@velda.dev",
		"phone":      "+84900000000",
		"department": "Edge Platform",
		"bio":        "Systems engineer",
	}, nil, c1)
	if wProf.Code != http.StatusOK {
		t.Fatalf("update profile: %d %s", wProf.Code, wProf.Body.String())
	}

	// Minimal valid PNG header + IHDR bytes recognized by http.DetectContentType.
	pngBytes := []byte("\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x02\x00\x00\x00\x90wS\xde")
	reqAv := httptest.NewRequest(http.MethodPut, "/api/v1/auth/me/avatar", bytes.NewReader(pngBytes))
	for _, ck := range c1 {
		reqAv.AddCookie(ck)
	}
	wAv := httptest.NewRecorder()
	r.ServeHTTP(wAv, reqAv)
	if wAv.Code != http.StatusOK {
		t.Fatalf("upload avatar: %d %s", wAv.Code, wAv.Body.String())
	}
	if wGet := doJSON(r, http.MethodGet, "/api/v1/auth/me/avatar", nil, nil, c1); wGet.Code != http.StatusOK || !bytes.Equal(wGet.Body.Bytes(), pngBytes) {
		t.Fatalf("get avatar: %d len=%d", wGet.Code, wGet.Body.Len())
	}

	wSess := doJSON(r, http.MethodGet, "/api/v1/auth/me/sessions", nil, nil, c1)
	if wSess.Code != http.StatusOK {
		t.Fatalf("list sessions: %d", wSess.Code)
	}
	var sessResp struct {
		Items []account.SessionInfo `json:"items"`
	}
	_ = json.Unmarshal(wSess.Body.Bytes(), &sessResp)
	if len(sessResp.Items) != 2 {
		t.Fatalf("expected 2 active sessions, got %d", len(sessResp.Items))
	}

	if wRev := doJSON(r, http.MethodPost, "/api/v1/auth/me/sessions/revoke-others", nil, nil, c1); wRev.Code != http.StatusOK {
		t.Fatalf("revoke others: %d %s", wRev.Code, wRev.Body.String())
	}
	if wCheck := doJSON(r, http.MethodGet, "/api/v1/auth/me", nil, nil, c2); wCheck.Code != http.StatusUnauthorized {
		t.Fatalf("expected revoked session c2 to return 401, got %d", wCheck.Code)
	}

	wSetup := doJSON(r, http.MethodPost, "/api/v1/auth/me/2fa/setup", nil, nil, c1)
	if wSetup.Code != http.StatusOK {
		t.Fatalf("2fa setup: %d %s", wSetup.Code, wSetup.Body.String())
	}
	var setupResp struct {
		Secret string `json:"secret"`
	}
	_ = json.Unmarshal(wSetup.Body.Bytes(), &setupResp)

	confirmCode := totpCodeNow(t, setupResp.Secret)
	wConfirm := doJSON(r, http.MethodPost, "/api/v1/auth/me/2fa/confirm", map[string]any{
		"code": confirmCode,
	}, nil, c1)
	if wConfirm.Code != http.StatusOK {
		t.Fatalf("2fa confirm: %d %s", wConfirm.Code, wConfirm.Body.String())
	}
	var confirmResp struct {
		RecoveryCodes []string `json:"recovery_codes"`
	}
	_ = json.Unmarshal(wConfirm.Body.Bytes(), &confirmResp)
	if len(confirmResp.RecoveryCodes) != 8 {
		t.Fatalf("expected 8 recovery codes, got %d", len(confirmResp.RecoveryCodes))
	}

	wLoginMFA := doJSON(r, http.MethodPost, "/api/v1/auth/login", map[string]any{
		"username": "admin",
		"password": "admin-pass-123",
	}, nil, nil)
	var mfaResp struct {
		MFARequired bool   `json:"mfa_required"`
		MFAToken    string `json:"mfa_token"`
	}
	_ = json.Unmarshal(wLoginMFA.Body.Bytes(), &mfaResp)
	if !mfaResp.MFARequired || mfaResp.MFAToken == "" {
		t.Fatalf("expected mfa challenge, got %s", wLoginMFA.Body.String())
	}

	wVerify := doJSON(r, http.MethodPost, "/api/v1/auth/login/mfa", map[string]any{
		"mfa_token": mfaResp.MFAToken,
		"code":      confirmResp.RecoveryCodes[0],
	}, nil, nil)
	if wVerify.Code != http.StatusOK {
		t.Fatalf("mfa verify with recovery code: %d %s", wVerify.Code, wVerify.Body.String())
	}

	if wReplay := doJSON(r, http.MethodPost, "/api/v1/auth/me/2fa/disable", map[string]any{
		"current_password": "admin-pass-123",
		"code":             confirmCode,
	}, nil, c1); wReplay.Code != http.StatusUnauthorized {
		t.Fatalf("expected TOTP replay within same step to be rejected, got %d %s", wReplay.Code, wReplay.Body.String())
	}

	if wDis := doJSON(r, http.MethodPost, "/api/v1/auth/me/2fa/disable", map[string]any{
		"current_password": "admin-pass-123",
		"code":             confirmResp.RecoveryCodes[1],
	}, nil, c1); wDis.Code != http.StatusNoContent {
		t.Fatalf("disable 2fa: %d %s", wDis.Code, wDis.Body.String())
	}
}

func TestOIDCStrictExplicitLinkAndLogin(t *testing.T) {
	t.Setenv("VELDA_ALLOW_PRIVATE_UPSTREAMS", "1")
	r := setupAccountTest(t)
	wLoginAdmin := doJSON(r, http.MethodPost, "/api/v1/auth/login", map[string]string{
		"username": "admin",
		"password": "admin-pass-123",
	}, nil, nil)
	if wLoginAdmin.Code != http.StatusOK {
		t.Fatalf("admin login: %d %s", wLoginAdmin.Code, wLoginAdmin.Body.String())
	}
	wTok := doJSON(r, http.MethodPost, "/api/v1/auth/tokens", map[string]any{
		"name":        "test-admin",
		"permissions": user.AllPermissions,
	}, nil, wLoginAdmin.Result().Cookies())
	if wTok.Code != http.StatusCreated {
		t.Fatalf("create admin token: %d %s", wTok.Code, wTok.Body.String())
	}
	var tokResp struct {
		APIKey    string `json:"api_key"`
		APISecret string `json:"api_secret"`
	}
	_ = json.Unmarshal(wTok.Body.Bytes(), &tokResp)
	adminHdr := map[string]string{
		user.HeaderAPIKey:    tokResp.APIKey,
		user.HeaderAPISecret: tokResp.APISecret,
	}

	var idp *httptest.Server
	idp = httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, req *http.Request) {
		switch req.URL.Path {
		case "/.well-known/openid-configuration":
			_ = json.NewEncoder(w).Encode(map[string]any{
				"authorization_endpoint": idp.URL + "/authorize",
				"token_endpoint":         idp.URL + "/token",
				"userinfo_endpoint":      idp.URL + "/userinfo",
			})
		case "/token":
			_ = json.NewEncoder(w).Encode(map[string]any{"access_token": "mock-access-tok"})
		case "/userinfo":
			_ = json.NewEncoder(w).Encode(map[string]any{
				"sub":   "oidc-sub-42",
				"email": "admin@corp.example",
				"name":  "Corp Admin",
			})
		default:
			w.WriteHeader(http.StatusNotFound)
		}
	}))
	t.Cleanup(idp.Close)

	wProv := doJSON(r, http.MethodPost, "/api/v1/oidc/providers", map[string]any{
		"slug":          "corp-sso",
		"name":          "Corp SSO",
		"provider_type": "oidc",
		"issuer_url":    idp.URL,
		"client_id":     "velda-client",
		"client_secret": "top-secret",
	}, adminHdr, nil)
	if wProv.Code != http.StatusCreated {
		t.Fatalf("create provider: %d %s", wProv.Code, wProv.Body.String())
	}

	// Attempt login before linking -> must fail strictly with auth_error redirect.
	wStartLogin := doJSON(r, http.MethodGet, "/api/v1/auth/oidc/corp-sso/login", nil, nil, nil)
	if wStartLogin.Code != http.StatusFound {
		t.Fatalf("start login: %d", wStartLogin.Code)
	}
	u1, _ := url.Parse(wStartLogin.Header().Get("Location"))
	wCBUnlinked := doJSON(r, http.MethodGet, "/api/v1/auth/oidc/corp-sso/callback?code=abc&state="+url.QueryEscape(u1.Query().Get("state")), nil, nil, wStartLogin.Result().Cookies())
	if wCBUnlinked.Code != http.StatusFound || !bytes.Contains([]byte(wCBUnlinked.Header().Get("Location")), []byte("auth_error=")) {
		t.Fatalf("expected unlinked OIDC login to fail with auth_error, got %d loc=%q", wCBUnlinked.Code, wCBUnlinked.Header().Get("Location"))
	}

	// Sign in with password, link OIDC identity, then sign in via OIDC.
	wLogin := doJSON(r, http.MethodPost, "/api/v1/auth/login", map[string]any{
		"username": "admin",
		"password": "admin-pass-123",
	}, nil, nil)
	cookies := wLogin.Result().Cookies()

	wStartLink := doJSON(r, http.MethodGet, "/api/v1/auth/oidc/corp-sso/link", nil, nil, cookies)
	if wStartLink.Code != http.StatusFound {
		t.Fatalf("start link: %d", wStartLink.Code)
	}
	u2, _ := url.Parse(wStartLink.Header().Get("Location"))
	linkCookies := append(append([]*http.Cookie{}, cookies...), wStartLink.Result().Cookies()...)
	wCBLink := doJSON(r, http.MethodGet, "/api/v1/auth/oidc/corp-sso/callback?code=abc&state="+url.QueryEscape(u2.Query().Get("state")), nil, nil, linkCookies)
	if wCBLink.Code != http.StatusFound || !bytes.Contains([]byte(wCBLink.Header().Get("Location")), []byte("linked=")) {
		t.Fatalf("expected linked redirect, got %d loc=%q", wCBLink.Code, wCBLink.Header().Get("Location"))
	}

	// Now OIDC login succeeds and issues a valid session cookie (and rejects missing state cookie).
	wStartLogin2 := doJSON(r, http.MethodGet, "/api/v1/auth/oidc/corp-sso/login", nil, nil, nil)
	u3, _ := url.Parse(wStartLogin2.Header().Get("Location"))
	wCBNoCookie := doJSON(r, http.MethodGet, "/api/v1/auth/oidc/corp-sso/callback?code=abc&state="+url.QueryEscape(u3.Query().Get("state")), nil, nil, nil)
	if wCBNoCookie.Code != http.StatusFound || !bytes.Contains([]byte(wCBNoCookie.Header().Get("Location")), []byte("auth_error=")) {
		t.Fatalf("expected OIDC callback without state cookie to fail, got %d loc=%q", wCBNoCookie.Code, wCBNoCookie.Header().Get("Location"))
	}
	wCBLogin := doJSON(r, http.MethodGet, "/api/v1/auth/oidc/corp-sso/callback?code=abc&state="+url.QueryEscape(u3.Query().Get("state")), nil, nil, wStartLogin2.Result().Cookies())
	if wCBLogin.Code != http.StatusFound || wCBLogin.Header().Get("Location") != "/" {
		t.Fatalf("expected OIDC login redirect to /, got %d loc=%q", wCBLogin.Code, wCBLogin.Header().Get("Location"))
	}
	oidcCookies := wCBLogin.Result().Cookies()
	if wMe := doJSON(r, http.MethodGet, "/api/v1/auth/me", nil, nil, oidcCookies); wMe.Code != http.StatusOK {
		t.Fatalf("expected /me 200 with OIDC session cookie, got %d", wMe.Code)
	}
}
