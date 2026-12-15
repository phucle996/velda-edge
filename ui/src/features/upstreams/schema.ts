import type { Endpoint, Upstream } from '../../api/types';

export type UpstreamMode = 'endpoints' | 'dns';
export type UpstreamTransport = 'tcp' | 'udp' | 'quic' | 'rdma';
export type UpstreamAppProto = Upstream['application_protocol'];

export const LB_ALGORITHMS: { value: string; label: string }[] = [
  { value: 'round_robin', label: 'round_robin — Round Robin' },
  { value: 'weighted_round_robin', label: 'weighted_round_robin — Weighted RR' },
  { value: 'least_conn', label: 'least_conn — Least Connections' },
  { value: 'p2c', label: 'p2c — Power of Two Choices' },
  { value: 'random', label: 'random — Random' },
  { value: 'ip_hash', label: 'ip_hash — Client IP Hash' },
];

export interface TimeoutsForm {
  connect_ms: number;
  idle_ms: number;
  request_ms: number;
}

export interface PoolForm {
  concurrency_shards: number;
  max_idle_per_key: number;
  max_concurrent_streams: number;
  idle_timeout_ms: number;
  max_lifetime_ms: number;
}

export interface BufferForm {
  proxy_buffering: boolean;
  proxy_buffer_size: number;
  client_body_buffer_size: number;
  max_body_size: number;
  proxy_buffers_count: number;
  proxy_buffers_size: number;
}

export interface HealthCheckForm {
  passive_enabled: boolean;
  passive_max_failures: number;
  passive_cooldown_ms: number;
  active_enabled: boolean;
  active_check_type: 'http' | 'tcp';
  active_interval_ms: number;
  active_timeout_ms: number;
  active_unhealthy_threshold: number;
  active_healthy_threshold: number;
  active_path: string;
  active_expected_statuses: string;
}

export interface DnsForm {
  host: string;
  port: number;
  resolver_mode: 'system' | 'custom';
  nameservers: string;
  refresh_interval_ms: number;
}

export interface UpstreamTlsForm {
  enabled: boolean;
  sni: string;
  tls12: boolean;
  tls13: boolean;
  alpn: string;
  insecure_skip_verify: boolean;
  ca_pem: string;
  client_cert_pem: string;
  client_key_pem: string;
}

export interface UpstreamFormState {
  id: string;
  mode: UpstreamMode;
  transport: UpstreamTransport;
  appProto: UpstreamAppProto;
  streamClient: boolean;
  streamServer: boolean;
  lbAlgo: string;
  endpoints: Endpoint[];
  dns: DnsForm;
  timeouts: TimeoutsForm;
  pool: PoolForm;
  buffer: BufferForm;
  health: HealthCheckForm;
  tls: UpstreamTlsForm;
  enabled: boolean;
}

export const DEFAULT_TIMEOUTS: TimeoutsForm = {
  connect_ms: 2000,
  idle_ms: 60_000,
  request_ms: 30_000,
};

export const DEFAULT_POOL: PoolForm = {
  concurrency_shards: 16,
  max_idle_per_key: 64,
  max_concurrent_streams: 256,
  idle_timeout_ms: 60_000,
  max_lifetime_ms: 300_000,
};

export const DEFAULT_BUFFER: BufferForm = {
  proxy_buffering: true,
  proxy_buffer_size: 16 * 1024,
  client_body_buffer_size: 64 * 1024,
  max_body_size: 10 * 1024 * 1024,
  proxy_buffers_count: 8,
  proxy_buffers_size: 16 * 1024,
};

export const DEFAULT_HEALTH: HealthCheckForm = {
  passive_enabled: true,
  passive_max_failures: 3,
  passive_cooldown_ms: 10_000,
  active_enabled: false,
  active_check_type: 'http',
  active_interval_ms: 5000,
  active_timeout_ms: 2000,
  active_unhealthy_threshold: 3,
  active_healthy_threshold: 2,
  active_path: '/healthz',
  active_expected_statuses: '200, 204',
};

export const DEFAULT_DNS: DnsForm = {
  host: 'backend.internal',
  port: 8080,
  resolver_mode: 'system',
  nameservers: '',
  refresh_interval_ms: 5000,
};

