package copilot

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/phucle/velda-edge/control-plane/internal/configops"
	"github.com/phucle/velda-edge/control-plane/internal/etp"
	"github.com/phucle/velda-edge/control-plane/internal/listener"
	"github.com/phucle/velda-edge/control-plane/internal/platform/db"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	"github.com/phucle/velda-edge/control-plane/internal/plugin"
	"github.com/phucle/velda-edge/control-plane/internal/route"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
	tlspkg "github.com/phucle/velda-edge/control-plane/internal/tls"
	"github.com/phucle/velda-edge/control-plane/internal/upstream"
)

func openTestService(t *testing.T) *Service {
	t.Helper()
	ctx := context.Background()
	store, err := db.Open(ctx, "", filepath.Join(t.TempDir(), "copilot.db"))
	if err != nil {
		t.Fatalf("db.Open: %v", err)
	}
	t.Cleanup(store.Close)

	secrets := secretbox.New("copilot-unit-test-secret-key-32b")
	lsn := listener.NewRepository(store)
	ups := upstream.NewRepository(store)
	tlsR := tlspkg.NewRepository(store)
	etpR := etp.NewRepository(store)
	plg := plugin.NewRepository(store)
	rt := route.NewRepository(store)

	syncSvc := syncbranch.NewService(store, lsn, ups, tlsR, etpR, plg, rt)
	syncSvc.SetSecrets(secrets)
	cfgSvc := configops.NewService(store, syncSvc, lsn, ups, tlsR, etpR, plg, rt)
	cfgSvc.SetSecrets(secrets)

	return NewService(store, secrets, EnvDefaults{}, syncSvc, cfgSvc)
}

func TestChatAutoRepairAndSettingsRedaction(t *testing.T) {
	ctx := context.Background()
	svc := openTestService(t)

	var calls atomic.Int32
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		n := calls.Add(1)
		if r.Header.Get("Authorization") != "Bearer sk-secret-123" {
			t.Errorf("missing auth header: %q", r.Header.Get("Authorization"))
		}
		var reply string
		if n == 1 {
			reply = "Here is a redirect:\n```velda-config\n{\"mode\":\"merge\",\"plugins\":[{\"id\":\"redir\",\"kind\":\"https_redirect\",\"config\":{\"status_code\":302},\"enabled\":true}]}\n```"
		} else {
			reply = "Fixed to 308:\n```velda-config\n{\"mode\":\"merge\",\"plugins\":[{\"id\":\"redir\",\"kind\":\"https_redirect\",\"config\":{\"status_code\":308,\"https_port\":443},\"enabled\":true}]}\n```"
		}
		_ = json.NewEncoder(w).Encode(map[string]any{
			"choices": []map[string]any{{"message": map[string]any{"content": reply}}},
		})
	}))
	defer srv.Close()

	enabled := true
	saved, err := svc.UpdateSettings(ctx, UpdateSettingsRequest{
		Provider: "openai",
		Endpoint: srv.URL,
		Model:    "gpt-4o-mini",
		APIKey:   "sk-secret-123",
		Enabled:  &enabled,
	})
	if err != nil {
		t.Fatalf("UpdateSettings: %v", err)
	}
	if !saved.HasAPIKey || saved.APIKey != secretbox.Mask {
		t.Fatalf("expected masked api_key, got %+v", saved)
	}

	// Updating with mask must preserve existing encrypted key.
	if _, err := svc.UpdateSettings(ctx, UpdateSettingsRequest{
		Provider: "openai",
		Endpoint: srv.URL,
		Model:    "gpt-4o-mini",
		APIKey:   secretbox.Mask,
		Enabled:  &enabled,
	}); err != nil {
		t.Fatalf("UpdateSettings mask preserve: %v", err)
	}

	resp, err := svc.Chat(ctx, "user-alice", ChatRequest{
		Messages: []ChatMessage{{Role: "user", Content: "Add HTTPS redirect plugin"}},
	})
	if err != nil {
		t.Fatalf("Chat: %v", err)
	}
	if calls.Load() != 2 {
		t.Fatalf("expected 2 LLM calls (initial + auto-repair), got %d", calls.Load())
	}
	if !resp.Repaired || resp.Validation == nil || !resp.Validation.Valid || resp.Validation.Plugins != 1 {
		t.Fatalf("expected repaired valid bundle, got repaired=%v validation=%+v", resp.Repaired, resp.Validation)
	}
}

