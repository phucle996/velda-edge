export interface EnvVarDoc {
  name: string;
  defaultVal: string;
  required?: boolean;
  description: string;
}

export interface FieldDoc {
  field: string;
  type: string;
  required?: boolean;
  values: string;
  notes: string;
}

export interface PlaybookItem {
  id: string;
  severity: 'red' | 'amber' | 'blue';
  title: string;
  symptom: string;
  cause: string;
  steps: string[];
  command?: string;
}

export const ENV_VARS_CP: EnvVarDoc[] = [
  { name: 'VELDA_CP_ADMIN_ADDR', defaultVal: ':8080', description: 'Bind address for Admin API, Console UI, /healthz, and /metrics.' },
  { name: 'VELDA_CP_SYNC_ADDR', defaultVal: ':8443', description: 'Dedicated stateless Sync port serving GET /api/v1/sync/snapshot and /metrics.' },
  { name: 'VELDA_CP_DATABASE_URL', defaultVal: '(empty → SQLite)', description: 'PostgreSQL DSN (postgres://...) for Multi-Replica HA mode with LISTEN/NOTIFY.' },
  { name: 'VELDA_CP_SQLITE_PATH', defaultVal: './data/velda-cp.db', description: 'Embedded SQLite file path when VELDA_CP_DATABASE_URL is unset (single-node mode).' },
  { name: 'VELDA_CP_SECRET_KEY', defaultVal: '(none)', required: true, description: 'Master key (32+ random bytes) for AES-256-GCM encryption at rest (TLS keys, ETPs, Plugins, Upstreams, Obs, OIDC, TOTP).' },
  { name: 'VELDA_CP_SECRET_KEY_PREV', defaultVal: '(none)', description: 'Comma-separated previous master keys accepted for fallback decryption during zero-downtime key rotation.' },
  { name: 'VELDA_CP_ADMIN_TLS_CERT_FILE', defaultVal: '(plain HTTP)', description: 'PEM certificate chain for Admin/Console HTTPS. Automatically enables Secure session cookies.' },
  { name: 'VELDA_CP_ADMIN_TLS_KEY_FILE', defaultVal: '(plain HTTP)', description: 'PEM private key matching VELDA_CP_ADMIN_TLS_CERT_FILE.' },
  { name: 'VELDA_CP_SYNC_TLS_CERT_FILE', defaultVal: '(plain HTTP)', description: 'PEM certificate chain for Sync port HTTPS.' },
  { name: 'VELDA_CP_SYNC_TLS_KEY_FILE', defaultVal: '(plain HTTP)', description: 'PEM private key matching VELDA_CP_SYNC_TLS_CERT_FILE.' },
  { name: 'VELDA_CP_SYNC_TLS_CLIENT_CA_FILE', defaultVal: '(none)', description: 'Client CA PEM on Sync port — enables mandatory mTLS authentication for velda-sync.' },
  { name: 'VELDA_CP_ADMIN_USER', defaultVal: 'admin', description: 'Initial bootstrap super-admin username (only used when users table is empty).' },
  { name: 'VELDA_CP_ADMIN_PASSWORD', defaultVal: 'velda-admin', description: 'Initial bootstrap password. If omitted, forces password change on first login.' },
  { name: 'VELDA_CP_COOKIE_SECURE', defaultVal: 'auto (true with TLS)', description: 'Force Secure flag on velda_session cookie (set true behind HTTPS reverse proxy).' },
  { name: 'VELDA_CP_AUDIT_RETENTION_DAYS', defaultVal: '30', description: 'Compressed audit log batch retention window (1–365 days).' },
  { name: 'VELDA_CP_AI_PROVIDER', defaultVal: '(unset)', description: 'Optional env fallback for AI Copilot provider (openai | gemini | anthropic) when not configured in UI.' },
  { name: 'VELDA_CP_AI_ENDPOINT', defaultVal: '(provider default)', description: 'Optional custom base URL for AI Copilot (e.g. http://ollama.internal:11434/v1).' },
  { name: 'VELDA_CP_AI_MODEL', defaultVal: '(provider default)', description: 'Optional default LLM model ID for AI Copilot.' },
  { name: 'VELDA_CP_AI_API_KEY', defaultVal: '(none)', description: 'Optional fallback API key for AI Copilot (prefer configuring in UI for DB encryption via secretbox).' },
  { name: 'GIN_MODE', defaultVal: 'release', description: 'HTTP router mode (release | debug).' },
];

