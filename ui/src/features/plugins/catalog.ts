import type { ComponentType } from 'react';
import {
  Activity,
  Bot,
  Cpu,
  Flame,
  Gauge,
  GitFork,
  HardDrive,
  KeyRound,
  Layers,
  Shield,
  Shuffle,
} from 'lucide-react';
import type { Plugin } from '../../api/types';

export type PluginPhase = Plugin['phase'];

export type PluginCategory =
  | 'Security'
  | 'Auth'
  | 'Traffic'
  | 'Transform'
  | 'Routing'
  | 'Caching'
  | 'Observability'
  | 'AI'
  | 'Chaos';

export const PLUGIN_PHASES: PluginPhase[] = [
  'pre_route',
  'pre_upstream',
  'post_response',
  'background',
];

export const PLUGIN_CATEGORIES: PluginCategory[] = [
  'Security',
  'Auth',
  'Traffic',
  'Transform',
  'Routing',
  'Caching',
  'Observability',
  'AI',
  'Chaos',
];

export type PluginFieldType =
  | 'text'
  | 'password'
  | 'number'
  | 'boolean'
  | 'select'
  | 'string_list'
  | 'kv_map'
  | 'etp_ref'
  | 'upstream_ref'
  | 'json';

export interface PluginFieldSpec {
  key: string;
  label: string;
  type: PluginFieldType;
  hint?: string;
  placeholder?: string;
  options?: { value: string; label: string }[];
  step?: number;
  min?: number;
  max?: number;
  fullWidth?: boolean;
}

export interface PluginSpec {
  kind: string;
  name: string;
  phase: PluginPhase;
  category: PluginCategory;
  description: string;
  defaultId: string;
  defaultConfig: Record<string, unknown>;
  fields: PluginFieldSpec[];
  summarize: (cfg: Record<string, unknown>) => string;
}

export function phaseTone(phase: string): 'blue' | 'amber' | 'green' | 'purple' {
  if (phase === 'pre_route') return 'blue';
  if (phase === 'pre_upstream') return 'amber';
  if (phase === 'post_response') return 'green';
  return 'purple';
}

export function phaseDescription(phase: PluginPhase): string {
  switch (phase) {
    case 'pre_route':
      return 'Executes immediately after ingress decode, before route matching. Ideal for edge filtering, CORS preflight, and DDoS/WAF protection.';
    case 'pre_upstream':
      return 'Executes after a route matches and before forwarding to the upstream. Ideal for auth, rate limiting, caching lookup, and traffic shaping.';
    case 'post_response':
      return 'Executes on the upstream response before sending to the client. Ideal for security headers, compression, CORS, and cache storage.';
    case 'background':
      return 'Runs asynchronously on background workers across all Data Plane nodes (zero hot-path blocking). Active globally once published.';
  }
}

export function categoryIcon(category: string): ComponentType<{ className?: string }> {
  switch (category) {
    case 'Security':
      return Shield;
    case 'Auth':
      return KeyRound;
    case 'Traffic':
      return Gauge;
    case 'Transform':
      return Shuffle;
    case 'Routing':
      return GitFork;
    case 'Caching':
      return HardDrive;
    case 'Observability':
      return Activity;
    case 'AI':
      return Cpu;
    case 'Chaos':
      return Flame;
    case 'Protection':
      return Bot;
    default:
      return Layers;
  }
}

function arrLen(v: unknown): number {
  return Array.isArray(v) ? v.length : 0;
}

function objLen(v: unknown): number {
  return v && typeof v === 'object' && !Array.isArray(v) ? Object.keys(v).length : 0;
}

