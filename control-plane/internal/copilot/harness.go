package copilot

import (
	"encoding/json"
	"fmt"
	"regexp"
	"sort"
	"strings"

	"github.com/phucle/velda-edge/control-plane/internal/etp"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
	"github.com/phucle/velda-edge/control-plane/internal/plugin"
	syncbranch "github.com/phucle/velda-edge/control-plane/internal/sync"
)

const (
	maxInitialDocs  = 6
	maxLookupRounds = 2
	maxLookupItems  = 6
)

var lookupBlockRe = regexp.MustCompile("(?s)```velda-lookup\\s*\\n(\\{.*?\\})\\s*```")

type lookupRequest struct {
	Docs  []string `json:"docs"`
	Draft []string `json:"draft"`
}

var domainDocs = map[string]string{
	"domain:listener": `### Spec & Examples: domain:listener
Rules:
- Explicit protocol isolation: HTTP listeners NEVER route to gRPC upstreams and vice versa.
- For transport_protocol="tcp", application_protocol="http": BOTH protocol_config.http1 AND protocol_config.http2 are MANDATORY in full (every numeric field > 0).
- For HTTP/3: transport_protocol="udp", application_protocol="http", tls_enabled=true, protocol_config.http3 mandatory.
- For gRPC: transport_protocol="tcp", application_protocol="grpc", protocol_config.grpc mandatory.
- For Raw L4: application_protocol="raw", omit telemetry_sampling, protocol_config.raw mandatory.

Example (TCP HTTP/1.1 + HTTP/2):
{
  "id": "edge-http-8080",
  "address": "0.0.0.0:8080",
  "transport_protocol": "tcp",
  "application_protocol": "http",
  "streaming": [],
  "tls_enabled": false,
  "telemetry_sampling": { "rate": 0.0 },
  "protocol_config": {
    "http1": { "max_body_size": 10485760, "max_header_size": 16384, "idle_timeout_ms": 60000, "max_keepalive_requests": 1000, "header_read_timeout_ms": 10000, "client_body_buffer_size": 65536, "initial_buffer_capacity": 8192, "shrink_threshold": 65536 },
    "http2": { "max_body_size": 10485760, "max_header_size": 16384, "idle_timeout_ms": 60000, "max_concurrent_streams": 128, "initial_connection_window_size": 1048576, "initial_stream_window_size": 65535, "max_frame_size": 16384, "enable_push": false, "max_consecutive_resets": 10, "max_pending_control_frames": 100, "max_continuation_frames": 10, "max_send_buffer_size": 1048576, "max_requests_per_connection": 10000, "max_connection_duration_secs": 3600 }
  },
  "enabled": true
}

Example (gRPC):
{
  "id": "edge-grpc-9090",
  "address": "0.0.0.0:9090",
  "transport_protocol": "tcp",
  "application_protocol": "grpc",
  "streaming": ["client", "server"],
  "tls_enabled": false,
  "telemetry_sampling": { "rate": 0.1 },
  "protocol_config": {
    "grpc": { "max_message_size": 4194304, "max_header_size": 16384, "idle_timeout_ms": 60000, "max_concurrent_streams": 128, "keepalive_ping_interval_ms": 30000, "keepalive_ping_timeout_ms": 10000, "max_call_duration_ms": 60000 }
  },
  "enabled": true
}

Example (UDP HTTP/3):
{
  "id": "edge-h3-443",
  "address": "0.0.0.0:443",
  "transport_protocol": "udp",
  "application_protocol": "http",
  "streaming": [],
  "tls_enabled": true,
  "telemetry_sampling": { "rate": 0.0 },
  "protocol_config": {
    "http3": { "max_body_size": 10485760, "max_header_size": 16384, "idle_timeout_ms": 60000, "max_concurrent_streams": 128, "max_concurrent_uni_streams": 32, "max_qpack_table_capacity": 4096 }
  },
  "enabled": true
}

Example (Raw TCP L4):
{
  "id": "edge-tcp-5432",
  "address": "0.0.0.0:5432",
  "transport_protocol": "tcp",
  "application_protocol": "raw",
  "streaming": [],
  "tls_enabled": false,
  "protocol_config": { "raw": { "copy_buffer_size": 65536, "idle_timeout_ms": 60000 } },
  "enabled": true
}`,

	"domain:upstream": `### Spec & Examples: domain:upstream
Rules:
- For L7 upstreams (http1|http2|http3|grpc), timeouts (connect_ms, idle_ms, request_ms), pool (all 5 fields), buffer (all 6 fields), and health_check (BOTH passive AND active) are ALL MANDATORY in full (every numeric field > 0).
- For Raw L4 upstreams (application_protocol="raw"): omit buffer, and use check_type="tcp" (omit path & expected_statuses) in health_check.active.
- mode="dns" uses target: { "hostname": "api.internal", "port": 8080 } instead of endpoints.
- LB algorithms: round_robin, weighted_round_robin, least_conn, random, p2c, maglev, ring_hash, hash.

Example (L7 HTTP/1.1 Static Endpoints):
{
  "id": "api-backend",
  "mode": "endpoints",
  "transport_protocol": "tcp",
  "application_protocol": "http1",
  "streaming": [],
  "endpoints": [
    { "address": "10.0.1.10:8080", "weight": 100 },
    { "address": "10.0.1.11:8080", "weight": 100 }
  ],
  "load_balancer": { "algorithm": "p2c" },
  "timeouts": { "connect_ms": 500, "idle_ms": 30000, "request_ms": 15000 },
  "pool": { "concurrency_shards": 4, "max_idle_per_key": 32, "max_concurrent_streams": 128, "idle_timeout_ms": 60000, "max_lifetime_ms": 300000 },
  "buffer": { "proxy_buffering": true, "proxy_buffer_size": 16384, "client_body_buffer_size": 65536, "max_body_size": 10485760, "proxy_buffers_count": 8, "proxy_buffers_size": 16384 },
  "health_check": {
    "passive": { "enabled": true, "max_consecutive_failures": 3, "cooldown_ms": 10000 },
    "active": { "enabled": true, "interval_ms": 5000, "timeout_ms": 2000, "unhealthy_threshold": 3, "healthy_threshold": 2, "check_type": "http", "path": "/healthz", "expected_statuses": [200] }
  },
  "enabled": true
}`,

	"domain:route": `### Spec & Examples: domain:route
Rules:
- kind="l7" for http/grpc listeners, kind="l4" for raw listeners.
- listener_id and upstream_id must exist (or be created in the same bundle) and have compatible application_protocol & streaming capabilities.
- timeouts.downstream_idle_ms > 0 is MANDATORY.
- NEVER attach background plugins (health_probe, log_exporter, metrics_exporter, trace_exporter) to route.plugins — they run globally once enabled.
- match supports host (exact or *.domain), path (exact), path_prefix (longest-prefix).

Example (L7 Route with Phased Plugins):
{
  "id": "api-v1-route",
  "kind": "l7",
  "listener_id": "edge-http-8080",
  "upstream_id": "api-backend",
  "match": { "host": "api.example.com", "path_prefix": "/api/v1" },
  "timeouts": { "downstream_idle_ms": 30000 },
  "plugins": {
    "pre_route": ["edge-waf"],
    "pre_upstream": ["api-rate-limit"],
    "post_response": ["edge-sec-headers"]
  },
  "enabled": true
}`,

	"domain:tls": `### Spec & Examples: domain:tls
Rules:
- Never fabricate real private keys; provide clear placeholder PEM markers and tell the user to replace them in /tls.
- sni can be empty to auto-extract SANs/CN from cert_pem; no duplicate SNI across enabled profiles.
- versions: ["tls1.3", "tls1.2"]; alpn: ["h3", "h2", "http/1.1"] (include "h2" for HTTP/2 and gRPC).
- Optional client_ca_pem enforces mutual TLS (mTLS).

Example (TLS Profile):
{
  "id": "api-tls",
  "sni": ["api.example.com"],
  "cert_pem": "-----BEGIN CERTIFICATE-----\n<PASTE_FULLCHAIN_CERT>\n-----END CERTIFICATE-----",
  "key_pem": "-----BEGIN PRIVATE KEY-----\n<PASTE_PRIVATE_KEY>\n-----END PRIVATE KEY-----",
  "versions": ["tls1.3", "tls1.2"],
  "alpn": ["h2", "http/1.1"],
  "enabled": true
}`,

	"domain:plugin": `### Spec & Examples: domain:plugin
Rules:
- Shape: { "id": "my-plugin", "kind": "<kind>", "config": { ... }, "enabled": true }. Do NOT include "phase" (derived automatically from kind).
- Background plugins (health_probe, log_exporter, metrics_exporter, trace_exporter) run globally when enabled; never attach them to route.plugins.
- Key invariants:
  * waf_lite: config ONLY accepts { "patterns": ["../", "<script"] }.
  * https_redirect: status_code MUST be 301 or 308 (302 is rejected).
  * resource_limit: max_uri_length 64..65536, max_headers_count 8..1024, max_header_bytes 512..1048576, max_single_header_bytes 64..max_header_bytes.
  * cors / cors_preflight: allow_credentials=true FORBIDS "*" or "null" origins.
  * jwt_auth (mode="external") / openai_token_quota (mode="distributed") require etp_id; local/internal forbid etp_id.
  * Lookup specific plugin examples via velda-lookup: "plugin:<kind>".`,

	"domain:etp": `### Spec & Examples: domain:etp
Rules:
- Shape: { "id": "redis-main", "kind": "<kind>", "security": "plain"|"tls"|"mtls"|"start_tls", "pool": { "pool_size": 16, "connect_timeout_ms": 2000, "idle_timeout_ms": 60000 }, "tls": null, "settings": { ... }, "enabled": true }.
- NEVER put raw URLs (url/uri/dsn/endpoint) inside settings; always use structured host + port.
- When security is tls/mtls/start_tls, tls.tls_version must be "auto", "1.2", or "1.3".
- statsd uses settings.flavor: "standard" | "dogstatsd" (NOT dialect); clickhouse uses username + password; upstash uses token.
- Lookup specific ETP examples via velda-lookup: "etp:<kind>".

Example (Redis ETP with TLS):
{
  "id": "redis-state",
  "kind": "redis",
  "security": "tls",
  "pool": { "pool_size": 16, "connect_timeout_ms": 2000, "idle_timeout_ms": 60000 },
  "tls": { "tls_version": "1.3", "sni": "redis.internal" },
  "settings": { "host": "redis.internal", "port": 6379, "db": 0 },
  "enabled": true
}`,
}