export const ENV_VARS_SYNC: EnvVarDoc[] = [
  { name: 'VELDA_SYNC_MODE', defaultVal: 'standalone', required: true, description: 'Sync source mode: control_plane (HTTP/mTLS pull) or standalone (local config dir).' },
  { name: 'VELDA_CONTROL_PLANE_ENDPOINT', defaultVal: '(none)', required: true, description: 'Full CP snapshot URL, e.g. https://cp.internal:8443/api/v1/sync/snapshot.' },
  { name: 'VELDA_STORAGE_DIR', defaultVal: '/var/lib/velda', required: true, description: 'Persistent LKG directory where compiled binary artifacts (*.bin) and config JSON are stored atomically.' },
  { name: 'VELDA_STAGING_DIR', defaultVal: '<storage>/staging', description: 'Staging directory for validating candidate snapshots before atomic commit to LKG.' },
  { name: 'VELDA_SOCKET_PATH', defaultVal: '/run/velda/edge.sock', required: true, description: 'Unix Domain Socket used to signal velda-edge for atomic zero-downtime hot reload.' },
  { name: 'VELDA_POLL_INTERVAL_MS', defaultVal: '5000', description: 'Control Plane poll cadence in milliseconds (e.g. 1000–5000ms). 304 Not Modified costs zero DB I/O.' },
  { name: 'VELDA_CONTROL_PLANE_TIMEOUT_MS', defaultVal: '10000', description: 'HTTP timeout in ms when fetching snapshots from Control Plane.' },
  { name: 'VELDA_SYNC_API_KEY', defaultVal: '(none)', required: true, description: 'API Key (vld_ak_..., with releases:sync permission created under Users & Access -> New API Token) sent as X-Velda-Api-Key.' },
  { name: 'VELDA_SYNC_API_SECRET', defaultVal: '(none)', required: true, description: 'API Secret (vld_sk_..., shown once on creation) sent as X-Velda-Api-Secret. Rotate zero-downtime by creating a new key before revoking the old one; if sync fails, LKG is preserved.' },
  { name: 'VELDA_CA_CERT', defaultVal: '(system CAs)', description: 'Custom CA PEM path to verify Control Plane Sync TLS certificate.' },
  { name: 'VELDA_CLIENT_CERT', defaultVal: '(none)', description: 'Client certificate PEM path for mTLS with Control Plane Sync port.' },
  { name: 'VELDA_CLIENT_KEY', defaultVal: '(none)', description: 'Client private key PEM path for mTLS with Control Plane Sync port.' },
  { name: 'VELDA_CONFIG_DIR', defaultVal: '(standalone only)', description: 'Local manifest.json directory when VELDA_SYNC_MODE=standalone.' },
  { name: 'VELDA_SYNC_LOG_LEVEL / FORMAT', defaultVal: 'info / text', description: 'Log verbosity (trace|debug|info|warn|error; falls back to RUST_LOG) and format (text|json).' },
];

export const ENV_VARS_EDGE: EnvVarDoc[] = [
  { name: 'VELDA_STORAGE_DIR', defaultVal: '/var/lib/velda', required: true, description: 'LKG storage root containing compiled runtime/*.bin artifacts. Must match velda-sync.' },
  { name: 'VELDA_SOCKET_PATH', defaultVal: '/run/velda/edge.sock', required: true, description: 'Unix Domain Socket path listening for atomic hot-reload IPC signals from velda-sync.' },
  { name: 'RUST_LOG', defaultVal: 'info', description: 'Tracing filter directive (e.g. info, velda_edge=debug, velda_plugin=info).' },
  { name: 'NO_COLOR', defaultVal: '(unset)', description: 'Disable ANSI color codes in startup banner and stderr logs.' },
];

