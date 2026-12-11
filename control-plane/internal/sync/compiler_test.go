package sync

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"testing"

	"github.com/klauspost/compress/zstd"
	"github.com/phucle/velda-edge/control-plane/internal/listener"
	"github.com/phucle/velda-edge/control-plane/internal/route"
	"github.com/phucle/velda-edge/control-plane/internal/upstream"
)

func strPtr(s string) *string { return &s }

func TestCompileAndStreamingPolicy(t *testing.T) {
	draft := WorkingDraft{
		Listeners: []listener.Listener{{
			ID:                  "web-in",
			Address:             "127.0.0.1:61080",
			TransportProtocol:   "tcp",
			ApplicationProtocol: "http",
			Streaming:           []string{"server"},
			TLSEnabled:          false,
			TelemetrySampling:   json.RawMessage(`{"rate":1.0}`),
			ProtocolConfig:      json.RawMessage(`{}`),
			Enabled:             true,
		}},
		Upstreams: []upstream.Upstream{{
			ID:                  "realtime",
			Mode:                "endpoints",
			TransportProtocol:   "tcp",
			ApplicationProtocol: "http1",
			Streaming:           []string{"client", "server"},
			Endpoints:           []upstream.Endpoint{{Address: "127.0.0.1:8080", Weight: 100}},
			LoadBalancer:        json.RawMessage(`{"algorithm":"round_robin"}`),
			Timeouts:            json.RawMessage(`{"connect_ms":500,"idle_ms":30000}`),
			Enabled:             true,
		}},
		Routes: []route.Route{{
			ID:         "ws",
			Kind:       "l7",
			ListenerID: "web-in",
			UpstreamID: "realtime",
			Match:      route.MatchRule{PathPrefix: strPtr("/ws")},
			Timeouts:   json.RawMessage(`{}`),
			Enabled:    true,
		}},
	}

	if _, err := Compile(draft, 1); err == nil {
		t.Fatal("expected streaming policy violation when listener disables client streaming")
	}

	draft.Listeners[0].Streaming = []string{"client", "server"}
	compiled, err := Compile(draft, 7)
	if err != nil {
		t.Fatalf("expected valid compile, got: %v", err)
	}

	dec, err := zstd.NewReader(nil)
	if err != nil {
		t.Fatal(err)
	}
	defer dec.Close()
	raw, err := dec.DecodeAll(compiled.ZstdPayload, nil)
	if err != nil {
		t.Fatalf("zstd decode failed: %v", err)
	}
	if !bytes.Equal(raw, compiled.BundleJSON) {
		t.Fatal("decompressed zstd bytes must match canonical bundle JSON")
	}
	sum := sha256.Sum256(raw)
	if hex.EncodeToString(sum[:]) != compiled.ConfigHash {
		t.Fatal("config_hash must match SHA-256 of decompressed bundle JSON")
	}
}