func TestGeminiAndAnthropicAdapters(t *testing.T) {
	ctx := context.Background()

	gemSrv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("x-goog-api-key") != "gem-key" {
			w.WriteHeader(http.StatusUnauthorized)
			return
		}
		_ = json.NewEncoder(w).Encode(map[string]any{
			"candidates": []map[string]any{
				{"content": map[string]any{"parts": []map[string]any{{"text": "OK gemini"}}}},
			},
		})
	}))
	defer gemSrv.Close()

	out, err := callProvider(ctx, gemSrv.Client(), "gemini", gemSrv.URL, "gemini-2.5-flash", "gem-key", 0.2, 64, "sys", []ChatMessage{{Role: "user", Content: "hi"}})
	if err != nil || out != "OK gemini" {
		t.Fatalf("gemini adapter: out=%q err=%v", out, err)
	}

	antSrv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("x-api-key") != "ant-key" || r.Header.Get("anthropic-version") == "" {
			w.WriteHeader(http.StatusUnauthorized)
			return
		}
		var req struct {
			System []struct {
				Type         string `json:"type"`
				Text         string `json:"text"`
				CacheControl *struct {
					Type string `json:"type"`
				} `json:"cache_control"`
			} `json:"system"`
			Messages []struct {
				Role    string `json:"role"`
				Content []struct {
					Text         string `json:"text"`
					CacheControl *struct {
						Type string `json:"type"`
					} `json:"cache_control"`
				} `json:"content"`
			} `json:"messages"`
		}
		if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
			t.Errorf("decode anthropic req: %v", err)
		}
		if len(req.System) != 1 || req.System[0].CacheControl == nil || req.System[0].CacheControl.Type != "ephemeral" {
			t.Errorf("expected ephemeral cache_control on anthropic system block")
		}
		if len(req.Messages) != 3 || req.Messages[1].Content[0].CacheControl == nil || req.Messages[1].Content[0].CacheControl.Type != "ephemeral" {
			t.Errorf("expected ephemeral cache_control breakpoint on penultimate message")
		}
		_ = json.NewEncoder(w).Encode(map[string]any{
			"content": []map[string]any{{"type": "text", "text": "OK claude"}},
		})
	}))
	defer antSrv.Close()

	out2, err := callProvider(ctx, antSrv.Client(), "anthropic", antSrv.URL, "claude-sonnet-4-20250514", "ant-key", 0.2, 64, "sys", []ChatMessage{
		{Role: "user", Content: "turn 1"},
		{Role: "assistant", Content: "reply 1"},
		{Role: "user", Content: "turn 2"},
	})
	if err != nil || out2 != "OK claude" {
		t.Fatalf("anthropic adapter: out=%q err=%v", out2, err)
	}
}