export const DOMAIN_SCHEMAS: Record<
  'listeners' | 'upstreams' | 'tls' | 'routes' | 'containers' | 'llmUpstreams' | 'aiKeys',
  FieldDoc[]
> = {
  listeners: [
    { field: 'id', type: 'string', required: true, values: '[a-z0-9-_]+', notes: 'Unique listener identifier referenced by routes.' },
    { field: 'address', type: 'string', required: true, values: 'IP:PORT (e.g. 0.0.0.0:443)', notes: 'Must not conflict with another enabled listener on the same socket transport (TCP vs UDP).' },
    { field: 'protocol', type: 'enum', required: true, values: 'tcp | udp | http | http3 | grpc_h2 | grpc_h3 | etp | ai', notes: 'Declares both transport (TCP vs UDP) and isolated pipeline upfront: zero hot-path sniffing.' },
    { field: 'ingress_engine', type: 'object', values: 'socket | xdp (pass_filter | af_xdp, attach_mode: skb|drv|hw, zero_copy_mode: copy|zero_copy|auto)', notes: 'Socket uses velda-sock (SO_REUSEPORT/TFO/BBR). XDP attaches via velda-xdp; zero_copy fails closed if NIC driver lacks native ZC.' },
    { field: 'streaming', type: 'string[]', required: true, values: '[] | ["client"] | ["server"] | ["client","server"]', notes: 'Declares maximum allowed streaming directions; routes/upstreams must be a subset.' },
    { field: 'tls_enabled', type: 'boolean', required: true, values: 'true | false', notes: 'Required true for QUIC protocols (http3, grpc_h3). Requires at least one enabled TLS profile.' },
    { field: 'telemetry_sampling.rate', type: 'number', required: true, values: '0.0 .. 1.0', notes: 'Explicitly declared per-listener trace sampling ratio (0.0 = off, 1.0 = 100%). Omitted for L4 tcp/udp.' },
    { field: 'protocol_config', type: 'object', required: true, values: '{ http1, http2 } | { http3 } | { grpc } | { tcp } | {} | { ai }', notes: 'TCP HTTP listeners require BOTH http1 and http2 blocks declared in full; AI listeners require models map + quota_etp_id.' },
  ],
  upstreams: [
    { field: 'id', type: 'string', required: true, values: '[a-z0-9-_]+', notes: 'Unique upstream pool identifier referenced by routes, canary, or request_mirror.' },
    { field: 'mode', type: 'enum', required: true, values: 'endpoints | dns', notes: 'Static IP:PORT endpoints or dynamic DNS resolution (target.hostname + resolver).' },
    { field: 'transport_protocol', type: 'enum', required: true, values: 'tcp | udp | quic | rdma', notes: 'Must match application_protocol (e.g. quic/udp for http3 & grpc_h3, tcp/rdma for http1/http2/grpc_h2/tcp, udp for udp).' },
    { field: 'application_protocol', type: 'enum', required: true, values: 'tcp | udp | http1 | http2 | http3 | grpc_h2 | grpc_h3', notes: 'Must be compatible with the route listener (http/http3 ↔ http1/2/3, grpc_h2/grpc_h3 ↔ grpc_h2/grpc_h3, tcp ↔ tcp, udp ↔ udp).' },
    { field: 'endpoints[]', type: 'Endpoint[]', required: true, values: '[{ address: "IP:PORT", weight: 1..65535 }]', notes: 'Physical backend destinations (required when mode="endpoints").' },
    { field: 'load_balancer.algorithm', type: 'enum', required: true, values: 'round_robin | weighted_round_robin | least_conn | random | p2c | maglev | ring_hash | hash', notes: 'Pure in-memory zero-alloc LB selection per worker core.' },
    { field: 'timeouts', type: 'object', required: true, values: '{ connect_ms, idle_ms, request_ms }', notes: 'All three numeric timeout fields (connect_ms, idle_ms, request_ms) are mandatory and > 0.' },
    { field: 'pool', type: 'object', required: true, values: '{ concurrency_shards, max_idle_per_key, max_concurrent_streams, idle_timeout_ms, max_lifetime_ms }', notes: 'All five pool fields must be explicitly declared and > 0.' },
    { field: 'buffer', type: 'object', required: true, values: '{ proxy_buffering, proxy_buffer_size, client_body_buffer_size, max_body_size, proxy_buffers_count, proxy_buffers_size }', notes: 'Mandatory in full for L7 upstreams (http1/http2/http3/grpc_h2/grpc_h3); omitted for L4 tcp/udp.' },
    { field: 'health_check', type: 'object', required: true, values: '{ passive: {...}, active: {...} }', notes: 'Both passive and active objects are mandatory in full (even when active.enabled=false). Passive HC ejects on live errors; Active HC probes periodically.' },
    { field: 'tls', type: 'object', values: 'tls.sni, tls.ca_cert_pem, tls.client_cert_pem, tls.client_key_pem', notes: 'Optional upstream TLS/mTLS. Private keys in upstream.tls are AES-256-GCM encrypted at rest and redacted in API responses.' },
  ],
  tls: [
    { field: 'id', type: 'string', required: true, values: '[a-z0-9-_]+', notes: 'Unique TLS profile identifier.' },
    { field: 'sni[]', type: 'string[]', values: '["api.example.com", "*.example.com"]', notes: 'Leave empty to auto-extract DNS SANs / CN from cert_pem. No duplicate SNI across enabled profiles.' },
    { field: 'cert_pem', type: 'string (PEM)', required: true, values: '-----BEGIN CERTIFICATE-----', notes: 'Leaf certificate or fullchain PEM. CP parses X.509 metadata (cert_info) automatically.' },
    { field: 'key_pem', type: 'string (PEM)', required: true, values: '-----BEGIN PRIVATE KEY-----', notes: 'Encrypted at rest via VELDA_CP_SECRET_KEY; masked as •••••••• in API & PR diffs.' },
    { field: 'client_ca_pem', type: 'string (PEM)', values: 'Optional CA bundle PEM', notes: 'When provided, enforces mutual TLS (mTLS) client certificate verification on matching SNI.' },
    { field: 'versions[]', type: 'string[]', required: true, values: '["tls1.3", "tls1.2"]', notes: 'Allowed TLS protocol versions. Recommend ["tls1.3", "tls1.2"] for internet clients.' },
    { field: 'alpn[]', type: 'string[]', required: true, values: '["h3", "h2", "http/1.1"]', notes: 'Negotiated ALPN priority order. Include "h2" for HTTP/2 and gRPC listeners.' },
    { field: 'cert_info (computed)', type: 'read-only', values: 'valid (>30d) | expiring_soon (≤30d) | critical (≤7d) | expired (≤0d)', notes: 'Populated on API read and exported as velda_cp_tls_cert_expiry_seconds in /metrics.' },
  ],
  routes: [
    { field: 'id', type: 'string', required: true, values: '[a-z0-9-_]+', notes: 'Unique route identifier.' },
    { field: 'kind', type: 'enum', required: true, values: 'l7 | l4', notes: 'Use l7 for http/http3/grpc_h2/grpc_h3 listeners; l4 for tcp/udp listeners.' },
    { field: 'listener_id', type: 'string', required: true, values: 'Existing listener ID', notes: 'Cross-domain validated at compile & PR time.' },
    { field: 'target / upstream_id', type: 'object | string', required: true, values: 'upstream | container | etp', notes: 'Routes dispatch to a backend Upstream pool, a stateless .wasm Container, or an ETP service.' },
    { field: 'match', type: 'object', required: true, values: '{ host?, path?, path_prefix?, method?, headers?, protocol? }', notes: 'L7 exact path takes precedence over longest path_prefix; host supports exact and wildcard.' },
    { field: 'timeouts', type: 'object', required: true, values: '{ downstream_idle_ms, upstream_response_ms? }', notes: 'Explicit downstream idle timeout (> 0) required for every route.' },
    { field: 'plugins', type: 'object', values: '{ pre_route?: string[], pre_upstream?: string[], post_response?: string[] }', notes: 'Ordered plugin IDs executed in exact declared phase order. Background plugins are global (do not attach to routes).' },
    { field: 'session_affinity', type: 'object', values: 'Optional UDP / sticky session config', notes: 'Used for stateful L4 UDP routing or sticky L7 sessions.' },
  ],
  containers: [
    { field: 'id', type: 'string', required: true, values: '[a-z0-9-_]+', notes: 'Unique stateless edge container identifier referenced by L7 routes.' },
    { field: 'wasm_bytes / wasm_sha256', type: 'binary', required: true, values: '.wasm module', notes: 'Compiled to native x86-64 JIT code at snapshot load — zero interpretation overhead on hot path.' },
    { field: 'max_memory_bytes', type: 'number', required: true, values: '65536 .. 134217728', notes: 'Hard linear-memory arena ceiling guarded by OS MMU guard pages (SIGSEGV trap on out-of-bounds).' },
    { field: 'max_exec_ms', type: 'number', required: true, values: '1 .. 30000', notes: 'Wall-clock execution budget per invocation enforced on the shared core clock.' },
    { field: 'idle_ttl_secs', type: 'number', values: '0 (always warm) | > 0', notes: 'Shared-clock scale-to-zero TTL; idle instances reclaim memory automatically without dedicated timers.' },
    { field: 'allowed_etps[]', type: 'string[]', values: 'Existing ETP IDs', notes: 'Explicit deny-by-default ETP allowlist accessible via ctx.etp host calls.' },
    { field: 'env', type: 'map<string, string>', values: 'Plain or write-only secret', notes: 'Secret values are X25519 vseal:v1 sealed for Data Plane RAM unsealing and NEVER returned to UI.' },
  ],
  llmUpstreams: [
    { field: 'id', type: 'string', required: true, values: '[a-z0-9-_]+', notes: 'Unique LLM inference pool identifier mapped on AI Gateway listeners.' },
    { field: 'transport_protocol', type: 'enum', required: true, values: 'http1 | http2 | rdma', notes: 'Upstream transport mechanics to GPU cluster (vLLM/SGLang/TensorRT-LLM) or cloud OpenAI API.' },
    { field: 'models[]', type: 'string[]', required: true, values: 'Exact model names (no aliases)', notes: 'Exact OpenAI model IDs served by this pool. Unknown models fail closed with 503 model_unavailable.' },
    { field: 'endpoints[]', type: 'Endpoint[]', required: true, values: '[{ address: "host:port", weight: 1..65535 }]', notes: 'Physical GPU inference servers or cloud provider host:port.' },
    { field: 'kv_cache_affinity', type: 'boolean', values: 'true | false', notes: 'Routes requests with matching prompt prefixes via Maglev consistent hashing to maximize GPU KV-cache hits.' },
    { field: 'ttft_timeout_ms', type: 'number', required: true, values: '500 .. 600000', notes: 'Time-to-First-Token timeout guard before aborting stalled inference streams.' },
    { field: 'max_in_flight_per_endpoint', type: 'number', values: '0 (unlimited) | > 0', notes: 'Protects GPU batch queues from OOM overload.' },
    { field: 'api_key', type: 'string (secret)', values: 'Optional Bearer key', notes: 'Write-only DP-sealed (vseal:v1); unsealed strictly in Data Plane RAM and masked in UI/APIs.' },
  ],
  aiKeys: [
    { field: 'id', type: 'string', required: true, values: '[a-z0-9-_]+', notes: 'Unique AI client key slug (completely separate from Control Plane API tokens).' },
    { field: 'token (generated)', type: 'string (vda_...)', required: true, values: 'Shown once on creation', notes: 'Only SHA-256 hash is stored and synced to Data Plane RAM for constant-time lookup.' },
    { field: 'full_access', type: 'boolean', required: true, values: 'true | false', notes: 'When false and allowed_models is empty, key is FAIL-CLOSED (blocks all models with 403).' },
    { field: 'allowed_models[]', type: 'string[]', values: 'Exact model names', notes: 'Explicit allowlist enforced before upstream dispatch when full_access=false.' },
    { field: 'limit_5h_tokens', type: 'number', required: true, values: '0 (unlimited) | > 0', notes: '5-hour sliding token ceiling (0 in limit = unlimited; 0 remaining = exhausted 429).' },
    { field: 'limit_7d_tokens', type: 'number', required: true, values: '0 (unlimited) | > 0', notes: '7-day sliding token ceiling synced asynchronously via mandatory Quota ETP ledger.' },
    { field: 'max_in_flight', type: 'number', values: '0 (unlimited) | > 0', notes: 'Concurrent active SSE streams permitted for this key.' },
  ],
};

