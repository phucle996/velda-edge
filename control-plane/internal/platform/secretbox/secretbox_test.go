package secretbox

import (
	"encoding/base64"
	"encoding/json"
	"strings"
	"testing"
)

func TestKeyRotationReSeal(t *testing.T) {
	oldBox := New("old-master-key")
	sealed, err := oldBox.Seal("super-secret-token")
	if err != nil {
		t.Fatalf("seal: %v", err)
	}
	if !strings.HasPrefix(sealed, encPrefix) {
		t.Fatalf("expected enc prefix, got %q", sealed)
	}

	rotBox := NewWithFallbacks("new-master-key", []string{"old-master-key"})
	plain, err := rotBox.Open(sealed)
	if err != nil || plain != "super-secret-token" {
		t.Fatalf("open via fallback: plain=%q err=%v", plain, err)
	}

	resealed, changed, err := rotBox.ReSeal(sealed)
	if err != nil || !changed || resealed == sealed {
		t.Fatalf("reseal: changed=%v err=%v", changed, err)
	}

	_, changedAgain, err := rotBox.ReSeal(resealed)
	if err != nil || changedAgain {
		t.Fatalf("second reseal should be no-op: changed=%v err=%v", changedAgain, err)
	}

	newOnly := New("new-master-key")
	plain2, err := newOnly.Open(resealed)
	if err != nil || plain2 != "super-secret-token" {
		t.Fatalf("open with new-only key: plain=%q err=%v", plain2, err)
	}

	raw := json.RawMessage(`{"token":"` + sealed + `","host":"vault.internal"}`)
	reJSON, jChanged, err := rotBox.ReSealJSON(raw, ETPSecretKeys)
	if err != nil || !jChanged {
		t.Fatalf("reseal json: changed=%v err=%v", jChanged, err)
	}
	openedJSON, err := newOnly.OpenJSON(reJSON)
	if err != nil || !strings.Contains(string(openedJSON), "super-secret-token") {
		t.Fatalf("open resealed json: out=%s err=%v", openedJSON, err)
	}
}

func TestSealedBlobAADAndBlindIndex(t *testing.T) {
	oldBox := New("old-master-key")
	aadA := []byte("iam_roles:01900000-0000-7000-8000-000000000001")
	aadB := []byte("iam_roles:01900000-0000-7000-8000-000000000002")

	blob, err := oldBox.SealBlob([]byte(`{"name":"admin","level":0}`), aadA)
	if err != nil {
		t.Fatalf("SealBlob: %v", err)
	}
	if strings.Contains(string(blob), "admin") {
		t.Fatalf("sealed blob leaked plaintext")
	}
	if _, err := oldBox.OpenBlob(blob, aadB); err == nil {
		t.Fatalf("expected AAD mismatch to fail swap attack")
	}
	tampered := append([]byte(nil), blob...)
	tampered[len(tampered)-1] ^= 0xff
	if _, err := oldBox.OpenBlob(tampered, aadA); err == nil {
		t.Fatalf("expected bit-flip tamper to fail GCM auth")
	}

	rotBox := NewWithFallbacks("new-master-key", []string{"old-master-key"})
	oldIdx := oldBox.BlindIndex("role", "Admin")
	allIdx := rotBox.BlindIndexes("role", " admin ")
	if len(allIdx) != 2 || allIdx[1] != oldIdx || allIdx[0] == oldIdx {
		t.Fatalf("unexpected blind indexes during rotation: %v (old=%s)", allIdx, oldIdx)
	}
	nextBlob, changed, err := rotBox.ReSealBlob(blob, aadA)
	if err != nil || !changed {
		t.Fatalf("ReSealBlob: changed=%v err=%v", changed, err)
	}
	newOnly := New("new-master-key")
	plain, err := newOnly.OpenBlob(nextBlob, aadA)
	if err != nil || string(plain) != `{"name":"admin","level":0}` {
		t.Fatalf("OpenBlob after rekey: plain=%q err=%v", plain, err)
	}
	if _, err := New("").SealBlob([]byte("x"), aadA); err == nil {
		t.Fatalf("expected SealBlob to fail without secret key")
	}
}