var pluginCuratedExamples = map[string]string{
	"waf_lite": `{
  "id": "edge-waf",
  "kind": "waf_lite",
  "config": { "patterns": ["../", "/etc/passwd", "union select", "<script", "${jndi:"] },
  "enabled": true
}`,
	"rate_limit": `{
  "id": "api-rate-limit",
  "kind": "rate_limit",
  "config": {
    "algorithm": "token_bucket",
    "etp_id": null,
    "rate_per_second": 100,
    "burst_capacity": 200,
    "overdraft_percent": 5,
    "key_strategy": "client_ip",
    "key_headers": [],
    "fallback_behavior": "memory",
    "key_prefix": "velda:rl:",
    "sync_interval_ms": 200,
    "max_entries": 65536,
    "task_weight": 20
  },
  "enabled": true
}`,
	"security_headers": `{
  "id": "edge-sec-headers",
  "kind": "security_headers",
  "config": {
    "hsts": { "enable": true, "max_age_secs": 31536000, "include_subdomains": true, "preload": false },
    "frame_options": "DENY",
    "content_type_nosniff": true,
    "referrer_policy": "strict-origin-when-cross-origin",
    "cross_origin_opener_policy": "same-origin",
    "cross_origin_resource_policy": "same-origin",
    "xss_protection": "0"
  },
  "enabled": true
}`,
	"log_exporter": `{
  "id": "loki-access-logs",
  "kind": "log_exporter",
  "config": {
    "targets": [
      { "mode": "etp", "etp_id": "loki-main", "etp_kind": "loki", "format": "json", "flush_interval_ms": 1000, "max_batch_size": 500 }
    ]
  },
  "enabled": true
}`,
	"metrics_exporter": `{
  "id": "prom-and-otlp-metrics",
  "kind": "metrics_exporter",
  "config": {
    "targets": [
      { "mode": "etp", "etp_id": "otlp-main", "etp_kind": "otlp", "flush_interval_ms": 5000 }
    ]
  },
  "enabled": true
}`,
	"trace_exporter": `{
  "id": "otlp-traces",
  "kind": "trace_exporter",
  "config": {
    "targets": [
      { "etp_id": "otlp-main", "etp_kind": "otlp", "service_name": "velda-edge", "flush_interval_ms": 1000, "max_batch_size": 500, "request_timeout_ms": 5000 }
    ]
  },
  "enabled": true
}`,
}