func TestPromptCanonicalBundleDryRun(t *testing.T) {
	ctx := context.Background()
	svc := openTestService(t)
	bundle := json.RawMessage(`{
		"mode": "merge",
		"listeners": [{
			"id": "qa-http-8080",
			"address": "0.0.0.0:8080",
			"transport_protocol": "tcp",
			"application_protocol": "http",
			"streaming": [],
			"tls_enabled": false,
			"telemetry_sampling": {"rate": 0.0},
			"protocol_config": {
				"http1": {"max_body_size": 10485760, "max_header_size": 16384, "idle_timeout_ms": 60000, "max_keepalive_requests": 1000, "header_read_timeout_ms": 10000, "client_body_buffer_size": 65536, "initial_buffer_capacity": 8192, "shrink_threshold": 65536},
				"http2": {"max_body_size": 10485760, "max_header_size": 16384, "idle_timeout_ms": 60000, "max_concurrent_streams": 128, "initial_connection_window_size": 1048576, "initial_stream_window_size": 65535, "max_frame_size": 16384, "enable_push": false, "max_consecutive_resets": 10, "max_pending_control_frames": 100, "max_continuation_frames": 10, "max_send_buffer_size": 1048576, "max_requests_per_connection": 10000, "max_connection_duration_secs": 3600}
			},
			"enabled": true
		}],
		"upstreams": [{
			"id": "qa-api-up",
			"mode": "endpoints",
			"transport_protocol": "tcp",
			"application_protocol": "http1",
			"streaming": [],
			"endpoints": [{"address": "10.0.1.10:8080", "weight": 100}],
			"load_balancer": {"algorithm": "round_robin"},
			"timeouts": {"connect_ms": 500, "idle_ms": 30000, "request_ms": 15000},
			"pool": {"concurrency_shards": 4, "max_idle_per_key": 32, "max_concurrent_streams": 128, "idle_timeout_ms": 60000, "max_lifetime_ms": 300000},
			"buffer": {"proxy_buffering": true, "proxy_buffer_size": 16384, "client_body_buffer_size": 65536, "max_body_size": 10485760, "proxy_buffers_count": 8, "proxy_buffers_size": 16384},
			"health_check": {
				"passive": {"enabled": true, "max_consecutive_failures": 3, "cooldown_ms": 10000},
				"active": {"enabled": false, "interval_ms": 5000, "timeout_ms": 2000, "unhealthy_threshold": 3, "healthy_threshold": 2, "check_type": "http", "path": "/healthz", "expected_statuses": [200]}
			},
			"enabled": true
		}],
		"plugins": [
			{"id": "qa-waf", "kind": "waf_lite", "config": {"patterns": ["../", "<script"]}, "enabled": true},
			{"id": "qa-rl", "kind": "rate_limit", "config": {"algorithm": "token_bucket", "rate_per_second": 100, "burst_capacity": 200, "key_strategy": "client_ip", "fallback_behavior": "memory"}, "enabled": true},
			{"id": "qa-sec", "kind": "security_headers", "config": {"frame_options": "DENY"}, "enabled": true}
		],
		"routes": [{
			"id": "qa-api-route",
			"kind": "l7",
			"listener_id": "qa-http-8080",
			"upstream_id": "qa-api-up",
			"match": {"path_prefix": "/api"},
			"timeouts": {"downstream_idle_ms": 30000},
			"plugins": {"pre_route": ["qa-waf"], "pre_upstream": ["qa-rl"], "post_response": ["qa-sec"]},
			"enabled": true
		}]
	}`)
	rep := svc.validateBundle(ctx, bundle)
	if !rep.Valid || rep.Listeners != 1 || rep.Upstreams != 1 || rep.Plugins != 3 || rep.Routes != 1 {
		t.Fatalf("canonical bundle must pass DryRunApply, got %+v", rep)
	}
}