func openEdgeSecretForTest(e *EdgeSealer, name, sealed string) (string, error) {
	raw, err := base64.RawURLEncoding.DecodeString(strings.TrimPrefix(sealed, EdgeEncPrefix))
	if err != nil {
		return "", err
	}
	ns := e.aead.NonceSize()
	plain, err := e.aead.Open(nil, raw[:ns], raw[ns:], []byte(edgeAADPrefix+name))
	if err != nil {
		return "", err
	}
	return string(plain), nil
}

func TestEdgeSealerAndMapSecrets(t *testing.T) {
	sealer := NewEdgeSealer("edge-seal-master-key")
	sealed, err := sealer.SealSecret("STRIPE_KEY", "sk_live_12345")
	if err != nil || !IsEdgeSealed(sealed) {
		t.Fatalf("SealSecret: sealed=%q err=%v", sealed, err)
	}
	plain, err := openEdgeSecretForTest(sealer, "STRIPE_KEY", sealed)
	if err != nil || plain != "sk_live_12345" {
		t.Fatalf("openEdgeSecretForTest: plain=%q err=%v", plain, err)
	}
	if _, err := openEdgeSecretForTest(sealer, "OTHER_KEY", sealed); err == nil {
		t.Fatal("expected AAD mismatch for swapped secret name")
	}
	if _, err := NewEdgeSealer("").SealContainerEnvJSON(json.RawMessage(`{"env":{"A":"v"}}`)); err == nil {
		t.Fatal("expected fail-closed error when edge seal key missing")
	}

	box := New("cp-master-key")
	cfg := json.RawMessage(`{"env":{"APP_ENV":"prod","STRIPE_KEY":"sk_live_12345"}}`)
	dbSealed, err := box.SealJSON(cfg, nil, PluginSecretKeys("custom_script"))
	if err != nil || strings.Contains(string(dbSealed), "sk_live_12345") || strings.Contains(string(dbSealed), `"prod"`) {
		t.Fatalf("SealJSON map env leaked plaintext: %s err=%v", dbSealed, err)
	}
	redacted := RedactJSON(dbSealed, AllConfigSecretKeys())
	if !strings.Contains(string(redacted), Mask) || strings.Contains(string(redacted), encPrefix) {
		t.Fatalf("RedactJSON failed: %s", redacted)
	}
}

func TestVSealRoundtripAndAAD(t *testing.T) {
	pubPEM, privPEM, keyID, err := GenerateDPKeypairPEM()
	if err != nil || keyID == "" {
		t.Fatalf("GenerateDPKeypairPEM: err=%v keyID=%q", err, keyID)
	}
	sealer, err := NewDPSealerFromPEM(pubPEM)
	if err != nil {
		t.Fatalf("NewDPSealerFromPEM: %v", err)
	}
	unsealer, err := NewDPUnsealerFromPEM(privPEM)
	if err != nil {
		t.Fatalf("NewDPUnsealerFromPEM: %v", err)
	}
	aad := AADETP("pg-main")
	env, err := sealer.SealBytes([]byte("s3cr3t-pg-pass"), aad)
	if err != nil || !IsVSealed(env) {
		t.Fatalf("SealBytes: env=%q err=%v", env, err)
	}
	plain, err := unsealer.UnsealBytes(env, aad)
	if err != nil || string(plain) != "s3cr3t-pg-pass" {
		t.Fatalf("UnsealBytes: plain=%q err=%v", plain, err)
	}
	if _, err := unsealer.UnsealBytes(env, AADETP("other-etp")); err == nil {
		t.Fatal("expected AAD mismatch failure")
	}
	redacted := RedactJSON(json.RawMessage(`{"password":"`+env+`","host":"db.internal"}`), ETPSecretKeys)
	if strings.Contains(string(redacted), VSealPrefix) || !strings.Contains(string(redacted), `"db.internal"`) {
		t.Fatalf("RedactJSON vseal failed: %s", redacted)
	}
}