func buildHarnessTOC() string {
	var sb strings.Builder
	sb.WriteString("HARNESS TABLE OF CONTENTS (request any ID via ```velda-lookup before guessing fields):\n")
	sb.WriteString("- Domains: domain:listener, domain:upstream, domain:route, domain:tls, domain:plugin, domain:etp\n")

	byPhase := map[string][]string{}
	for _, p := range plugin.Catalog {
		byPhase[p.Phase] = append(byPhase[p.Phase], p.Kind)
	}
	for _, ph := range []string{"pre_route", "pre_upstream", "post_response", "background"} {
		if len(byPhase[ph]) > 0 {
			fmt.Fprintf(&sb, "- Plugins [%s] (use plugin:<kind>): %s\n", ph, strings.Join(byPhase[ph], ", "))
		}
	}

	byCat := map[string][]string{}
	var cats []string
	for _, e := range etp.Catalog {
		if _, ok := byCat[e.Category]; !ok {
			cats = append(cats, e.Category)
		}
		byCat[e.Category] = append(byCat[e.Category], e.Kind)
	}
	for _, cat := range cats {
		fmt.Fprintf(&sb, "- ETPs [%s] (use etp:<kind>): %s\n", cat, strings.Join(byCat[cat], ", "))
	}
	return sb.String()
}