export const LB_ALGORITHMS = [
  { name: 'round_robin', bestFor: 'Uniform stateless backends with equal capacity.' },
  { name: 'weighted_round_robin', bestFor: 'Heterogeneous hardware or gradual canary traffic splits via endpoint weights.' },
  { name: 'least_conn', bestFor: 'Long-lived connections (SSE, WebSockets, gRPC streams, slow LLM APIs).' },
  { name: 'p2c', bestFor: 'Power of Two Choices — low-overhead tail-latency protection under bursts.' },
  { name: 'maglev', bestFor: 'Consistent hashing with minimal disruption when backend pools scale up/down.' },
  { name: 'ring_hash', bestFor: 'Consistent key-based affinity (caching tier, stateful shards).' },
  { name: 'hash', bestFor: 'Fast deterministic FNV-1a routing by client IP or request header.' },
  { name: 'random', bestFor: 'Stateless high-concurrency fan-out with zero cross-core contention.' },
];

export const PLUGIN_INVARIANTS = [
  { kind: 'waf_lite', rule: 'Inspects raw pre-normalized URI across HTTP/1.1, HTTP/2, and HTTP/3 so ../ path traversal cannot bypass WAF before normalize_path. Only accepts `patterns: string[]` (non-empty entries).' },
  { kind: 'resource_limit', rule: 'Strict bounds enforced identically in CP & Rust: max_uri_length (64..65536), max_headers_count (8..1024), max_header_bytes (512..1048576), max_single_header_bytes (64..max_header_bytes).' },
  { kind: 'cors / cors_preflight', rule: 'When allow_credentials=true, wildcard "*" and "null" are strictly forbidden in allowed_origins / allow_origins and expose_headers.' },
  { kind: 'https_redirect', rule: 'status_code must be 301 or 308 (302 is rejected); https_port must be 1..65535.' },
  { kind: 'jwt_auth', rule: 'Mode "external" requires a valid etp_id; mode "internal" forbids etp_id.' },
  { kind: 'ip_filter', rule: 'mode must be "allow" or "deny"; every entry in allow_cidrs / deny_cidrs must be a valid IPv4/IPv6 address or CIDR.' },
  { kind: 'csrf', rule: 'safe_methods may only contain idempotent HTTP verbs (GET, HEAD, OPTIONS, TRACE).' },
  { kind: 'background plugins', rule: 'health_probe, log_exporter, metrics_exporter, and trace_exporter run globally on background shadow workers once enabled — never bind them into route.plugins.' },
];