export const PLUGIN_CATALOG: PluginSpec[] = [
  {
    kind: 'ip_filter',
    name: 'IP Filter',
    phase: 'pre_route',
    category: 'Security',
    description: 'CIDR allow/deny client IP filter evaluated before route matching',
    defaultId: 'edge-ip-filter',
    defaultConfig: {
      mode: 'allow',
      allow_cidrs: ['10.0.0.0/8'],
      deny_cidrs: [],
      client_ip_source: 'x_forwarded_for',
    },
    fields: [
      {
        key: 'mode',
        label: 'Filter Mode',
        type: 'select',
        options: [
          { value: 'allow', label: 'allow — Allowlisted CIDRs only' },
          { value: 'deny', label: 'deny — Block denylisted CIDRs' },
        ],
      },
      {
        key: 'client_ip_source',
        label: 'Client IP Source',
        type: 'select',
        options: [
          { value: 'x_forwarded_for', label: 'x_forwarded_for' },
          { value: 'x_real_ip', label: 'x_real_ip' },
          { value: 'peer_addr', label: 'peer_addr' },
        ],
      },
      { key: 'allow_cidrs', label: 'Allow CIDRs', type: 'string_list', placeholder: '10.0.0.0/8', fullWidth: true },
      { key: 'deny_cidrs', label: 'Deny CIDRs', type: 'string_list', placeholder: '192.0.2.0/24', fullWidth: true },
    ],
    summarize: (c) => `${String(c.mode ?? 'allow')} · ${arrLen(c.allow_cidrs)} allow / ${arrLen(c.deny_cidrs)} deny`,
  },
  {
    kind: 'cors_preflight',
    name: 'CORS Preflight',
    phase: 'pre_route',
    category: 'Traffic',
    description: 'Short-circuit OPTIONS preflight responses directly at the edge',
    defaultId: 'edge-cors-preflight',
    defaultConfig: {
      allow_origins: ['*'],
      allow_methods: ['GET', 'POST', 'PUT', 'DELETE', 'OPTIONS'],
      allow_headers: ['authorization', 'content-type'],
      max_age_secs: 86400,
    },
    fields: [
      { key: 'max_age_secs', label: 'Max Age (secs)', type: 'number', min: 0 },
      { key: 'allow_origins', label: 'Allow Origins', type: 'string_list', placeholder: 'https://app.example.com', fullWidth: true },
      { key: 'allow_methods', label: 'Allow Methods', type: 'string_list', placeholder: 'GET', fullWidth: true },
      { key: 'allow_headers', label: 'Allow Headers', type: 'string_list', placeholder: 'authorization', fullWidth: true },
    ],
    summarize: (c) => `${arrLen(c.allow_origins)} origins · max-age ${String(c.max_age_secs ?? 86400)}s`,
  },
  {
    kind: 'resource_limit',
    name: 'Resource Limit',
    phase: 'pre_route',
    category: 'Security',
    description: 'Enforce URI length, header count, and header byte budgets early',
    defaultId: 'edge-resource-limit',
    defaultConfig: {
      max_uri_length: 8192,
      max_headers_count: 128,
      max_header_bytes: 32768,
      max_single_header_bytes: 8192,
    },
    fields: [
      { key: 'max_uri_length', label: 'Max URI Length', type: 'number', hint: 'bytes', min: 1 },
      { key: 'max_headers_count', label: 'Max Headers Count', type: 'number', min: 1 },
      { key: 'max_header_bytes', label: 'Max Total Header Bytes', type: 'number', hint: 'bytes', min: 1 },
      { key: 'max_single_header_bytes', label: 'Max Single Header Bytes', type: 'number', hint: 'bytes', min: 1 },
    ],
    summarize: (c) => `uri <= ${String(c.max_uri_length ?? 8192)}B · headers <= ${String(c.max_headers_count ?? 128)}`,
  },
  {
    kind: 'waf_lite',
    name: 'WAF Lite',
    phase: 'pre_route',
    category: 'Security',
    description: 'Zero-alloc Aho-Corasick signature pattern blocker for path/query/headers',
    defaultId: 'edge-waf-lite',
    defaultConfig: {
      patterns: ['../', '/etc/passwd', 'union select', '<script', '${jndi:'],
    },
    fields: [
      { key: 'patterns', label: 'Blocked Signatures', type: 'string_list', placeholder: '../', fullWidth: true },
    ],
    summarize: (c) => `${arrLen(c.patterns)} signature patterns`,
  },
  {
    kind: 'method_filter',
    name: 'Method Filter',
    phase: 'pre_route',
    category: 'Traffic',
    description: 'Allow only explicitly permitted HTTP methods on matching traffic',
    defaultId: 'edge-method-filter',
    defaultConfig: {
      allow_methods: ['GET', 'POST', 'PUT', 'DELETE', 'HEAD', 'OPTIONS'],
    },
    fields: [
      { key: 'allow_methods', label: 'Allowed HTTP Methods', type: 'string_list', placeholder: 'GET', fullWidth: true },
    ],
    summarize: (c) => Array.isArray(c.allow_methods) ? c.allow_methods.join(', ') : '—',
  },
  {
    kind: 'https_redirect',
    name: 'HTTPS Redirect',
    phase: 'pre_route',
    category: 'Traffic',
    description: '301/308 permanent redirect from cleartext HTTP to HTTPS',
    defaultId: 'edge-https-redirect',
    defaultConfig: {
      status_code: 308,
      https_port: 443,
    },
    fields: [
      {
        key: 'status_code',
        label: 'HTTP Status Code',
        type: 'select',
        options: [
          { value: '308', label: '308 Permanent Redirect (preserves method)' },
          { value: '301', label: '301 Moved Permanently' },
          { value: '302', label: '302 Found' },
          { value: '307', label: '307 Temporary Redirect' },
        ],
      },
      { key: 'https_port', label: 'Target HTTPS Port', type: 'number', min: 1, max: 65535 },
    ],
    summarize: (c) => `HTTP ${String(c.status_code ?? 308)} → :${String(c.https_port ?? 443)}`,
  },
  {
    kind: 'api_key_auth',
    name: 'API Key Auth',
    phase: 'pre_upstream',
    category: 'Auth',
    description: 'High-speed API key authentication via request header or query parameter',
    defaultId: 'api-key-auth',
    defaultConfig: {
      header_name: 'x-api-key',
      keys: [],
    },
    fields: [
      { key: 'header_name', label: 'Header Name', type: 'text', placeholder: 'x-api-key' },
      { key: 'keys', label: 'API Keys (JSON array)', type: 'json', fullWidth: true },
    ],
    summarize: (c) => `header ${String(c.header_name ?? 'x-api-key')} · ${arrLen(c.keys)} keys`,
  },
  {
    kind: 'jwt_auth',
    name: 'JWT Auth',
    phase: 'pre_upstream',
    category: 'Auth',
    description: 'HS/RS/ES JWT signature validation with claim assertions & header injection',
    defaultId: 'api-jwt-auth',
    defaultConfig: {
      algorithm: 'HS256',
      secret_key: 'change-me-secret-key-min-32-chars',
      token_sources: [{ type: 'header', name: 'authorization', prefix: 'Bearer ' }],
      validate_exp: true,
      clock_skew_secs: 60,
      claims_to_headers: {},
      assert_claims: {},
      cache_ttl_secs: 300,
    },
    fields: [
      {
        key: 'algorithm',
        label: 'Algorithm',
        type: 'select',
        options: [
          { value: 'HS256', label: 'HS256' },
          { value: 'HS384', label: 'HS384' },
          { value: 'HS512', label: 'HS512' },
          { value: 'RS256', label: 'RS256' },
          { value: 'ES256', label: 'ES256' },
          { value: 'EdDSA', label: 'EdDSA' },
        ],
      },
      { key: 'secret_key', label: 'Secret / Public Key', type: 'password', placeholder: 'min 32 chars or PEM' },
      { key: 'validate_exp', label: 'Validate Expiration (exp)', type: 'boolean' },
      { key: 'clock_skew_secs', label: 'Clock Skew (secs)', type: 'number', min: 0 },
      { key: 'cache_ttl_secs', label: 'Verification Cache TTL (secs)', type: 'number', min: 0 },
      { key: 'claims_to_headers', label: 'Claims → Headers Map', type: 'kv_map', fullWidth: true },
      { key: 'assert_claims', label: 'Assert Claims', type: 'kv_map', fullWidth: true },
      { key: 'token_sources', label: 'Token Sources (JSON)', type: 'json', fullWidth: true },
    ],
    summarize: (c) => `${String(c.algorithm ?? 'HS256')} · cache ${String(c.cache_ttl_secs ?? 300)}s`,
  },
  {
    kind: 'hmac_auth',
    name: 'HMAC Auth',
    phase: 'pre_upstream',
    category: 'Auth',
    description: 'Cryptographic HMAC request signature & replay window validation',
    defaultId: 'api-hmac-auth',
    defaultConfig: {
      credentials: [],
      clock_skew_secs: 300,
    },
    fields: [
      { key: 'clock_skew_secs', label: 'Clock Skew Window (secs)', type: 'number', min: 0 },
      { key: 'credentials', label: 'HMAC Credentials (JSON)', type: 'json', fullWidth: true },
    ],
    summarize: (c) => `${arrLen(c.credentials)} credentials · skew ${String(c.clock_skew_secs ?? 300)}s`,
  },
  {
    kind: 'oauth2_introspection',
    name: 'OAuth2 Introspection',
    phase: 'pre_upstream',
    category: 'Auth',
    description: 'RFC 7662 opaque token introspection backed by an ETP Identity Provider',
    defaultId: 'oauth2-introspect',
    defaultConfig: {
      etp_id: 'keycloak-main',
      cache_ttl_secs: 60,
    },
    fields: [
      { key: 'etp_id', label: 'Identity ETP Transport', type: 'etp_ref', hint: 'Keycloak / Hydra / Okta / OIDC' },
      { key: 'cache_ttl_secs', label: 'Cache TTL (secs)', type: 'number', min: 0 },
    ],
    summarize: (c) => `ETP ${String(c.etp_id ?? '—')} · TTL ${String(c.cache_ttl_secs ?? 60)}s`,
  },
  {
    kind: 'csrf',
    name: 'CSRF Protection',
    phase: 'pre_upstream',
    category: 'Security',
    description: 'Double-submit cookie & Origin header CSRF verification',
    defaultId: 'edge-csrf',
    defaultConfig: {
      cookie_name: 'csrf_token',
      header_name: 'x-csrf-token',
    },
    fields: [
      { key: 'cookie_name', label: 'Cookie Name', type: 'text', placeholder: 'csrf_token' },
      { key: 'header_name', label: 'Header Name', type: 'text', placeholder: 'x-csrf-token' },
    ],
    summarize: (c) => `${String(c.cookie_name ?? 'csrf_token')} ↔ ${String(c.header_name ?? 'x-csrf-token')}`,
  },
  {
    kind: 'ja4_filter',
    name: 'JA4 Fingerprint Filter',
    phase: 'pre_upstream',
    category: 'Security',
    description: 'Allow or block clients by TLS JA4 ClientHello fingerprint',
    defaultId: 'edge-ja4-filter',
    defaultConfig: {
      mode: 'deny',
      fingerprints: [],
    },
    fields: [
      {
        key: 'mode',
        label: 'Filter Mode',
        type: 'select',
        options: [
          { value: 'deny', label: 'deny — Block listed JA4 fingerprints' },
          { value: 'allow', label: 'allow — Allow only listed JA4 fingerprints' },
        ],
      },
      { key: 'fingerprints', label: 'JA4 Fingerprints', type: 'string_list', placeholder: 't13d1516h2_8daaf6152771_e5627efa2ab1', fullWidth: true },
    ],
    summarize: (c) => `${String(c.mode ?? 'deny')} · ${arrLen(c.fingerprints)} fingerprints`,
  },
  {
    kind: 'bot_detection',
    name: 'Bot Detection',
    phase: 'pre_upstream',
    category: 'Security',
    description: 'Heuristic & rule-based automated bot scoring and mitigation',
    defaultId: 'edge-bot-detect',
    defaultConfig: {
      mode: 'monitor',
      preset: 'balanced',
    },
    fields: [
      {
        key: 'mode',
        label: 'Enforcement Mode',
        type: 'select',
        options: [
          { value: 'monitor', label: 'monitor — Score & tag without blocking' },
          { value: 'block', label: 'block — Reject suspected bots' },
        ],
      },
      {
        key: 'preset',
        label: 'Sensitivity Preset',
        type: 'select',
        options: [
          { value: 'permissive', label: 'permissive' },
          { value: 'balanced', label: 'balanced' },
          { value: 'strict', label: 'strict' },
        ],
      },
    ],
    summarize: (c) => `${String(c.mode ?? 'monitor')} · ${String(c.preset ?? 'balanced')}`,
  },
  {
    kind: 'rate_limit',
    name: 'Rate Limit',
    phase: 'pre_upstream',
    category: 'Traffic',
    description: 'Sharded local memory or distributed ETP token-bucket rate limiter',
    defaultId: 'edge-rate-limit',
    defaultConfig: {
      algorithm: 'token_bucket',
      rate_per_second: 1000,
      burst_capacity: 2000,
      overdraft_percent: 5,
      key_strategy: 'hierarchical',
      key_headers: ['x-tenant-id', 'client_ip'],
      fallback_behavior: 'memory',
      sync_interval_ms: 200,
    },
    fields: [
      {
        key: 'algorithm',
        label: 'Algorithm',
        type: 'select',
        options: [
          { value: 'token_bucket', label: 'token_bucket' },
          { value: 'sliding_window', label: 'sliding_window' },
          { value: 'fixed_window', label: 'fixed_window' },
        ],
      },
      {
        key: 'key_strategy',
        label: 'Key Strategy',
        type: 'select',
        options: [
          { value: 'hierarchical', label: 'hierarchical' },
          { value: 'client_ip', label: 'client_ip' },
          { value: 'header', label: 'header' },
        ],
      },
      { key: 'rate_per_second', label: 'Rate (req/sec)', type: 'number', min: 1 },
      { key: 'burst_capacity', label: 'Burst Capacity', type: 'number', min: 1 },
      { key: 'overdraft_percent', label: 'Overdraft (%)', type: 'number', min: 0, max: 100 },
      { key: 'sync_interval_ms', label: 'Sync Interval (ms)', type: 'number', min: 10 },
      {
        key: 'fallback_behavior',
        label: 'Fallback Behavior',
        type: 'select',
        options: [
          { value: 'memory', label: 'memory — Fall back to local shards' },
          { value: 'allow', label: 'allow — Fail open' },
          { value: 'deny', label: 'deny — Fail closed' },
        ],
      },
      { key: 'etp_id', label: 'Distributed ETP Store (optional)', type: 'etp_ref', hint: 'Valkey / Redis / Dragonfly' },
      { key: 'key_headers', label: 'Key Headers', type: 'string_list', placeholder: 'x-tenant-id', fullWidth: true },
    ],
    summarize: (c) =>
      `${String(c.rate_per_second ?? '—')} rps · burst ${String(c.burst_capacity ?? '—')}${c.etp_id ? ` · ${String(c.etp_id)}` : ''}`,
  },
  {
    kind: 'api_metering',
    name: 'API Metering',
    phase: 'pre_upstream',
    category: 'Traffic',
    description: 'Tiered request quota and micro-credit API usage metering',
    defaultId: 'api-metering',
    defaultConfig: {
      key_header: 'x-tenant-id',
      tiers: [],
    },
    fields: [
      { key: 'key_header', label: 'Tenant Key Header', type: 'text', placeholder: 'x-tenant-id' },
      { key: 'etp_id', label: 'Metering ETP Store (optional)', type: 'etp_ref' },
      { key: 'tiers', label: 'Quota Tiers (JSON)', type: 'json', fullWidth: true },
    ],
    summarize: (c) => `key ${String(c.key_header ?? 'x-tenant-id')} · ${arrLen(c.tiers)} tiers`,
  },
  {
    kind: 'header_mutation',
    name: 'Request Header Mutation',
    phase: 'pre_upstream',
    category: 'Transform',
    description: 'Set, append, or strip HTTP headers before proxying upstream',
    defaultId: 'req-header-mutation',
    defaultConfig: {
      set_headers: { 'x-gateway-proxy': 'velda-edge' },
      remove_headers: ['x-powered-by'],
      append_headers: {},
    },
    fields: [
      { key: 'set_headers', label: 'Set Headers', type: 'kv_map', fullWidth: true },
      { key: 'append_headers', label: 'Append Headers', type: 'kv_map', fullWidth: true },
      { key: 'remove_headers', label: 'Remove Headers', type: 'string_list', placeholder: 'x-powered-by', fullWidth: true },
    ],
    summarize: (c) =>
      `+${objLen(c.set_headers)} set · +${objLen(c.append_headers)} append · -${arrLen(c.remove_headers)} remove`,
  },
  {
    kind: 'url_rewrite',
    name: 'URL Rewrite',
    phase: 'pre_upstream',
    category: 'Transform',
    description: 'Path prefix/regex rewrite and query string transformation rules',
    defaultId: 'api-url-rewrite',
    defaultConfig: {
      rules: [],
    },
    fields: [
      { key: 'rules', label: 'Rewrite Rules (JSON)', type: 'json', fullWidth: true },
    ],
    summarize: (c) => `${arrLen(c.rules)} rewrite rules`,
  },
  {
    kind: 'canary',
    name: 'Canary Traffic Split',
    phase: 'pre_upstream',
    category: 'Routing',
    description: 'Deterministic hash or header-based canary traffic splitting',
    defaultId: 'canary-rollout',
    defaultConfig: {
      canary_upstream: 'canary-v2',
      ratio: 100,
      rules: [],
      hash_headers: ['x-user-id'],
    },
    fields: [
      { key: 'canary_upstream', label: 'Canary Upstream', type: 'upstream_ref' },
      { key: 'ratio', label: 'Canary Ratio', type: 'number', hint: 'basis points or %', min: 0 },
      { key: 'hash_headers', label: 'Sticky Hash Headers', type: 'string_list', placeholder: 'x-user-id', fullWidth: true },
      { key: 'rules', label: 'Match Rules (JSON)', type: 'json', fullWidth: true },
    ],
    summarize: (c) => `→ ${String(c.canary_upstream ?? '—')} (ratio ${String(c.ratio ?? 0)})`,
  },
  {
    kind: 'request_mirror',
    name: 'Request Mirror',
    phase: 'pre_upstream',
    category: 'Routing',
    description: 'Asynchronous shadow traffic mirroring to a secondary upstream',
    defaultId: 'shadow-mirror',
    defaultConfig: {
      mirror_upstream: 'shadow-backend',
      sample_rate: 0.1,
    },
    fields: [
      { key: 'mirror_upstream', label: 'Mirror Upstream', type: 'upstream_ref' },
      { key: 'sample_rate', label: 'Sample Rate', type: 'number', hint: '0.0 – 1.0', min: 0, max: 1, step: 0.05 },
    ],
    summarize: (c) => `→ ${String(c.mirror_upstream ?? '—')} (${Math.round(Number(c.sample_rate ?? 0) * 100)}%)`,
  },
  {
    kind: 'http_cache_lookup',
    name: 'HTTP Cache Lookup',
    phase: 'pre_upstream',
    category: 'Caching',
    description: 'Edge in-memory / ETP cache lookup (pairs with http_cache_store)',
    defaultId: 'edge-cache-lookup',
    defaultConfig: {
      max_memory_mb: 64,
      default_ttl_secs: 60,
    },
    fields: [
      { key: 'max_memory_mb', label: 'Max Memory (MB)', type: 'number', min: 1 },
      { key: 'default_ttl_secs', label: 'Default TTL (secs)', type: 'number', min: 1 },
      { key: 'etp_id', label: 'Shared Cache ETP (optional)', type: 'etp_ref' },
    ],
    summarize: (c) => `${String(c.max_memory_mb ?? 64)} MB · TTL ${String(c.default_ttl_secs ?? 60)}s`,
  },
  {
    kind: 'fault_injection',
    name: 'Fault Injection',
    phase: 'pre_upstream',
    category: 'Chaos',
    description: 'Deterministic HTTP abort or artificial latency injection for resilience testing',
    defaultId: 'chaos-fault',
    defaultConfig: {
      abort: null,
      delay: null,
    },
    fields: [
      { key: 'abort', label: 'Abort Spec (JSON or null)', type: 'json', fullWidth: true },
      { key: 'delay', label: 'Delay Spec (JSON or null)', type: 'json', fullWidth: true },
    ],
    summarize: (c) => [c.abort ? 'abort' : '', c.delay ? 'delay' : ''].filter(Boolean).join(' + ') || 'inactive',
  },
  {
    kind: 'request_termination',
    name: 'Request Termination',
    phase: 'pre_upstream',
    category: 'Traffic',
    description: 'Short-circuit matching requests with a static HTTP status & response body',
    defaultId: 'maintenance-503',
    defaultConfig: {
      status_code: 503,
      body: 'Service under maintenance',
      content_type: 'text/plain',
    },
    fields: [
      { key: 'status_code', label: 'Status Code', type: 'number', min: 100, max: 599 },
      { key: 'content_type', label: 'Content-Type', type: 'text', placeholder: 'application/json' },
      { key: 'body', label: 'Response Body', type: 'text', fullWidth: true },
    ],
    summarize: (c) => `HTTP ${String(c.status_code ?? 503)} · ${String(c.content_type ?? 'text/plain')}`,
  },
  {
    kind: 'security_headers',
    name: 'Security Headers',
    phase: 'post_response',
    category: 'Security',
    description: 'Inject HSTS, CSP, Frame-Options, COOP/COEP/CORP hardening headers',
    defaultId: 'edge-security-headers',
    defaultConfig: {
      hsts: { enable: true, max_age_secs: 31536000, include_subdomains: true, preload: false },
      frame_options: 'DENY',
      content_type_nosniff: true,
      referrer_policy: 'strict-origin-when-cross-origin',
      content_security_policy: null,
      permissions_policy: null,
      cross_origin_opener_policy: 'same-origin',
      cross_origin_embedder_policy: 'require-corp',
      cross_origin_resource_policy: 'same-origin',
      cross_domain_policies: 'none',
      xss_protection: '0',
    },
    fields: [
      {
        key: 'frame_options',
        label: 'X-Frame-Options',
        type: 'select',
        options: [
          { value: 'DENY', label: 'DENY' },
          { value: 'SAMEORIGIN', label: 'SAMEORIGIN' },
        ],
      },
      { key: 'content_type_nosniff', label: 'X-Content-Type-Options: nosniff', type: 'boolean' },
      { key: 'referrer_policy', label: 'Referrer-Policy', type: 'text' },
      { key: 'cross_origin_opener_policy', label: 'COOP', type: 'text' },
      { key: 'cross_origin_embedder_policy', label: 'COEP', type: 'text' },
      { key: 'cross_origin_resource_policy', label: 'CORP', type: 'text' },
      { key: 'content_security_policy', label: 'Content-Security-Policy', type: 'text', fullWidth: true },
      { key: 'hsts', label: 'HSTS Config (JSON)', type: 'json', fullWidth: true },
    ],
    summarize: (c) => `frame=${String(c.frame_options ?? 'DENY')}${c.content_type_nosniff ? ' · nosniff' : ''}`,
  },
  {
    kind: 'cors',
    name: 'CORS Response',
    phase: 'post_response',
    category: 'Traffic',
    description: 'Append Access-Control-* response headers for allowed browser origins',
    defaultId: 'edge-cors',
    defaultConfig: {
      allow_origins: ['https://app.velda.io'],
      expose_headers: ['x-request-id'],
      allow_credentials: true,
    },
    fields: [
      { key: 'allow_credentials', label: 'Allow Credentials', type: 'boolean' },
      { key: 'allow_origins', label: 'Allow Origins', type: 'string_list', placeholder: 'https://app.velda.io', fullWidth: true },
      { key: 'expose_headers', label: 'Expose Headers', type: 'string_list', placeholder: 'x-request-id', fullWidth: true },
    ],
    summarize: (c) => `${arrLen(c.allow_origins)} origins${c.allow_credentials ? ' · credentials' : ''}`,
  },
  {
    kind: 'http_cache_store',
    name: 'HTTP Cache Store',
    phase: 'post_response',
    category: 'Caching',
    description: 'Store cacheable upstream responses in edge cache',
    defaultId: 'edge-cache-store',
    defaultConfig: {
      max_object_bytes: 1048576,
      default_ttl_secs: 60,
    },
    fields: [
      { key: 'max_object_bytes', label: 'Max Object Size (bytes)', type: 'number', min: 1 },
      { key: 'default_ttl_secs', label: 'Default TTL (secs)', type: 'number', min: 1 },
    ],
    summarize: (c) => `max ${Math.round(Number(c.max_object_bytes ?? 0) / 1024)} KiB · TTL ${String(c.default_ttl_secs ?? 60)}s`,
  },
  {
    kind: 'response_header_mutation',
    name: 'Response Header Mutation',
    phase: 'post_response',
    category: 'Transform',
    description: 'Set, append, or strip HTTP headers on responses returned to clients',
    defaultId: 'resp-header-mutation',
    defaultConfig: {
      set_headers: {},
      remove_headers: ['server', 'x-powered-by'],
    },
    fields: [
      { key: 'set_headers', label: 'Set Headers', type: 'kv_map', fullWidth: true },
      { key: 'remove_headers', label: 'Remove Headers', type: 'string_list', placeholder: 'server', fullWidth: true },
    ],
    summarize: (c) => `+${objLen(c.set_headers)} set · -${arrLen(c.remove_headers)} remove`,
  },
  {
    kind: 'response_compression',
    name: 'Response Compression',
    phase: 'post_response',
    category: 'Transform',
    description: 'On-the-fly zstd, brotli, and gzip response payload compression',
    defaultId: 'edge-compression',
    defaultConfig: {
      algorithms: ['zstd', 'br', 'gzip'],
      min_bytes: 1024,
    },
    fields: [
      { key: 'min_bytes', label: 'Minimum Payload (bytes)', type: 'number', min: 0 },
      { key: 'algorithms', label: 'Algorithms (priority order)', type: 'string_list', placeholder: 'zstd', fullWidth: true },
    ],
    summarize: (c) =>
      `${Array.isArray(c.algorithms) ? c.algorithms.join('/') : 'zstd'} · >= ${String(c.min_bytes ?? 1024)}B`,
  },
  {
    kind: 'openai_token_quota',
    name: 'LLM Token Quota',
    phase: 'post_response',
    category: 'AI',
    description: 'OpenAI-compatible LLM token accounting and per-tenant TPM quota',
    defaultId: 'ai-token-quota',
    defaultConfig: {
      key_header: 'x-tenant-id',
      max_tokens_per_minute: 100000,
    },
    fields: [
      { key: 'key_header', label: 'Tenant Key Header', type: 'text', placeholder: 'x-tenant-id' },
      { key: 'max_tokens_per_minute', label: 'Max Tokens / Min', type: 'number', min: 1 },
    ],
    summarize: (c) => `${String(c.max_tokens_per_minute ?? 0)} TPM · ${String(c.key_header ?? 'x-tenant-id')}`,
  },
  {
    kind: 'health_probe',
    name: 'Health Probe Server',
    phase: 'background',
    category: 'Observability',
    description: 'Dedicated HTTP /healthz and /readyz liveness endpoint on each Data Plane node',
    defaultId: 'node-health-probe',
    defaultConfig: {
      bind: '127.0.0.1:9090',
    },
    fields: [
      { key: 'bind', label: 'Bind Address', type: 'text', placeholder: '127.0.0.1:9090' },
    ],
    summarize: (c) => `bind ${String(c.bind ?? '127.0.0.1:9090')}`,
  },
  {
    kind: 'log_exporter',
    name: 'Log Exporter',
    phase: 'background',
    category: 'Observability',
    description: 'Zero-alloc background telemetry access log shipper (Loki, ClickHouse, ES, OTLP, Kafka, stdout)',
    defaultId: 'obs-logs',
    defaultConfig: {
      targets: [
        {
          mode: 'local',
          target: 'stdout',
          format: 'json',
          flush_interval_ms: 1000,
          max_batch_size: 1000,
        },
      ],
    },
    fields: [
      { key: 'targets', label: 'Export Targets (JSON array)', type: 'json', fullWidth: true },
    ],
    summarize: (c) => {
      if (!Array.isArray(c.targets) || c.targets.length === 0) return '0 targets';
      const labels = c.targets
        .map((t) => {
          const r = t as Record<string, unknown>;
          return String(r.etp_id || r.provider || r.target || r.mode || 'target');
        })
        .slice(0, 3);
      return `${c.targets.length} target${c.targets.length > 1 ? 's' : ''} → ${labels.join(', ')}`;
    },
  },
  {
    kind: 'metrics_exporter',
    name: 'Metrics Exporter',
    phase: 'background',
    category: 'Observability',
    description: 'Prometheus scrape endpoint, Remote Write, OTLP, or StatsD metrics exporter',
    defaultId: 'obs-metrics',
    defaultConfig: {
      targets: [{ mode: 'prometheus_pull', bind: '0.0.0.0:9100', path: '/metrics' }],
    },
    fields: [
      { key: 'targets', label: 'Export Targets (JSON array)', type: 'json', fullWidth: true },
    ],
    summarize: (c) => {
      if (!Array.isArray(c.targets) || c.targets.length === 0) return '0 targets';
      const labels = c.targets
        .map((t) => {
          const r = t as Record<string, unknown>;
          return String(r.bind || r.etp_id || r.mode || 'target');
        })
        .slice(0, 3);
      return `${c.targets.length} target${c.targets.length > 1 ? 's' : ''} → ${labels.join(', ')}`;
    },
  },
  {
    kind: 'trace_exporter',
    name: 'Trace Exporter',
    phase: 'background',
    category: 'Observability',
    description: 'Distributed OTLP trace span batch exporter to Tempo / Jaeger via ETP',
    defaultId: 'obs-traces',
    defaultConfig: {
      etp_id: 'otlp-main',
      service_name: 'velda-edge',
    },
    fields: [
      { key: 'etp_id', label: 'OTLP ETP Transport', type: 'etp_ref', hint: 'Tempo / Jaeger / OTLP' },
      { key: 'service_name', label: 'Service Name', type: 'text', placeholder: 'velda-edge' },
      { key: 'targets', label: 'Multi-Target Config (optional JSON)', type: 'json', fullWidth: true },
    ],
    summarize: (c) => {
      if (Array.isArray(c.targets) && c.targets.length > 0) {
        const first = c.targets[0] as Record<string, unknown>;
        return `${c.targets.length} target(s) → ${String(first.etp_id || first.provider || 'otlp')}`;
      }
      return `ETP ${String(c.etp_id ?? '—')} · ${String(c.service_name ?? 'velda-edge')}`;
    },
  },
];

export function findPluginSpec(kind: string): PluginSpec | undefined {
  return PLUGIN_CATALOG.find((p) => p.kind === kind);
}