export const DEFAULT_TLS: UpstreamTlsForm = {
  enabled: false,
  sni: '',
  tls12: true,
  tls13: true,
  alpn: 'http/1.1',
  insecure_skip_verify: false,
  ca_pem: '',
  client_cert_pem: '',
  client_key_pem: '',
};

export function isL4UpstreamApp(appProto: UpstreamAppProto): boolean {
  return appProto === 'tcp' || appProto === 'udp';
}

export function allowedTransportsForApp(appProto: UpstreamAppProto): UpstreamTransport[] {
  switch (appProto) {
    case 'http1':
    case 'http2':
    case 'grpc_h2':
    case 'tcp':
      return ['tcp', 'rdma'];
    case 'http3':
    case 'grpc_h3':
      return ['quic', 'udp'];
    case 'udp':
      return ['udp'];
  }
}

export function expectedAlpnForApp(
  appProto: UpstreamAppProto,
  transport: UpstreamTransport = 'tcp',
): string | null {
  switch (appProto) {
    case 'http1':
      return transport === 'tcp' ? 'http/1.1' : null;
    case 'http2':
    case 'grpc_h2':
      return transport === 'tcp' ? 'h2' : null;
    case 'http3':
      return 'h3';
    case 'grpc_h3':
    case 'tcp':
    case 'udp':
      return null;
  }
}

export function defaultAlpnForApp(
  appProto: UpstreamAppProto,
  transport: UpstreamTransport = 'tcp',
): string {
  if (appProto === 'grpc_h3') {
    return 'grpc-exp, h3';
  }
  return expectedAlpnForApp(appProto, transport) ?? 'h2, http/1.1';
}

export function appProtoLabel(appProto: UpstreamAppProto): string {
  switch (appProto) {
    case 'http1':
      return 'HTTP/1.1';
    case 'http2':
      return 'HTTP/2';
    case 'http3':
      return 'HTTP/3';
    case 'grpc_h2':
      return 'gRPC/H2';
    case 'grpc_h3':
      return 'gRPC/H3';
    case 'tcp':
      return 'TCP';
    case 'udp':
      return 'UDP';
  }
}

export function appProtoTone(appProto: UpstreamAppProto): 'blue' | 'emerald' | 'purple' | 'amber' {
  switch (appProto) {
    case 'http1':
    case 'http2':
    case 'http3':
      return 'blue';
    case 'grpc_h2':
    case 'grpc_h3':
      return 'emerald';
    case 'tcp':
      return 'purple';
    case 'udp':
      return 'amber';
  }
}

export function formatDurationMs(ms?: number | null): string {
  if (!ms || !Number.isFinite(ms) || ms <= 0) return 'unset';
  if (ms < 1000) return `${ms}ms`;
  if (ms % 60_000 === 0) return `${ms / 60_000}m`;
  if (ms % 1000 === 0) return `${ms / 1000}s`;
  return `${(ms / 1000).toFixed(1)}s`;
}

export function formatBytes(bytes?: number | null): string {
  if (!bytes || !Number.isFinite(bytes) || bytes <= 0) return '0 B';
  if (bytes >= 1024 * 1024 && bytes % (1024 * 1024) === 0) return `${bytes / (1024 * 1024)} MiB`;
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
  if (bytes >= 1024 && bytes % 1024 === 0) return `${bytes / 1024} KiB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${bytes} B`;
}

function positiveNum(raw: unknown, fallback: number): number {
  const n = typeof raw === 'number' ? raw : Number(raw);
  return Number.isFinite(n) && n > 0 ? n : fallback;
}

function splitCSV(raw: string): string[] {
  return raw
    .split(',')
    .map((s) => s.trim())
    .filter(Boolean);
}

function parseStatusCodes(raw: string): number[] {
  return raw
    .split(',')
    .map((s) => Number(s.trim()))
    .filter((n) => Number.isInteger(n) && n >= 100 && n <= 599);
}

