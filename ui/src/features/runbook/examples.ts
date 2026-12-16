import type { EtpProviderSpec } from '../etps/catalog';
import type { PluginCatalogEntry } from '../../api/types';

export const EXAMPLE_E2E_BUNDLE = `{
  "mode": "merge",
  "listeners": [
    {
      "id": "public-http-8080",
      "address": "0.0.0.0:8080",
      "protocol": "http",
      "streaming": [],
      "tls_enabled": false,
      "telemetry_sampling": { "rate": 0.1 },
      "protocol_config": {
        "http1": {
          "max_body_size": 10485760,
          "max_header_size": 16384,
          "idle_timeout_ms": 60000,
          "max_keepalive_requests": 1000,
          "header_read_timeout_ms": 10000,
          "client_body_buffer_size": 65536,
          "initial_buffer_capacity": 8192,
          "shrink_threshold": 65536
        },
        "http2": {
          "max_body_size": 10485760,
          "max_header_size": 16384,
          "idle_timeout_ms": 60000,
          "max_concurrent_streams": 128,
          "initial_connection_window_size": 1048576,
          "initial_stream_window_size": 65535,
          "max_frame_size": 16384,
          "enable_push": false,
          "max_consecutive_resets": 10,
          "max_pending_control_frames": 100,
          "max_continuation_frames": 10,
          "max_send_buffer_size": 1048576,
          "max_requests_per_connection": 10000,
          "max_connection_duration_secs": 3600
        }
      },
      "enabled": true
    }
  ],
  "upstreams": [
    {
      "id": "orders-api-pool",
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
      "pool": {
        "concurrency_shards": 4,
        "max_idle_per_key": 32,
        "max_concurrent_streams": 128,
        "idle_timeout_ms": 60000,
        "max_lifetime_ms": 300000
      },
      "buffer": {
        "proxy_buffering": true,
        "proxy_buffer_size": 16384,
        "client_body_buffer_size": 65536,
        "max_body_size": 10485760,
        "proxy_buffers_count": 8,
        "proxy_buffers_size": 16384
      },
      "health_check": {
        "passive": { "enabled": true, "max_consecutive_failures": 3, "cooldown_ms": 10000 },
        "active": {
          "enabled": true,
          "interval_ms": 5000,
          "timeout_ms": 2000,
          "unhealthy_threshold": 3,
          "healthy_threshold": 2,
          "check_type": "http",
          "path": "/healthz",
          "expected_statuses": [200]
        }
      },
      "enabled": true
    }
  ],
  "plugins": [
    { "id": "edge-waf", "kind": "waf_lite", "config": { "patterns": ["../", "/etc/passwd", "<script"] }, "enabled": true },
    {
      "id": "orders-rl",
      "kind": "rate_limit",
      "config": {
        "algorithm": "token_bucket",
        "etp_id": null,
        "rate_per_second": 200,
        "burst_capacity": 400,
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
    },
    { "id": "edge-sec-headers", "kind": "security_headers", "config": { "frame_options": "DENY", "content_type_nosniff": true }, "enabled": true }
  ],
  "routes": [
    {
      "id": "orders-v1",
      "kind": "l7",
      "listener_id": "public-http-8080",
      "upstream_id": "orders-api-pool",
      "match": { "host": "api.example.com", "path_prefix": "/v1/orders" },
      "timeouts": { "downstream_idle_ms": 30000 },
      "plugins": {
        "pre_route": ["edge-waf"],
        "pre_upstream": ["orders-rl"],
        "post_response": ["edge-sec-headers"]
      },
      "enabled": true
    }
  ]
}`;

export const LISTENER_EXAMPLES: Record<
  'http' | 'http3' | 'grpc' | 'tcp' | 'xdp' | 'ai',
  { title: string; summary: string; code: string }