export const SYSTEM_ROLES = [
  { role: 'admin', scope: 'Wildcard (*)', notes: 'Full access to all gateway domains, RBAC, OIDC, secrets rekey, releases, and audit logs.' },
  { role: 'operator', scope: 'Config + PR merge + Rollback + Obs + Audit', notes: 'Day-2 production SRE role: can approve/merge PRs, rollback releases, and export/import config.' },
  { role: 'editor', scope: 'Config write + Commits + Open PR + Obs read', notes: 'Developer role: edits Working Draft and opens PRs, but cannot self-approve or merge.' },
  { role: 'reviewer', scope: 'Read-only config + PR review + Obs + Audit', notes: 'Security/Lead reviewer: inspects diffs and approves/rejects PRs without editing drafts.' },
  { role: 'viewer', scope: 'Read-only config + Releases + Obs', notes: 'Read-only visibility for dashboards, metrics, logs, and traces.' },
  { role: 'sync-agent', scope: 'releases:sync (Sync port only)', notes: 'Scoped exclusively for velda-sync snapshot polling.' },
];

export const PROMETHEUS_METRICS = [
  { metric: 'velda_cp_up', source: 'Control Plane (/metrics)', type: 'gauge', desc: '1 when Control Plane is healthy and serving.' },
  { metric: 'velda_cp_active_revision', source: 'Control Plane (/metrics)', type: 'gauge', desc: 'Currently active published snapshot revision number.' },
  { metric: 'velda_cp_sync_polls_total{result="ok|not_modified|error"}', source: 'Control Plane (/metrics)', type: 'counter', desc: 'Stateless snapshot poll volume served on Sync port.' },
  { metric: 'velda_cp_tls_cert_expiry_seconds{id="..."}', source: 'Control Plane (/metrics)', type: 'gauge', desc: 'Seconds remaining until TLS profile certificate expiry (negative if expired).' },
  { metric: 'velda_requests_total', source: 'Data Plane (velda-edge)', type: 'counter', desc: 'Total proxied requests partitioned by listener, route, protocol, and status.' },
  { metric: 'velda_request_duration_seconds_bucket', source: 'Data Plane (velda-edge)', type: 'histogram', desc: 'End-to-end request latency histogram (use histogram_quantile(0.95, ...)).' },
  { metric: 'velda_active_streams', source: 'Data Plane (velda-edge)', type: 'gauge', desc: 'Currently in-flight HTTP/1.1, HTTP/2, HTTP/3, gRPC, and L4 streams.' },
  { metric: 'velda_pool_lease_hits_total / misses_total', source: 'Data Plane (velda-edge)', type: 'counter', desc: 'Per-core upstream connection pool reuse hit rate.' },
];

