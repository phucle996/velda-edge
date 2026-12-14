package aigw_test

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"path/filepath"
	"testing"

	"github.com/phucle/velda-edge/control-plane/internal/aigw"
	"github.com/phucle/velda-edge/control-plane/internal/etp"
	"github.com/phucle/velda-edge/control-plane/internal/listener"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
	"github.com/phucle/velda-edge/control-plane/internal/user"
)

func TestOwnershipAndCrossDomain(t *testing.T) {
	ctx := context.Background()
	store, err := db.Open(ctx, "", filepath.Join(t.TempDir(), "test.db"))
	if err != nil {
		t.Fatalf("open db: %v", err)
	}
	defer store.Close()

	secrets := secretbox.New("0123456789abcdef0123456789abcdef")
	repo := aigw.NewRepository(store, secrets, nil)

	lvl1, lvl2 := 1, 2
	lead := user.Actor{ID: "u-lead", RoleLevel: &lvl1}
	devA := user.Actor{ID: "u-deva", RoleLevel: &lvl2}
	devB := user.Actor{ID: "u-devb", RoleLevel: &lvl2}

	apiKey := "sk-upstream-secret"
	u, err := repo.CreateLlmUpstream(ctx, devA, "vllm-cluster", aigw.LlmUpstreamUpsert{
		Transport:      "http1",
		Endpoints:      []aigw.LlmEndpoint{{Address: "10.0.0.10:8000", Weight: 1}},
		Models:         []string{"llama-3.3-70b"},
		ProviderAPIKey: &apiKey,
	})
	if err != nil {
		t.Fatalf("create llm upstream: %v", err)
	}
	if !u.HasProviderAPIKey {
		t.Fatalf("expected has_provider_api_key=true")
	}
	rawJSON, _ := json.Marshal(u)
	if string(rawJSON) == "" || contains(string(rawJSON), apiKey) {
		t.Fatalf("provider_api_key leaked in JSON response: %s", rawJSON)
	}

	if _, err := repo.GetLlmUpstream(ctx, devB, "vllm-cluster"); err == nil {
		t.Fatalf("expected peer devB to be denied (404)")
	}
	if _, err := repo.GetLlmUpstream(ctx, lead, "vllm-cluster"); err != nil {
		t.Fatalf("expected superior lead to access subordinate resource: %v", err)
	}

	created, err := repo.CreateAiKey(ctx, devA, "team-key", aigw.AiKeyUpsert{
		Name:           "Team Key",
		AllowAllModels: false,
		AllowedModels:  []string{},
		Tokens5hLimit:  100_000,
		Tokens7dLimit:  0,
	})
	if err != nil {
		t.Fatalf("create ai key: %v", err)
	}
	sum := sha256.Sum256([]byte(created.PlaintextKey))
	if created.Key.KeyHash != hex.EncodeToString(sum[:]) {
		t.Fatalf("stored key hash mismatch")
	}
	if _, err := repo.GetAiKey(ctx, devB, "team-key"); err == nil {
		t.Fatalf("expected peer devB to be denied access to ai key")
	}

	badListener := listener.Listener{
		ID:                  "ai-gw",
		Address:             "0.0.0.0:9090",
		TransportProtocol:   "tcp",
		ApplicationProtocol: "ai",
		ProtocolConfig:      json.RawMessage(`{"ai":{"quota_etp_id":"missing-etp","model_mappings":[{"model":"llama-3.3-70b","llm_upstream_id":"vllm-cluster"}]}}`),
		Enabled:             true,
	}
	if err := syncbranch.ValidateCrossDomain(syncbranch.WorkingDraft{
		Listeners:    []listener.Listener{badListener},
		LlmUpstreams: []aigw.LlmUpstream{*u},
	}); err == nil {
		t.Fatalf("expected missing quota_etp_id to fail cross-domain validation")
	}

	goodListener := badListener
	goodListener.ProtocolConfig = json.RawMessage(`{"ai":{"quota_etp_id":"valkey-q","model_mappings":[{"model":"llama-3.3-70b","llm_upstream_id":"vllm-cluster"}]}}`)
	if err := syncbranch.ValidateCrossDomain(syncbranch.WorkingDraft{
		Listeners:    []listener.Listener{goodListener},
		LlmUpstreams: []aigw.LlmUpstream{*u},
		ETPs:         []etp.ETP{{ID: "valkey-q", Kind: "valkey", Enabled: true}},
	}); err != nil {
		t.Fatalf("expected valid AI listener draft to pass: %v", err)
	}
}

func contains(s, sub string) bool {
	return len(s) >= len(sub) && (s == sub || len(sub) == 0 || indexStr(s, sub) >= 0)
}

func indexStr(s, sub string) int {
	for i := 0; i+len(sub) <= len(s); i++ {
		if s[i:i+len(sub)] == sub {
			return i
		}
	}
	return -1
}