func summarizeDraftInventory(draft *syncbranch.WorkingDraft) string {
	if draft == nil {
		return ""
	}
	var sb strings.Builder
	sb.WriteString("WORKING DRAFT INVENTORY (IDs only; request full redacted JSON via velda-lookup draft:[\"<domain>/<id>\"]):\n")
	if len(draft.Listeners) == 0 && len(draft.Upstreams) == 0 && len(draft.Routes) == 0 &&
		len(draft.Plugins) == 0 && len(draft.ETPs) == 0 && len(draft.TLS) == 0 {
		sb.WriteString("- (empty working draft)\n")
		return sb.String()
	}
	if len(draft.Listeners) > 0 {
		items := make([]string, 0, len(draft.Listeners))
		for _, l := range draft.Listeners {
			items = append(items, fmt.Sprintf("%s (%s/%s %s)", l.ID, l.TransportProtocol, l.ApplicationProtocol, l.Address))
		}
		fmt.Fprintf(&sb, "- listeners (%d): %s\n", len(items), strings.Join(items, ", "))
	}
	if len(draft.Upstreams) > 0 {
		items := make([]string, 0, len(draft.Upstreams))
		for _, u := range draft.Upstreams {
			items = append(items, fmt.Sprintf("%s (%s/%s %s)", u.ID, u.TransportProtocol, u.ApplicationProtocol, u.Mode))
		}
		fmt.Fprintf(&sb, "- upstreams (%d): %s\n", len(items), strings.Join(items, ", "))
	}
	if len(draft.Routes) > 0 {
		items := make([]string, 0, len(draft.Routes))
		for _, r := range draft.Routes {
			items = append(items, fmt.Sprintf("%s (%s %s->%s)", r.ID, r.Kind, r.ListenerID, r.UpstreamID))
		}
		fmt.Fprintf(&sb, "- routes (%d): %s\n", len(items), strings.Join(items, ", "))
	}
	if len(draft.Plugins) > 0 {
		items := make([]string, 0, len(draft.Plugins))
		for _, p := range draft.Plugins {
			items = append(items, fmt.Sprintf("%s (%s)", p.ID, p.Kind))
		}
		fmt.Fprintf(&sb, "- plugins (%d): %s\n", len(items), strings.Join(items, ", "))
	}
	if len(draft.ETPs) > 0 {
		items := make([]string, 0, len(draft.ETPs))
		for _, e := range draft.ETPs {
			items = append(items, fmt.Sprintf("%s (%s/%s)", e.ID, e.Kind, e.Security))
		}
		fmt.Fprintf(&sb, "- etp (%d): %s\n", len(items), strings.Join(items, ", "))
	}
	if len(draft.TLS) > 0 {
		items := make([]string, 0, len(draft.TLS))
		for _, t := range draft.TLS {
			items = append(items, fmt.Sprintf("%s (sni=%v)", t.ID, t.SNI))
		}
		fmt.Fprintf(&sb, "- tls (%d): %s\n", len(items), strings.Join(items, ", "))
	}
	return sb.String()
}