> = {
  http: {
    title: 'TCP HTTP/1.1 + HTTP/2 Listener (Port 443)',
    summary: 'Declares both mandatory http1 and http2 protocol_config blocks for ALPN negotiation over TLS.',
    code: `{
  "id": "edge-https-443",
  "address": "0.0.0.0:443",
  "protocol": "http",
  "streaming": ["server"],
  "tls_enabled": true,
  "telemetry_sampling": { "rate": 0.05 },
  "protocol_config": {
    "http1": {
      "max_body_size": 10485760,
      "max_header_size": 16384,
      "idle_timeout_ms": 60000,
      "max_keepalive_requests": 1000,
      "header_read_timeout_ms": 10000,
      "client_body_buffer_size": 65536,
      "initial_buffer_capacity": 8192,
      "shrink_threshold": 65536
    },
    "http2": {
      "max_body_size": 10485760,
      "max_header_size": 16384,
      "idle_timeout_ms": 60000,
      "max_concurrent_streams": 128,
      "initial_connection_window_size": 1048576,
      "initial_stream_window_size": 65535,
      "max_frame_size": 16384,
      "enable_push": false,
      "max_consecutive_resets": 10,
      "max_pending_control_frames": 100,
      "max_continuation_frames": 10,
      "max_send_buffer_size": 1048576,
      "max_requests_per_connection": 10000,
      "max_connection_duration_secs": 3600
    }
  },
  "enabled": true
}`,
  },
  http3: {
    title: 'UDP HTTP/3 (QUIC) Listener (Port 443)',
    summary: 'Uses QUIC/UDP transport implicitly via protocol="http3" with mandatory tls_enabled: true and explicit QPACK/stream limits.',
    code: `{
  "id": "edge-http3-443",
  "address": "0.0.0.0:443",
  "protocol": "http3",
  "streaming": [],
  "tls_enabled": true,
  "telemetry_sampling": { "rate": 0.05 },
  "protocol_config": {
    "http3": {
      "max_body_size": 10485760,
      "max_header_size": 16384,
      "idle_timeout_ms": 60000,
      "max_concurrent_streams": 128,
      "max_concurrent_uni_streams": 32,
      "max_qpack_table_capacity": 4096
    }
  },
  "enabled": true
}`,
  },
  grpc: {
    title: 'Dedicated gRPC Ingress Listener (Port 9090)',
    summary: 'Strictly isolated gRPC pipeline (no HTTP route mixing) with full bidirectional streaming.',
    code: `{
  "id": "edge-grpc-9090",
  "address": "0.0.0.0:9090",
  "protocol": "grpc_h2",
  "streaming": ["client", "server"],
  "tls_enabled": true,
  "telemetry_sampling": { "rate": 0.1 },
  "protocol_config": {
    "grpc": {
      "max_message_size": 4194304,
      "max_header_size": 16384,
      "idle_timeout_ms": 60000,
      "max_concurrent_streams": 256,
      "keepalive_ping_interval_ms": 30000,
      "keepalive_ping_timeout_ms": 10000,
      "max_call_duration_ms": 60000
    }
  },
  "enabled": true
}`,
  },
  tcp: {
    title: 'L4 Direct TCP Pass-Through Listener (Port 5432)',
    summary: 'Direct L4 TCP forwarding without L7 parsing (omit telemetry_sampling for L4 listeners).',
    code: `{
  "id": "edge-pg-5432",
  "address": "0.0.0.0:5432",
  "protocol": "tcp",
  "streaming": [],
  "tls_enabled": false,
  "protocol_config": {
    "tcp": {
      "copy_buffer_size": 65536,
      "idle_timeout_ms": 300000
    }
  },
  "enabled": true
}`,
  },
  xdp: {
    title: 'AF_XDP Kernel-Bypass UDP Listener (Strict Zero-Copy)',
    summary: 'Attaches directly to NIC RX/TX queues via velda-xdp with explicit 3-way zero_copy_mode (copy | zero_copy | auto).',
    code: `{
  "id": "edge-xdp-udp-9000",
  "address": "0.0.0.0:9000",
  "protocol": "udp",
  "streaming": [],
  "tls_enabled": false,
  "ingress_engine": {
    "kind": "xdp",
    "mode": "af_xdp",
    "interface": "eth0",
    "attach_mode": "drv",
    "zero_copy_mode": "zero_copy",
    "umem_frames": 4096,
    "frame_size": 2048
  },
  "protocol_config": {},
  "enabled": true
}`,
  },
  ai: {
    title: 'Dedicated AI Gateway Listener (OpenAI SSE Streaming)',
    summary: 'Isolated protocol="ai" pipeline with mandatory streaming, exact model-to-upstream map, and mandatory Quota ETP ledger.',
    code: `{
  "id": "ai-gateway-443",
  "address": "0.0.0.0:443",
  "protocol": "ai",
  "streaming": ["server"],
  "tls_enabled": true,
  "telemetry_sampling": { "rate": 0.1 },
  "protocol_config": {
    "ai": {
      "quota_etp_id": "valkey-ai-quota",
      "models": {
        "llama-3.3-70b-instruct": "vllm-llama70b",
        "qwen2.5-72b-instruct": "vllm-llama70b"
      },
      "require_streaming": true,
      "overdraft_percent": 5
    }
  },
  "enabled": true
}`,
  },
};