export function createDefaultUpstreamForm(): UpstreamFormState {
  return {
    id: '',
    mode: 'endpoints',
    transport: 'tcp',
    appProto: 'http1',
    streamClient: false,
    streamServer: false,
    lbAlgo: 'round_robin',
    endpoints: [{ address: '127.0.0.1:9000', weight: 100 }],
    dns: { ...DEFAULT_DNS },
    timeouts: { ...DEFAULT_TIMEOUTS },
    pool: { ...DEFAULT_POOL },
    buffer: { ...DEFAULT_BUFFER },
    health: { ...DEFAULT_HEALTH },
    tls: { ...DEFAULT_TLS },
    enabled: true,
  };
}

export function hydrateUpstreamForm(item: Upstream): UpstreamFormState {
  const tgt = (item.target ?? {}) as Record<string, unknown>;
  const res = (item.resolver ?? {}) as Record<string, unknown>;
  const to = (item.timeouts ?? {}) as Record<string, unknown>;
  const pl = (item.pool ?? {}) as Record<string, unknown>;
  const bf = (item.buffer ?? {}) as Record<string, unknown>;
  const hc = (item.health_check ?? {}) as Record<string, unknown>;
  const passive = (hc.passive ?? {}) as Record<string, unknown>;
  const active = (hc.active ?? {}) as Record<string, unknown>;

  let tls: UpstreamTlsForm = { ...DEFAULT_TLS };
  if (item.tls && typeof item.tls === 'object') {
    const t = item.tls as Record<string, unknown>;
    const versions = Array.isArray(t.versions) ? t.versions.map(String) : ['tls1.2', 'tls1.3'];
    tls = {
      enabled: true,
      sni: Array.isArray(t.sni) ? t.sni.join(', ') : '',
      tls12: versions.includes('tls1.2'),
      tls13: versions.includes('tls1.3'),
      alpn: Array.isArray(t.alpn) ? t.alpn.join(', ') : 'h2, http/1.1',
      insecure_skip_verify: Boolean(t.insecure_skip_verify),
      ca_pem: typeof t.ca_pem === 'string' ? t.ca_pem : '',
      client_cert_pem: typeof t.client_cert_pem === 'string' ? t.client_cert_pem : '',
      client_key_pem: typeof t.client_key_pem === 'string' ? t.client_key_pem : '',
    };
  }

  return {
    id: item.id,
    mode: item.mode === 'dns' ? 'dns' : 'endpoints',
    transport: item.transport_protocol,
    appProto: item.application_protocol,
    streamClient: item.streaming?.includes('client') ?? false,
    streamServer: item.streaming?.includes('server') ?? false,
    lbAlgo: String((item.load_balancer as { algorithm?: string })?.algorithm ?? 'round_robin'),
    endpoints: item.endpoints?.length
      ? item.endpoints.map((e) => ({ address: e.address, weight: e.weight }))
      : [{ address: '127.0.0.1:9000', weight: 100 }],
    dns: {
      host: typeof tgt.host === 'string' && tgt.host ? tgt.host : DEFAULT_DNS.host,
      port: positiveNum(tgt.port, DEFAULT_DNS.port),
      resolver_mode: res.mode === 'custom' ? 'custom' : 'system',
      nameservers: Array.isArray(res.nameservers) ? res.nameservers.join(', ') : '',
      refresh_interval_ms: positiveNum(res.refresh_interval_ms, DEFAULT_DNS.refresh_interval_ms),
    },
    timeouts: {
      connect_ms: positiveNum(to.connect_ms, DEFAULT_TIMEOUTS.connect_ms),
      idle_ms: positiveNum(to.idle_ms, DEFAULT_TIMEOUTS.idle_ms),
      request_ms: positiveNum(to.request_ms, DEFAULT_TIMEOUTS.request_ms),
    },
    pool: {
      concurrency_shards: positiveNum(pl.concurrency_shards, DEFAULT_POOL.concurrency_shards),
      max_idle_per_key: positiveNum(pl.max_idle_per_key, DEFAULT_POOL.max_idle_per_key),
      max_concurrent_streams: positiveNum(
        pl.max_concurrent_streams,
        DEFAULT_POOL.max_concurrent_streams,
      ),
      idle_timeout_ms: positiveNum(pl.idle_timeout_ms, DEFAULT_POOL.idle_timeout_ms),
      max_lifetime_ms: positiveNum(pl.max_lifetime_ms, DEFAULT_POOL.max_lifetime_ms),
    },
    buffer: {
      proxy_buffering:
        typeof bf.proxy_buffering === 'boolean'
          ? bf.proxy_buffering
          : DEFAULT_BUFFER.proxy_buffering,
      proxy_buffer_size: positiveNum(bf.proxy_buffer_size, DEFAULT_BUFFER.proxy_buffer_size),
      client_body_buffer_size: positiveNum(
        bf.client_body_buffer_size,
        DEFAULT_BUFFER.client_body_buffer_size,
      ),
      max_body_size: positiveNum(bf.max_body_size, DEFAULT_BUFFER.max_body_size),
      proxy_buffers_count: positiveNum(bf.proxy_buffers_count, DEFAULT_BUFFER.proxy_buffers_count),
      proxy_buffers_size: positiveNum(bf.proxy_buffers_size, DEFAULT_BUFFER.proxy_buffers_size),
    },
    health: {
      passive_enabled:
        typeof passive.enabled === 'boolean' ? passive.enabled : DEFAULT_HEALTH.passive_enabled,
      passive_max_failures: positiveNum(
        passive.max_consecutive_failures,
        DEFAULT_HEALTH.passive_max_failures,
      ),
      passive_cooldown_ms: positiveNum(passive.cooldown_ms, DEFAULT_HEALTH.passive_cooldown_ms),
      active_enabled:
        typeof active.enabled === 'boolean' ? active.enabled : DEFAULT_HEALTH.active_enabled,
      active_check_type: active.check_type === 'tcp' ? 'tcp' : 'http',
      active_interval_ms: positiveNum(active.interval_ms, DEFAULT_HEALTH.active_interval_ms),
      active_timeout_ms: positiveNum(active.timeout_ms, DEFAULT_HEALTH.active_timeout_ms),
      active_unhealthy_threshold: positiveNum(
        active.unhealthy_threshold,
        DEFAULT_HEALTH.active_unhealthy_threshold,
      ),
      active_healthy_threshold: positiveNum(
        active.healthy_threshold,
        DEFAULT_HEALTH.active_healthy_threshold,
      ),
      active_path:
        typeof active.path === 'string' && active.path ? active.path : DEFAULT_HEALTH.active_path,
      active_expected_statuses:
        Array.isArray(active.expected_statuses) && active.expected_statuses.length > 0
          ? active.expected_statuses.join(', ')
          : DEFAULT_HEALTH.active_expected_statuses,
    },
    tls,
    enabled: item.enabled,
  };
}