func TestHarnessCompactTOCAndLookupLoop(t *testing.T) {
	ctx := context.Background()
	svc := openTestService(t)

	if len(staticSystemPrompt) > 3000 {
		t.Fatalf("expected compact static system prompt (<3000 bytes), got %d bytes", len(staticSystemPrompt))
	}
	if !strings.Contains(staticSystemPrompt, "HARNESS TABLE OF CONTENTS") || !strings.Contains(staticSystemPrompt, "velda-lookup") {
		t.Fatalf("static system prompt missing TOC or lookup contract")
	}
	if strings.Contains(staticSystemPrompt, "USER CONSOLE PAGE") || strings.Contains(staticSystemPrompt, "WORKING DRAFT") {
		t.Fatalf("static system prompt must stay 100%% immutable (no dynamic context)")
	}

	var calls atomic.Int32
	var seenSystems []string
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		var body struct {
			Messages []ChatMessage `json:"messages"`
		}
		_ = json.NewDecoder(r.Body).Decode(&body)
		if len(body.Messages) > 0 && body.Messages[0].Role == "system" {
			seenSystems = append(seenSystems, body.Messages[0].Content)
		}
		n := calls.Add(1)
		var reply string
		if n == 1 {
			if !strings.Contains(body.Messages[len(body.Messages)-1].Content, "<velda-turn-context>") {
				t.Errorf("expected dynamic turn context on tail user message")
			}
			reply = "```velda-lookup\n{\"docs\":[\"plugin:waf_lite\",\"etp:redis\"]}\n```"
		} else {
			last := body.Messages[len(body.Messages)-1].Content
			if !strings.Contains(last, "HARNESS LOOKUP RESULT") || !strings.Contains(last, "plugin:waf_lite") || !strings.Contains(last, "etp:redis") {
				t.Errorf("expected harness lookup result with requested docs, got %q", last)
			}
			reply = "Done:\n```velda-config\n{\"mode\":\"merge\",\"plugins\":[{\"id\":\"edge-waf\",\"kind\":\"waf_lite\",\"config\":{\"patterns\":[\"../\"]},\"enabled\":true}]}\n```"
		}
		_ = json.NewEncoder(w).Encode(map[string]any{
			"choices": []map[string]any{{"message": map[string]any{"content": reply}}},
		})
	}))
	defer srv.Close()

	enabled := true
	if _, err := svc.UpdateSettings(ctx, UpdateSettingsRequest{
		Provider: "openai",
		Endpoint: srv.URL,
		Model:    "test-model",
		Enabled:  &enabled,
	}); err != nil {
		t.Fatalf("UpdateSettings: %v", err)
	}

	resp, err := svc.Chat(ctx, "user-alice", ChatRequest{
		CurrentPath: "/plugins",
		Messages:    []ChatMessage{{Role: "user", Content: "Help secure my API"}},
	})
	if err != nil {
		t.Fatalf("Chat: %v", err)
	}
	if len(seenSystems) != 2 || seenSystems[0] != seenSystems[1] || seenSystems[0] != staticSystemPrompt {
		t.Fatalf("expected byte-identical immutable system prefix across calls")
	}
	if resp.LookupRounds != 1 || calls.Load() != 2 {
		t.Fatalf("expected 1 lookup round / 2 provider calls, got rounds=%d calls=%d", resp.LookupRounds, calls.Load())
	}
	if resp.Validation == nil || !resp.Validation.Valid || resp.Validation.Plugins != 1 {
		t.Fatalf("expected valid bundle after lookup, got %+v", resp.Validation)
	}
	if resp.MessageID <= 0 {
		t.Fatalf("expected persisted assistant message_id > 0, got %d", resp.MessageID)
	}

	aliceMsgs, err := svc.ListMessages(ctx, "user-alice")
	if err != nil || len(aliceMsgs) != 2 {
		t.Fatalf("expected 2 persisted messages for alice, got len=%d err=%v", len(aliceMsgs), err)
	}
	if aliceMsgs[0].Content != "Help secure my API" {
		t.Fatalf("persisted user message must stay clean without turn context, got %q", aliceMsgs[0].Content)
	}
	bobMsgs, err := svc.ListMessages(ctx, "user-bob")
	if err != nil || len(bobMsgs) != 0 {
		t.Fatalf("expected strict user isolation for bob, got len=%d err=%v", len(bobMsgs), err)
	}
	if err := svc.MarkApplied(ctx, "user-alice", resp.MessageID); err != nil {
		t.Fatalf("MarkApplied: %v", err)
	}
	aliceMsgs, _ = svc.ListMessages(ctx, "user-alice")
	if !aliceMsgs[1].Applied {
		t.Fatalf("expected assistant message to persist applied=true")
	}
	if err := svc.ClearMessages(ctx, "user-alice"); err != nil {
		t.Fatalf("ClearMessages: %v", err)
	}
	aliceMsgs, _ = svc.ListMessages(ctx, "user-alice")
	if len(aliceMsgs) != 0 {
		t.Fatalf("expected 0 messages after clear, got %d", len(aliceMsgs))
	}
}