export const UPSTREAM_EXAMPLES: Record<'l7_endpoints' | 'dns_grpc' | 'tcp_l4', { title: string; summary: string; code: string }> = {
  l7_endpoints: {
    title: 'L7 HTTP/1.1 Static Endpoints Pool (Full Schema)',
    summary: 'Includes all mandatory timeouts, per-core sharded pool, L7 buffer, and both passive + active health checks.',
    code: `{
  "id": "checkout-http-pool",
  "mode": "endpoints",
  "transport_protocol": "tcp",
  "application_protocol": "http1",
  "streaming": [],
  "endpoints": [
    { "address": "10.0.10.11:8080", "weight": 100 },
    { "address": "10.0.10.12:8080", "weight": 100 }
  ],
  "load_balancer": { "algorithm": "p2c" },
  "timeouts": { "connect_ms": 500, "idle_ms": 30000, "request_ms": 15000 },
  "pool": {
    "concurrency_shards": 4,
    "max_idle_per_key": 32,
    "max_concurrent_streams": 128,
    "idle_timeout_ms": 60000,
    "max_lifetime_ms": 300000
  },
  "buffer": {
    "proxy_buffering": true,
    "proxy_buffer_size": 16384,
    "client_body_buffer_size": 65536,
    "max_body_size": 10485760,
    "proxy_buffers_count": 8,
    "proxy_buffers_size": 16384
  },
  "health_check": {
    "passive": { "enabled": true, "max_consecutive_failures": 3, "cooldown_ms": 10000 },
    "active": {
      "enabled": true,
      "interval_ms": 5000,
      "timeout_ms": 2000,
      "unhealthy_threshold": 3,
      "healthy_threshold": 2,
      "check_type": "http",
      "path": "/healthz",
      "expected_statuses": [200]
    }
  },
  "enabled": true
}`,
  },
  dns_grpc: {
    title: 'DNS-Discovered gRPC Upstream (LeastConn + Streaming)',
    summary: 'Resolves backend IPs dynamically via DNS in background (zero DNS I/O on hot path) with least_conn balancing.',
    code: `{
  "id": "inference-grpc-pool",
  "mode": "dns",
  "transport_protocol": "tcp",
  "application_protocol": "grpc_h2",
  "streaming": ["client", "server"],
  "target": { "hostname": "inference.svc.cluster.local", "port": 50051 },
  "load_balancer": { "algorithm": "least_conn" },
  "timeouts": { "connect_ms": 1000, "idle_ms": 120000, "request_ms": 60000 },
  "pool": {
    "concurrency_shards": 4,
    "max_idle_per_key": 16,
    "max_concurrent_streams": 256,
    "idle_timeout_ms": 120000,
    "max_lifetime_ms": 600000
  },
  "buffer": {
    "proxy_buffering": false,
    "proxy_buffer_size": 16384,
    "client_body_buffer_size": 65536,
    "max_body_size": 16777216,
    "proxy_buffers_count": 8,
    "proxy_buffers_size": 16384
  },
  "health_check": {
    "passive": { "enabled": true, "max_consecutive_failures": 3, "cooldown_ms": 15000 },
    "active": {
      "enabled": false,
      "interval_ms": 10000,
      "timeout_ms": 2000,
      "unhealthy_threshold": 3,
      "healthy_threshold": 2,
      "check_type": "tcp"
    }
  },
  "enabled": true
}`,
  },
  tcp_l4: {
    title: 'L4 TCP Upstream (Omit L7 Buffer)',
    summary: 'L4 TCP pools omit the L7 buffer block and use TCP active health checks.',
    code: `{
  "id": "pg-primary-l4",
  "mode": "endpoints",
  "transport_protocol": "tcp",
  "application_protocol": "tcp",
  "streaming": [],
  "endpoints": [{ "address": "10.0.20.5:5432", "weight": 100 }],
  "load_balancer": { "algorithm": "round_robin" },
  "timeouts": { "connect_ms": 1000, "idle_ms": 300000, "request_ms": 300000 },
  "pool": {
    "concurrency_shards": 2,
    "max_idle_per_key": 16,
    "max_concurrent_streams": 1,
    "idle_timeout_ms": 300000,
    "max_lifetime_ms": 3600000
  },
  "health_check": {
    "passive": { "enabled": true, "max_consecutive_failures": 2, "cooldown_ms": 10000 },
    "active": {
      "enabled": true,
      "interval_ms": 5000,
      "timeout_ms": 1000,
      "unhealthy_threshold": 2,
      "healthy_threshold": 2,
      "check_type": "tcp"
    }
  },
  "enabled": true
}`,
  },
};