export function duplicateUpstreamForm(
  item: Upstream,
  existingIds: Set<string>,
): UpstreamFormState {
  const base = hydrateUpstreamForm(item);
  let candidate = `${item.id}-copy`;
  let idx = 2;
  while (existingIds.has(candidate)) {
    candidate = `${item.id}-copy-${idx}`;
    idx += 1;
  }
  return { ...base, id: candidate };
}

export function buildUpstreamPayload(form: UpstreamFormState) {
  const streaming: string[] = [];
  if (!isL4UpstreamApp(form.appProto)) {
    if (form.streamClient) streaming.push('client');
    if (form.streamServer) streaming.push('server');
  }

  const activeCheck: Record<string, unknown> = {
    enabled: form.health.active_enabled,
    interval_ms: form.health.active_interval_ms,
    timeout_ms: form.health.active_timeout_ms,
    unhealthy_threshold: form.health.active_unhealthy_threshold,
    healthy_threshold: form.health.active_healthy_threshold,
    check_type: form.health.active_check_type,
  };
  if (form.health.active_check_type === 'http') {
    activeCheck.path = form.health.active_path.trim();
    activeCheck.expected_statuses = parseStatusCodes(form.health.active_expected_statuses);
  }

  let tlsPayload: Record<string, unknown> | null = null;
  if (form.tls.enabled && form.transport !== 'rdma') {
    const versions: string[] = [];
    if (form.tls.tls12) versions.push('tls1.2');
    if (form.tls.tls13) versions.push('tls1.3');
    tlsPayload = {
      sni: splitCSV(form.tls.sni),
      versions,
      alpn: splitCSV(form.tls.alpn),
      insecure_skip_verify: form.tls.insecure_skip_verify,
      ...(form.tls.ca_pem.trim() ? { ca_pem: form.tls.ca_pem.trim() } : {}),
      ...(form.tls.client_cert_pem.trim()
        ? { client_cert_pem: form.tls.client_cert_pem.trim() }
        : {}),
      ...(form.tls.client_key_pem.trim()
        ? { client_key_pem: form.tls.client_key_pem.trim() }
        : {}),
    };
  }

  return {
    id: form.id.trim(),
    mode: form.mode,
    transport_protocol: form.transport,
    application_protocol: form.appProto,
    streaming,
    endpoints:
      form.mode === 'endpoints'
        ? form.endpoints
            .filter((e) => e.address.trim())
            .map((e) => ({ address: e.address.trim(), weight: e.weight }))
        : [],
    target: form.mode === 'dns' ? { host: form.dns.host.trim(), port: form.dns.port } : null,
    resolver:
      form.mode === 'dns'
        ? {
            mode: form.dns.resolver_mode,
            nameservers:
              form.dns.resolver_mode === 'custom' ? splitCSV(form.dns.nameservers) : [],
            refresh_interval_ms: form.dns.refresh_interval_ms,
          }
        : null,
    load_balancer: { algorithm: form.lbAlgo },
    timeouts: { ...form.timeouts },
    pool: { ...form.pool },
    buffer: isL4UpstreamApp(form.appProto) ? null : { ...form.buffer },
    health_check: {
      passive: {
        enabled: form.health.passive_enabled,
        max_consecutive_failures: form.health.passive_max_failures,
        cooldown_ms: form.health.passive_cooldown_ms,
      },
      active: activeCheck,
    },
    tls: tlsPayload,
    enabled: form.enabled,
  };
}