func resolveDoc(docID string) (string, bool) {
	id := strings.ToLower(strings.TrimSpace(docID))
	if body, ok := domainDocs[id]; ok {
		return body, true
	}
	if strings.HasPrefix(id, "plugin:") {
		kind := strings.TrimPrefix(id, "plugin:")
		return lookupPluginDoc(kind)
	}
	if strings.HasPrefix(id, "etp:") {
		kind := strings.TrimPrefix(id, "etp:")
		return lookupETPDoc(kind)
	}
	if body, ok := domainDocs["domain:"+id]; ok {
		return body, true
	}
	return "", false
}

func lookupPluginDoc(kind string) (string, bool) {
	for _, p := range plugin.Catalog {
		if p.Kind != kind {
			continue
		}
		example := pluginCuratedExamples[kind]
		if example == "" {
			wrapper := map[string]any{
				"id":      strings.ReplaceAll(kind, "_", "-") + "-1",
				"kind":    p.Kind,
				"config":  json.RawMessage(p.Default),
				"enabled": true,
			}
			b, _ := json.MarshalIndent(wrapper, "", "  ")
			example = string(b)
		}
		attach := fmt.Sprintf("Attach to route.plugins.%s", p.Phase)
		if p.Phase == "background" {
			attach = "Global background plugin — DO NOT attach to route.plugins"
		}
		return fmt.Sprintf("### Plugin Example: plugin:%s\nPhase: %s | Category: %s\nDescription: %s\nAttachment: %s\nComplete Resource Example:\n%s",
			p.Kind, p.Phase, p.Category, p.Description, attach, example), true
	}
	return "", false
}

func lookupETPDoc(kind string) (string, bool) {
	for _, e := range etp.Catalog {
		if e.Kind != kind {
			continue
		}
		wrapper := map[string]any{
			"id":       strings.ReplaceAll(kind, "_", "-") + "-main",
			"kind":     e.Kind,
			"security": "plain",
			"pool": map[string]any{
				"pool_size":          16,
				"connect_timeout_ms": 2000,
				"idle_timeout_ms":    60000,
			},
			"tls":      nil,
			"settings": json.RawMessage(e.Default),
			"enabled":  true,
		}
		b, _ := json.MarshalIndent(wrapper, "", "  ")
		return fmt.Sprintf("### ETP Example: etp:%s\nCategory: %s\nDescription: %s\nRule: Use structured host/port fields (never raw URL/DSN).\nComplete Resource Example:\n%s",
			e.Kind, e.Category, e.Description, string(b)), true
	}
	return "", false
}