export const INCIDENT_PLAYBOOKS: PlaybookItem[] = [
  {
    id: 'bad-release',
    severity: 'red',
    title: 'Bad Release Causing 5xx / Broken Routing',
    symptom: 'Error rate spikes immediately after merging a PR.',
    cause: 'Misconfigured route match, upstream target, or overly strict pre_route/pre_upstream plugin.',
    steps: [
      'Open Releases (/releases), locate the last healthy revision, and click Rollback.',
      'Rollback atomically publishes a new monotonic revision with the previous snapshot AND restores the Working Draft tables so draft matches live.',
      'All velda-sync nodes detect the new X-Velda-Config-Hash on the next poll (≤ poll_interval_ms) and hot-reload velda-edge with zero dropped connections.',
    ],
    command: 'curl -sf -X POST -H "X-Velda-Api-Key: $API_KEY" -H "X-Velda-Api-Secret: $API_SECRET" https://cp.internal:8080/api/v1/releases/42/rollback',
  },
  {
    id: 'cp-offline',
    severity: 'amber',
    title: 'Control Plane Unreachable / Maintenance',
    symptom: 'velda-sync logs Control Plane request failed; Console UI unavailable.',
    cause: 'CP node restart, network partition, or PostgreSQL failover.',
    steps: [
      'Do NOT panic or restart velda-edge: Data Plane is 100% autonomous and serves live traffic from persisted LKG binary artifacts (VELDA_STORAGE_DIR/runtime/*.bin).',
      'Inspect /var/log/velda-cp.log or journalctl -u velda-cp and restore CP / PostgreSQL connectivity.',
      'Once CP returns, velda-sync automatically resumes hash-based polling and reconciles without manual intervention.',
    ],
    command: 'journalctl -u velda-cp -n 100 --no-pager && curl -sf https://cp.internal:8080/healthz',
  },
  {
    id: 'sync-reject',
    severity: 'amber',
    title: 'velda-sync Rejects Snapshot (LKG Preserved)',
    symptom: 'velda-sync logs "Reconcile error (safe fallback, LKG preserved)" after a publish.',
    cause: 'Cross-domain or schema mismatch between candidate snapshot and Rust runtime validator.',
    steps: [
      'Read the exact domain & field name in velda-sync logs (journalctl -u velda-sync -n 50).',
      'Verify live traffic is unaffected because velda-sync never overwrites LKG when validation fails.',
      'Fix the offending resource in Working Draft, run Validate Draft (or Dry-Run Import), and merge a corrective PR.',
    ],
    command: 'journalctl -u velda-sync -n 50 --no-pager | grep -i "Reconcile error"',
  },
  {
    id: 'stale-pr',
    severity: 'blue',
    title: 'PR Merge Blocked with 409 stale_pr_base',
    symptom: 'Clicking Merge returns HTTP 409 stale_pr_base.',
    cause: 'Another PR or Rollback advanced the active live revision after this PR was opened.',
    steps: [
      'Open the PR drawer on /changes — the amber banner shows base_revision vs live_revision.',
      'Click "Rebase on rev #N" to recompute the diff against the latest active release.',
      'Review the updated Spec Diff, approve if required, and click Merge & Publish Release.',
    ],
    command: 'curl -sf -X POST -H "X-Velda-Api-Key: $API_KEY" -H "X-Velda-Api-Secret: $API_SECRET" https://cp.internal:8080/api/v1/changes/prs/$PR_ID/rebase',
  },
  {
    id: 'tls-expiry',
    severity: 'red',
    title: 'TLS Certificate Expiring Soon / Critical',
    symptom: 'Red/Amber banner on Overview, /tls Expiry badge ≤ 7d, or Prometheus alert velda_cp_tls_cert_expiry_seconds < 604800.',
    cause: 'Leaf X.509 certificate approaching NotAfter.',
    steps: [
      'Renew the certificate + private key PEM from your CA / ACME automation.',
      'Open /tls, edit the affected profile, paste the new fullchain cert_pem and key_pem (or keep •••••••• if reusing key), and save.',
      'Open a PR on /changes, verify diff, approve, and merge — velda-edge swaps TLS certificates atomically without closing active connections.',
    ],
    command: 'curl -sf https://cp.internal:8080/metrics | grep velda_cp_tls_cert_expiry_seconds',
  },
  {
    id: 'upstream-failover',
    severity: 'amber',
    title: 'Single Upstream Backend Node Down',
    symptom: 'One backend target is unreachable or returning connection resets.',
    cause: 'Backend crash, deploy, or network issue on one endpoint in a multi-endpoint upstream.',
    steps: [
      'Ensure passive health checks (max_consecutive_failures, cooldown_ms) and active health checks (path, interval_ms, expected_statuses) are enabled on the Upstream.',
      'velda-edge automatically ejects the failing endpoint and fails over live requests to surviving endpoints.',
      'Once the backend recovers, active health check promotes it back into rotation after healthy_threshold consecutive passes.',
    ],
  },
];