export const ROUTE_EXAMPLE_L7 = `{
  "id": "api-payments-route",
  "kind": "l7",
  "listener_id": "edge-https-443",
  "upstream_id": "checkout-http-pool",
  "match": {
    "host": "api.example.com",
    "path_prefix": "/v1/payments"
  },
  "timeouts": { "downstream_idle_ms": 30000 },
  "plugins": {
    "pre_route": ["edge-resource-limit", "edge-waf"],
    "pre_upstream": ["payments-jwt-auth", "payments-rate-limit"],
    "post_response": ["edge-sec-headers", "edge-compress"]
  },
  "enabled": true
}`;

export const ROUTE_EXAMPLE_L4 = `{
  "id": "pg-l4-route",
  "kind": "l4",
  "listener_id": "edge-pg-5432",
  "upstream_id": "pg-primary-l4",
  "match": { "protocol": "tcp" },
  "timeouts": { "downstream_idle_ms": 300000 },
  "enabled": true
}`;

export const ROUTE_EXAMPLE_CONTAINER = `{
  "id": "edge-auth-wasm-route",
  "kind": "l7",
  "listener_id": "edge-https-443",
  "target": {
    "type": "container",
    "container_id": "token-signer-edge"
  },
  "match": {
    "host": "edge.example.com",
    "path_prefix": "/v1/sign"
  },
  "timeouts": { "downstream_idle_ms": 15000 },
  "enabled": true
}`;

export const CONTAINER_EXAMPLE = `{
  "id": "token-signer-edge",
  "wasm_sha256": "e3b0c44298fc1c149afbf4c8996fb924...",
  "max_memory_bytes": 16777216,
  "max_exec_ms": 25,
  "idle_ttl_secs": 300,
  "allowed_etps": ["valkey-sessions", "postgres-read"],
  "env": {
    "JWT_SIGNING_KEY": "vseal:v1:•••••••• (sealed write-only, unsealed in DP RAM only)",
    "ENVIRONMENT": "production"
  },
  "enabled": true
}`;

export const LLM_UPSTREAM_EXAMPLE = `{
  "id": "vllm-llama70b",
  "transport_protocol": "http1",
  "models": ["llama-3.3-70b-instruct", "qwen2.5-72b-instruct"],
  "endpoints": [
    { "address": "10.20.0.11:8000", "weight": 100 },
    { "address": "10.20.0.12:8000", "weight": 100 }
  ],
  "ttft_timeout_ms": 30000,
  "max_in_flight_per_endpoint": 64,
  "kv_cache_affinity": true,
  "base_path": "/v1",
  "tls_enabled": false,
  "api_key": "vseal:v1:•••••••• (optional write-only DP-sealed Bearer key)",
  "enabled": true
}`;

export const AI_KEY_EXAMPLE = `{
  "id": "prod-coding-agent",
  "display_name": "Production Coding Agent",
  "full_access": false,
  "allowed_models": ["llama-3.3-70b-instruct"],
  "limit_5h_tokens": 5000000,
  "limit_7d_tokens": 50000000,
  "max_in_flight": 16,
  "expires_at": "2027-01-01T00:00:00Z",
  "enabled": true
}`;

export const OBS_CONNECTION_EXAMPLE = `{
  "id": "prom-prod-main",
  "name": "Production Prometheus",
  "kind": "prometheus",
  "url": "https://prometheus.internal:9090",
  "auth_type": "bearer",
  "credentials": "•••••••• (AES-256-GCM encrypted at rest)",
  "timeout_ms": 8000,
  "is_default": true
}`;

