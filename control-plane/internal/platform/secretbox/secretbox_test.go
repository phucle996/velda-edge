package secretbox

import (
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
