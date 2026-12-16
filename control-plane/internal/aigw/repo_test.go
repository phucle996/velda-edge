package aigw_test

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"path/filepath"
	"strings"
	"testing"
	"time"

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

	secretVal := "Bearer sk-upstream-secret"
	kvAff := true
	u, err := repo.CreateLlmUpstream(ctx, devA, "vllm-cluster", aigw.LlmUpstreamUpsert{
		Transport:       "http1",
		Endpoints:       []aigw.LlmEndpoint{{Address: "10.0.0.10:8000", Weight: 1}},
		KVCacheAffinity: &kvAff,
		TTFTTimeoutMs:   30_000,
		Headers: []aigw.LlmHeaderInput{
			{Name: "Authorization", Value: secretVal},
			{Name: "X-Org", Value: "org-123"},
		},
	})
	if err != nil {
		t.Fatalf("create llm upstream: %v", err)
	}
	if len(u.Headers) != 2 || u.Headers[0].Name != "Authorization" {
		t.Fatalf("expected 2 custom header names, got %+v", u.Headers)
	}
	rawJSON, _ := json.Marshal(u)
	if string(rawJSON) == "" || strings.Contains(string(rawJSON), secretVal) || strings.Contains(string(rawJSON), "org-123") {
		t.Fatalf("custom header value leaked in JSON response: %s", rawJSON)
	}

	if _, err := repo.GetLlmUpstream(ctx, devB, "vllm-cluster"); err == nil {
		t.Fatalf("expected peer devB to be denied (404)")
	}
	if _, err := repo.GetLlmUpstream(ctx, lead, "vllm-cluster"); err != nil {
		t.Fatalf("expected superior lead to access subordinate resource: %v", err)
	}

	embModel, err := repo.CreateAiModel(ctx, devA, "bge-m3-embed", aigw.AiModelUpsert{
		ModelName:     "bge-m3",
		LlmUpstreamID: "vllm-cluster",
	})
	if err != nil {
		t.Fatalf("create embedding ai model: %v", err)
	}

	sim := 0.92
	maxCands := uint32(64)
	m, err := repo.CreateAiModel(ctx, devA, "llama70b-prod", aigw.AiModelUpsert{
		ModelName:     "llama-3.3-70b",
		LlmUpstreamID: "vllm-cluster",
		Tokens5hLimit: 1_000_000,
		MaxInflight:   32,
		Guardrail: &aigw.AiGuardrailConfig{
			Enabled:       true,
			Action:        "block",
			DetectSecrets: true,
		},
		Cache: &aigw.AiCacheConfig{
			Enabled:               true,
			ExactMaxBytes:         32 * 1024 * 1024,
			TTLSecs:               600,
			SemanticEnabled:       true,
			EmbeddingModelID:      "bge-m3-embed",
			VectorETPID:           "valkey-q",
			SimilarityThreshold:   &sim,
			MaxSemanticCandidates: &maxCands,
		},
	})
	if err != nil {
		t.Fatalf("create ai model: %v", err)
	}
	if m.Cache == nil || !m.Cache.Enabled || !m.Cache.SemanticEnabled || m.Cache.ExactMaxBytes != 32*1024*1024 || m.Cache.EmbeddingModelID != "bge-m3-embed" || m.Cache.VectorETPID != "valkey-q" {
		t.Fatalf("expected persisted model cache config, got %+v", m.Cache)
	}
	if _, err := repo.GetAiModel(ctx, devB, "llama70b-prod"); err == nil {
		t.Fatalf("expected peer devB to be denied access to ai model")
	}
	if _, err := repo.GetAiModel(ctx, lead, "llama70b-prod"); err != nil {
		t.Fatalf("expected superior lead to access ai model: %v", err)
	}

	if _, err := repo.CreateAiKey(ctx, devA, aigw.AiKeyCreate{
		Name:          "Permanent Rejected",
		AllowedModels: []string{"llama70b-prod"},
	}); err == nil {
		t.Fatalf("expected AI key without expires_at to be rejected")
	}

	exp := time.Now().UTC().Add(24 * time.Hour)
	created, err := repo.CreateAiKey(ctx, devA, aigw.AiKeyCreate{
		Name:          "Team Key",
		AllowedModels: []string{"llama70b-prod"},
		Tokens5hLimit: 100_000,
		Tokens7dLimit: 0,
		ExpiresAt:     &exp,
	})
	if err != nil {
		t.Fatalf("create ai key: %v", err)
	}
	if len(created.PlaintextKey) != 52 || !strings.HasPrefix(created.PlaintextKey, "vda_") {
		t.Fatalf("expected 52-byte vda_ token, got len=%d", len(created.PlaintextKey))
	}
	sum := sha256.Sum256([]byte(created.PlaintextKey))
	if created.Key.KeyHash != hex.EncodeToString(sum[:]) {
		t.Fatalf("stored key hash mismatch")
	}
	if err := repo.DeleteAiKey(ctx, devB, created.Key.KeyHash); err == nil {
		t.Fatalf("expected peer devB to be denied deleting ai key")
	}

	badListener := listener.Listener{
		ID:             "ai-gw",
		Address:        "0.0.0.0:9090",
		Protocol:       "ai",
		ProtocolConfig: json.RawMessage(`{"ai":{"quota_etp_id":"missing-etp","model_ids":["llama70b-prod"]}}`),
		Enabled:        true,
	}
	if err := syncbranch.ValidateCrossDomain(syncbranch.WorkingDraft{
		Listeners:    []listener.Listener{badListener},
		AiModels:     []aigw.AiModel{*embModel, *m},
		LlmUpstreams: []aigw.LlmUpstream{*u},
	}); err == nil {
		t.Fatalf("expected missing quota_etp_id to fail cross-domain validation")
	}

	goodListener := badListener
	goodListener.ProtocolConfig = json.RawMessage(`{"ai":{"quota_etp_id":"valkey-q","model_ids":["llama70b-prod"]}}`)
	if err := syncbranch.ValidateCrossDomain(syncbranch.WorkingDraft{
		Listeners:    []listener.Listener{goodListener},
		AiModels:     []aigw.AiModel{*embModel, *m},
		LlmUpstreams: []aigw.LlmUpstream{*u},
		ETPs:         []etp.ETP{{ID: "valkey-q", Kind: "valkey", Enabled: true}},
	}); err != nil {
		t.Fatalf("expected valid AI listener draft to pass: %v", err)
	}
}