export const OBS_ALERT_RULE_EXAMPLE = `{
  "name": "High 5xx Error Ratio",
  "connection_id": "prom-prod-main",
  "query": "sum(rate(velda_requests_total{status=~\\"5..\\"}[5m])) / sum(rate(velda_requests_total[5m])) > 0.02",
  "severity": "critical",
  "for_duration_secs": 120,
  "cooldown_secs": 300,
  "enabled": true
}`;

export const TLS_EXAMPLE_MTLS = `{
  "id": "api-mtls-profile",
  "sni": ["api.example.com", "*.api.example.com"],
  "cert_pem": "-----BEGIN CERTIFICATE-----\\n<FULLCHAIN_CERT_PEM>\\n-----END CERTIFICATE-----",
  "key_pem": "-----BEGIN PRIVATE KEY-----\\n<PRIVATE_KEY_PEM_ENCRYPTED_AT_REST>\\n-----END PRIVATE KEY-----",
  "client_ca_pem": "-----BEGIN CERTIFICATE-----\\n<OPTIONAL_MTLS_CLIENT_CA_PEM>\\n-----END CERTIFICATE-----",
  "versions": ["tls1.3", "tls1.2"],
  "alpn": ["h3", "h2", "http/1.1"],
  "enabled": true
}`;

interface PluginGuide {
  whenToUse: string;
  example: Record<string, unknown>;
}

const CURATED_PLUGIN_GUIDES: Record<string, PluginGuide> = {
  waf_lite: {
    whenToUse:
      'Runs in pre_route on the raw pre-normalized URI across HTTP/1.1, HTTP/2, and HTTP/3 using an Aho-Corasick automaton so path traversal (../) and XSS/SQLi signatures are rejected before routing.',
    example: {
      id: 'edge-waf-core',
      kind: 'waf_lite',
      config: { patterns: ['../', '/etc/passwd', 'union select', '<script', '${jndi:'] },
      enabled: true,
    },
  },
  https_redirect: {
    whenToUse:
      'Attach to a plaintext HTTP (:80) route to permanently redirect browsers to HTTPS. Only 301 or 308 are permitted (308 preserves HTTP method & body).',
    example: {
      id: 'force-https-308',
      kind: 'https_redirect',
      config: { status_code: 308, https_port: 443 },
      enabled: true,
    },
  },
  ip_filter: {
    whenToUse:
      'Enforce strict allow-lists (e.g. corporate VPN / internal subnets) or deny-lists at the earliest pre_route stage using radix CIDR lookup.',
    example: {
      id: 'internal-admin-allow',
      kind: 'ip_filter',
      config: { mode: 'allow', allow_cidrs: ['10.0.0.0/8', '192.168.10.0/24'], deny_cidrs: [] },
      enabled: true,
    },
  },
  rate_limit: {
    whenToUse:
      'Protect upstreams against traffic spikes using per-core sharded token buckets. Leave etp_id: null for zero-latency local enforcement, or point etp_id to a Redis/Valkey ETP for cluster-wide limits.',
    example: {
      id: 'api-tenant-rate-limit',
      kind: 'rate_limit',
      config: {
        algorithm: 'token_bucket',
        etp_id: null,
        rate_per_second: 150,
        burst_capacity: 300,
        overdraft_percent: 5,
        key_strategy: 'hierarchical',
        key_headers: ['x-tenant-id', 'client_ip'],
        fallback_behavior: 'memory',
        key_prefix: 'velda:rl:',
        sync_interval_ms: 200,
        max_entries: 65536,
        task_weight: 20,
      },
      enabled: true,
    },
  },
  jwt_auth: {
    whenToUse:
      'Validate Bearer JWTs on the edge before traffic touches backend services. Use mode="internal" for symmetric/static keys or mode="external" with an OIDC/Keycloak/Okta ETP for rotating JWKS.',
    example: {
      id: 'api-jwt-verify',
      kind: 'jwt_auth',
      config: {
        mode: 'internal',
        algorithm: 'HS256',
        secret_key: 'replace-with-32-byte-min-hmac-secret-key',
        token_sources: [{ type: 'header', name: 'authorization', prefix: 'Bearer ' }],
        validate_exp: true,
        clock_skew_secs: 60,
        claims_to_headers: { sub: 'x-user-id', role: 'x-user-role' },
        assert_claims: { aud: 'velda-api' },
        cache_ttl_secs: 300,
      },
      enabled: true,
    },
  },
  security_headers: {
    whenToUse:
      'Inject hardened browser defense headers (HSTS, X-Frame-Options, nosniff, Referrer-Policy, COOP/CORP) in post_response on every public web/API route.',
    example: {
      id: 'web-security-headers',
      kind: 'security_headers',
      config: {
        hsts: { enable: true, max_age_secs: 31536000, include_subdomains: true, preload: false },
        frame_options: 'DENY',
        content_type_nosniff: true,
        referrer_policy: 'strict-origin-when-cross-origin',
        cross_origin_opener_policy: 'same-origin',
        cross_origin_resource_policy: 'same-origin',
        xss_protection: '0',
      },
      enabled: true,
    },
  },
  log_exporter: {
    whenToUse:
      'Global background plugin (do NOT attach to routes). Batches structured JSON access logs on shadow workers to stdout or Loki/ClickHouse/Kafka/S3/OTLP ETPs with zero hot-path blocking.',
    example: {
      id: 'prod-loki-logs',
      kind: 'log_exporter',
      config: {
        targets: [
          {
            mode: 'etp',
            etp_id: 'loki-main',
            etp_kind: 'loki',
            format: 'json',
            flush_interval_ms: 1000,
            max_batch_size: 500,
          },
        ],
      },
      enabled: true,
    },
  },
  metrics_exporter: {
    whenToUse:
      'Global background plugin. Exposes a Prometheus /metrics scrape endpoint and/or pushes aggregated telemetry to OTLP or StatsD ETPs.',
    example: {
      id: 'prod-prom-metrics',
      kind: 'metrics_exporter',
      config: {
        targets: [
          {
            mode: 'pull',
            listen: '0.0.0.0:9100',
            path: '/metrics',
            protocol: 'http',
            scrape: { timeout_ms: 5000, max_concurrency: 16, max_buffer_size_kb: 512 },
            tls: { mode: 'none', cert_file: null, key_file: null, client_ca_file: null },
            cors: { enabled: false, allow_origins: [], allow_methods: ['GET'], allow_headers: [] },
            auth: { mode: 'none', token: null, username: null, password: null },
          },
        ],
      },
      enabled: true,
    },
  },
};