export function getUpstreamValidationWarnings(form: UpstreamFormState): string[] {
  const warnings: string[] = [];
  if (!allowedTransportsForApp(form.appProto).includes(form.transport)) {
    warnings.push(
      `${appProtoLabel(form.appProto)} upstream requires transport: ${allowedTransportsForApp(form.appProto).join(' / ')}.`,
    );
  }
  if (form.mode === 'endpoints') {
    const valid = form.endpoints.filter((e) => e.address.trim());
    if (valid.length === 0) {
      warnings.push('Static endpoints mode requires at least one physical endpoint.');
    }
    if (valid.some((e) => !Number.isFinite(e.weight) || e.weight <= 0)) {
      warnings.push('Every physical endpoint must declare weight > 0.');
    }
  } else {
    if (!form.dns.host.trim() || form.dns.port <= 0 || form.dns.port > 65535) {
      warnings.push('DNS target requires a non-empty hostname and port 1–65535.');
    }
    if (form.dns.resolver_mode === 'custom' && splitCSV(form.dns.nameservers).length === 0) {
      warnings.push('Custom DNS resolver requires at least one nameserver (host:port).');
    }
  }
  const isQuic = form.appProto === 'http3' || form.appProto === 'grpc_h3';
  if (isQuic && !form.tls.enabled) {
    warnings.push(
      `${appProtoLabel(form.appProto)} over ${form.transport.toUpperCase()} requires Upstream TLS with a non-empty SNI.`,
    );
  }
  if (form.tls.enabled) {
    if (splitCSV(form.tls.sni).length === 0) {
      warnings.push('Upstream TLS requires at least one SNI hostname.');
    }
    if (!form.tls.tls12 && !form.tls.tls13) {
      warnings.push('Upstream TLS requires at least one TLS version (tls1.2 or tls1.3).');
    }
    const alpns = splitCSV(form.tls.alpn).map((a) => a.toLowerCase());
    if (alpns.length === 0) {
      warnings.push('Upstream TLS requires at least one ALPN protocol.');
    } else {
      const expected = expectedAlpnForApp(form.appProto, form.transport);
      if (expected && !alpns.includes(expected)) {
        warnings.push(
          `${appProtoLabel(form.appProto)} upstream requires "${expected}" in tls.alpn (Data Plane rejects ALPN mismatch).`,
        );
      }
    }
    const hasCert = Boolean(form.tls.client_cert_pem.trim());
    const hasKey = Boolean(form.tls.client_key_pem.trim());
    if (hasCert !== hasKey) {
      warnings.push('mTLS requires both Client Cert PEM and Client Key PEM.');
    }
  }
  return warnings;
}