func selectInitialDocs(currentPath string, msgs []ChatMessage) []string {
	var corpus strings.Builder
	corpus.WriteString(strings.ToLower(currentPath))
	corpus.WriteByte(' ')
	if len(msgs) > 0 {
		corpus.WriteString(strings.ToLower(msgs[len(msgs)-1].Content))
	}
	text := corpus.String()

	seen := map[string]bool{}
	out := make([]string, 0, maxInitialDocs)
	add := func(id string) {
		if len(out) >= maxInitialDocs || seen[id] {
			return
		}
		if _, ok := resolveDoc(id); ok {
			seen[id] = true
			out = append(out, id)
		}
	}

	// Exact plugin/ETP mentions first (highest signal).
	for _, p := range plugin.Catalog {
		spaced := strings.ReplaceAll(p.Kind, "_", " ")
		if strings.Contains(text, p.Kind) || (len(spaced) >= 5 && strings.Contains(text, spaced)) {
			add("plugin:" + p.Kind)
		}
	}
	for _, e := range etp.Catalog {
		spaced := strings.ReplaceAll(e.Kind, "_", " ")
		if strings.Contains(text, e.Kind) || (len(spaced) >= 5 && strings.Contains(text, spaced)) {
			add("etp:" + e.Kind)
		}
	}

	// Domain keywords & current console path.
	domainTriggers := []struct {
		id       string
		keywords []string
	}{
		{"domain:listener", []string{"/listeners", "listener", "http3", "http/3", "quic", "grpc", "port ", "0.0.0.0:", "reverse proxy"}},
		{"domain:upstream", []string{"/upstreams", "upstream", "backend", "endpoint", "load_balancer", "load balancer", "health_check", "health check", "pool", "reverse proxy"}},
		{"domain:route", []string{"/routes", "route", "path_prefix", "/api", "routing", "reverse proxy"}},
		{"domain:tls", []string{"/tls", "tls", "mtls", "https", "sni", "certificate", "cert_pem"}},
		{"domain:plugin", []string{"/plugins", "plugin", "waf", "rate limit", "jwt", "cors", "cache", "auth"}},
		{"domain:etp", []string{"/etps", "etp", "redis", "loki", "otlp", "kafka", "clickhouse", "vault", "keycloak"}},
	}
	for _, dt := range domainTriggers {
		for _, kw := range dt.keywords {
			if strings.Contains(text, kw) {
				add(dt.id)
				break
			}
		}
	}
	return out
}

func inferRepairDocs(errMsg string, alreadyLoaded map[string]bool) []string {
	low := strings.ToLower(errMsg)
	candidates := []string{}
	add := func(id string) {
		if !alreadyLoaded[id] {
			candidates = append(candidates, id)
		}
	}
	if strings.Contains(low, "listener") || strings.Contains(low, "protocol_config") || strings.Contains(low, "http1") || strings.Contains(low, "http2") || strings.Contains(low, "http3") {
		add("domain:listener")
	}
	if strings.Contains(low, "upstream") || strings.Contains(low, "pool") || strings.Contains(low, "buffer") || strings.Contains(low, "health_check") || strings.Contains(low, "request_ms") {
		add("domain:upstream")
	}
	if strings.Contains(low, "route") || strings.Contains(low, "downstream_idle_ms") {
		add("domain:route")
	}
	if strings.Contains(low, "tls") || strings.Contains(low, "cert") || strings.Contains(low, "sni") {
		add("domain:tls")
	}
	if strings.Contains(low, "etp") {
		add("domain:etp")
	}
	if strings.Contains(low, "plugin") {
		add("domain:plugin")
	}
	for _, p := range plugin.Catalog {
		if strings.Contains(low, p.Kind) {
			add("plugin:" + p.Kind)
		}
	}
	for _, e := range etp.Catalog {
		if strings.Contains(low, e.Kind) {
			add("etp:" + e.Kind)
		}
	}
	return candidates
}