export const PROD_CHECKLIST = [
  { id: 'tls-admin', label: 'Enable HTTPS on Admin/Console port (VELDA_CP_ADMIN_TLS_CERT_FILE & KEY_FILE) so Secure cookies are enforced.' },
  { id: 'mtls-sync', label: 'Enable mTLS on Sync port (VELDA_CP_SYNC_TLS_CERT_FILE, KEY_FILE, CLIENT_CA_FILE) + dedicated sync-agent API Token created in /access.' },
  { id: 'secret-key', label: 'Set a 32+ byte random VELDA_CP_SECRET_KEY before creating TLS profiles, ETPs, or OIDC providers.' },
  { id: 'admin-auth', label: 'Change bootstrap admin password, enable TOTP 2FA + save recovery codes, and assign least-privilege RBAC roles.' },
  { id: 'metrics-fw', label: 'Restrict /metrics on :8080 and :8443 via firewall / NetworkPolicy to internal Prometheus scrapers only.' },
  { id: 'ha-db', label: 'Use PostgreSQL (VELDA_CP_DATABASE_URL) with automated backups when running ≥ 2 Control Plane replicas.' },
  { id: 'systemd', label: 'Install deploy/systemd/velda-{edge,sync,cp}.service under non-root user velda with CAP_NET_BIND_SERVICE & LimitNOFILE=1048576.' },
  { id: 'hc-alerts', label: 'Configure Prometheus alerts on velda_cp_tls_cert_expiry_seconds (< 14d), 5xx rate, p99 latency, and velda-sync error logs.' },
];
