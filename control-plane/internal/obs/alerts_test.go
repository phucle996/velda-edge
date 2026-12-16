package obs

import (
	"context"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/hmac"
	"crypto/rand"
	"crypto/sha256"
	"crypto/x509"
	"crypto/x509/pkix"
	"encoding/hex"
	"encoding/json"
	"encoding/pem"
	"io"
	"math/big"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
)

func makeSelfSignedCertPEM(t *testing.T, notAfter time.Time) string {
	t.Helper()
	priv, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	if err != nil {
		t.Fatalf("generate key: %v", err)
	}
	tmpl := &x509.Certificate{
		SerialNumber: big.NewInt(1),
		Subject:      pkix.Name{CommonName: "edge.velda.test"},
		DNSNames:     []string{"edge.velda.test"},
		NotBefore:    time.Now().Add(-time.Hour),
		NotAfter:     notAfter,
	}
	der, err := x509.CreateCertificate(rand.Reader, tmpl, tmpl, &priv.PublicKey, priv)
	if err != nil {
		t.Fatalf("create cert: %v", err)
	}
	return string(pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: der}))
}

func TestAlertsSeedSecretsAndLifecycle(t *testing.T) {
	t.Setenv("VELDA_ALLOW_PRIVATE_UPSTREAMS", "1")
	ctx := context.Background()
	store, err := db.Open(ctx, "", filepath.Join(t.TempDir(), "alerts.db"))
	if err != nil {
		t.Fatalf("db.Open: %v", err)
	}
	defer store.Close()

	box := secretbox.New("0123456789abcdef0123456789abcdef")
	svc := NewService(store, box)

	// 1. Built-in rule seeding is idempotent.
	if err := svc.alerts.SeedBuiltinRules(ctx); err != nil {
		t.Fatalf("SeedBuiltinRules #1: %v", err)
	}
	if err := svc.alerts.SeedBuiltinRules(ctx); err != nil {
		t.Fatalf("SeedBuiltinRules #2: %v", err)
	}
	rules, err := svc.alerts.ListRules(ctx)
	if err != nil {
		t.Fatalf("ListRules: %v", err)
	}
	if len(rules) != len(BuiltinAlertRules()) {
		t.Fatalf("expected %d builtin rules, got %d", len(BuiltinAlertRules()), len(rules))
	}

	// 2. Webhook receiver verifying HMAC signature.
	const signingSecret = "velda-hmac-secret-2026"
	var mu sync.Mutex
	var received []alertNotification
	var sigValid []bool
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		body, _ := io.ReadAll(r.Body)
		mac := hmac.New(sha256.New, []byte(signingSecret))
		_, _ = mac.Write(body)
		expectedSig := "sha256=" + hex.EncodeToString(mac.Sum(nil))
		var note alertNotification
		_ = json.Unmarshal(body, &note)
		mu.Lock()
		received = append(received, note)
		sigValid = append(sigValid, hmac.Equal([]byte(r.Header.Get("X-Velda-Signature")), []byte(expectedSig)))
		mu.Unlock()
		w.WriteHeader(http.StatusOK)
	}))
	defer srv.Close()

	// 3. Create channel and verify ZERO secrets appear in API view JSON.
	ch, err := svc.alerts.UpsertChannel(ctx, AlertChannelInput{
		ID:   "ops-webhook",
		Name: "Ops Webhook",
		Kind: AlertChannelWebhook,
		Secrets: map[string]string{
			"webhook_url":    srv.URL + "/secret-path-token",
			"signing_secret": signingSecret,
		},
	}, false)
	if err != nil {
		t.Fatalf("UpsertChannel: %v", err)
	}
	viewBytes, _ := json.Marshal(ch)
	viewJSON := string(viewBytes)
	if strings.Contains(viewJSON, "secret-path-token") || strings.Contains(viewJSON, signingSecret) || strings.Contains(viewJSON, srv.URL) {
		t.Fatalf("channel view leaked secret data: %s", viewJSON)
	}
	if len(ch.ConfiguredSecrets) != 2 {
		t.Fatalf("expected 2 configured secret keys, got %v", ch.ConfiguredSecrets)
	}

	// 4. Attach channel to builtin-tls-cert-expiring, insert expiring TLS cert -> FIRING -> renew -> RESOLVED.
	_, err = svc.alerts.UpsertRule(ctx, AlertRuleInput{
		ID:              "builtin-tls-cert-expiring",
		Name:            "TLS Certificate Expiring Soon (< 14 days)",
		Source:          AlertSourceTLSCert,
		Operator:        "lt",
		Threshold:       14,
		EvalIntervalSec: 60,
		ForDurationSec:  0,
		CooldownSec:     300,
		Severity:        "warning",
		ChannelIDs:      []string{"ops-webhook"},
	}, true)
	if err != nil {
		t.Fatalf("attach channel to rule: %v", err)
	}

	expiringPEM := makeSelfSignedCertPEM(t, time.Now().Add(48*time.Hour))
	now := store.NowArg()
	if _, err := store.Exec(ctx, `
		INSERT INTO tls_profiles (id, sni_json, cert_pem, key_pem, versions_json, alpn_json, enabled, version, created_at, updated_at)
		VALUES ('edge-cert', '["edge.velda.test"]', ?, 'dummy', '["tls1.3"]', '["h2"]', ?, 1, ?, ?)
	`, expiringPEM, true, now, now); err != nil {
		t.Fatalf("insert expiring tls_profile: %v", err)
	}

	r1, err := svc.EvaluateRuleNow(ctx, "builtin-tls-cert-expiring")
	if err != nil {
		t.Fatalf("EvaluateRuleNow (firing): %v", err)
	}
	if r1.State != AlertStateFiring {
		t.Fatalf("expected firing state, got %q (detail=%q err=%q)", r1.State, r1.LastDetail, r1.LastError)
	}

	// Renew certificate to 90 days -> should emit RESOLVED.
	renewedPEM := makeSelfSignedCertPEM(t, time.Now().Add(90*24*time.Hour))
	if _, err := store.Exec(ctx, `UPDATE tls_profiles SET cert_pem = ? WHERE id = 'edge-cert'`, renewedPEM); err != nil {
		t.Fatalf("update tls_profile: %v", err)
	}
	r2, err := svc.EvaluateRuleNow(ctx, "builtin-tls-cert-expiring")
	if err != nil {
		t.Fatalf("EvaluateRuleNow (resolved): %v", err)
	}
	if r2.State != AlertStateOK {
		t.Fatalf("expected ok state after cert renewal, got %q", r2.State)
	}

	mu.Lock()
	defer mu.Unlock()
	if len(received) != 2 || received[0].EventType != AlertEventFiring || received[1].EventType != AlertEventResolved {
		t.Fatalf("expected [firing, resolved] notifications, got %+v", received)
	}
	if !sigValid[0] || !sigValid[1] {
		t.Fatalf("expected valid HMAC-SHA256 signatures on all deliveries")
	}
}