func extractLookupRequest(reply string) *lookupRequest {
	m := lookupBlockRe.FindStringSubmatch(reply)
	if len(m) < 2 {
		return nil
	}
	var req lookupRequest
	if err := json.Unmarshal([]byte(strings.TrimSpace(m[1])), &req); err != nil {
		return nil
	}
	if len(req.Docs) == 0 && len(req.Draft) == 0 {
		return nil
	}
	return &req
}

func resolveDraftRef(draft *syncbranch.WorkingDraft, ref string) (string, bool) {
	if draft == nil {
		return "", false
	}
	parts := strings.SplitN(strings.TrimSpace(ref), "/", 2)
	if len(parts) != 2 {
		return "", false
	}
	domain, id := strings.ToLower(parts[0]), parts[1]
	var target any
	switch domain {
	case "listeners", "listener":
		for _, x := range draft.Listeners {
			if x.ID == id {
				target = x
				break
			}
		}
	case "upstreams", "upstream":
		for _, x := range draft.Upstreams {
			if x.ID == id {
				target = x
				break
			}
		}
	case "routes", "route":
		for _, x := range draft.Routes {
			if x.ID == id {
				target = x
				break
			}
		}
	case "plugins", "plugin":
		for _, x := range draft.Plugins {
			if x.ID == id {
				target = x
				break
			}
		}
	case "etp", "etps":
		for _, x := range draft.ETPs {
			if x.ID == id {
				target = x
				break
			}
		}
	case "tls":
		for _, x := range draft.TLS {
			if x.ID == id {
				target = map[string]any{
					"id":       x.ID,
					"sni":      x.SNI,
					"versions": x.Versions,
					"alpn":     x.ALPN,
					"enabled":  x.Enabled,
				}
				break
			}
		}
	}
	if target == nil {
		return "", false
	}
	raw, err := json.MarshalIndent(target, "", "  ")
	if err != nil {
		return "", false
	}
	redacted := secretbox.RedactJSON(raw, secretbox.AllConfigSecretKeys())
	return fmt.Sprintf("### Working Draft Resource (Redacted): %s/%s\n%s", domain, id, string(redacted)), true
}

func fulfillLookup(req *lookupRequest, loaded map[string]bool, draft *syncbranch.WorkingDraft) (string, []string) {
	var sb strings.Builder
	var added []string
	count := 0

	for _, id := range req.Docs {
		if count >= maxLookupItems {
			break
		}
		norm := strings.ToLower(strings.TrimSpace(id))
		if loaded[norm] {
			continue
		}
		if body, ok := resolveDoc(norm); ok {
			loaded[norm] = true
			added = append(added, norm)
			sb.WriteString(body)
			sb.WriteString("\n\n")
			count++
		}
	}

	for _, ref := range req.Draft {
		if count >= maxLookupItems {
			break
		}
		key := "draft:" + strings.TrimSpace(ref)
		if loaded[key] {
			continue
		}
		if body, ok := resolveDraftRef(draft, ref); ok {
			loaded[key] = true
			added = append(added, key)
			sb.WriteString(body)
			sb.WriteString("\n\n")
			count++
		}
	}

	if sb.Len() == 0 {
		return "No new harness entries matched your lookup request. Proceed with your answer using the loaded specifications.", added
	}
	return "HARNESS LOOKUP RESULT:\n" + sb.String() + "Now answer the user concisely and emit a single ```velda-config JSON block if proposing changes.", added
}

func sortedLoadedKeys(m map[string]bool) []string {
	out := make([]string, 0, len(m))
	for k := range m {
		out = append(out, k)
	}
	sort.Strings(out)
	return out
}