export function buildPluginGuide(p: PluginCatalogEntry): { whenToUse: string; exampleJson: string } {
  const curated = CURATED_PLUGIN_GUIDES[p.kind];
  if (curated) {
    return {
      whenToUse: curated.whenToUse,
      exampleJson: JSON.stringify(curated.example, null, 2),
    };
  }
  const phaseHint =
    p.phase === 'background'
      ? 'Global background plugin running on shadow workers once enabled — do NOT attach to route.plugins.'
      : `Executes during the ${p.phase} pipeline stage — reference its ID inside route.plugins.${p.phase}.`;
  const exampleObj = {
    id: `${p.kind.replace(/_/g, '-')}-prod`,
    kind: p.kind,
    config: p.default_config ?? {},
    enabled: true,
  };
  return {
    whenToUse: `${p.description}. ${phaseHint}`,
    exampleJson: JSON.stringify(exampleObj, null, 2),
  };
}

export function buildEtpExample(item: EtpProviderSpec): string {
  const settings: Record<string, unknown> = { ...item.defaultSettings };
  for (const f of item.fields) {
    if (f.uiOnly) continue;
    const cur = settings[f.key];
    if (cur !== undefined && cur !== '') continue;
    if (!f.required) continue;
    if (f.type === 'number') settings[f.key] = 443;
    else if (f.type === 'boolean') settings[f.key] = true;
    else if (f.type === 'string_list') settings[f.key] = ['10.0.5.10:9092'];
    else if (f.type === 'password') settings[f.key] = '<REPLACE_WITH_SECRET>';
    else if (f.options && f.options.length > 0) settings[f.key] = f.options[0].value;
    else settings[f.key] = f.placeholder || `${item.kind}.internal`;
  }
  const security = item.defaultSecurity || 'plain';
  const needsTls = security !== 'plain';
  return JSON.stringify(
    {
      id: `${item.kind.replace(/_/g, '-')}-main`,
      kind: item.kind,
      security,
      pool: {
        prewarm: 0,
        connect_timeout_ms: 2000,
        idle_timeout_ms: 60000,
      },
      tls: needsTls ? { tls_version: '1.3', sni: String(settings.host ?? `${item.kind}.internal`) } : null,
      settings,
      enabled: true,
    },
    null,
    2,
  );
}
