import type { Listener } from '../../api/types';

export type AppProto = Listener['application_protocol'];

export interface AltSvcForm {
  enabled: boolean;
  port: number;
  max_age: number;
  persist: boolean;
}

export interface Http1Form {
  max_body_size: number;
  max_header_size: number;
  idle_timeout_ms: number;
  max_keepalive_requests: number;
  header_read_timeout_ms: number;
  client_body_buffer_size: number;
  initial_buffer_capacity: number;
  shrink_threshold: number;
  alt_svc: AltSvcForm;
}

export interface Http2Form {
  max_body_size: number;
  max_header_size: number;
  idle_timeout_ms: number;
  max_concurrent_streams: number;
  initial_connection_window_size: number;
  initial_stream_window_size: number;
  max_frame_size: number;
  enable_push: boolean;
  max_consecutive_resets: number;
  max_pending_control_frames: number;
  max_continuation_frames: number;
  max_send_buffer_size: number;
  max_requests_per_connection: number;
  max_connection_duration_secs: number;
  alt_svc: AltSvcForm;
}

export interface Http3Form {
  max_body_size: number;
  max_header_size: number;
  idle_timeout_ms: number;
  max_concurrent_streams: number;
  max_concurrent_uni_streams: number;
  max_qpack_table_capacity: number;
}

export interface GrpcForm {
  max_message_size: number;
  max_header_size: number;
  idle_timeout_ms: number;
  max_concurrent_streams: number;
  keepalive_ping_interval_ms: number;
  keepalive_ping_timeout_ms: number;
  max_call_duration_ms: number;
}

export interface RawForm {
  copy_buffer_size: number;
  idle_timeout_ms: number;
}

export interface AiModelMappingForm {
  model: string;
  llm_upstream_id: string;
}

export interface AiGuardrailForm {
  enabled: boolean;
  action: 'block' | 'redact';
  scan_output: boolean;
  detect_secrets: boolean;
  detect_pii: boolean;
  detect_prompt_injection: boolean;
  blocked_terms: string[];
}

export interface AiCacheForm {
  enabled: boolean;
  l1_max_bytes: number;
  ttl_secs: number;
  semantic_enabled: boolean;
  embedding_upstream_id: string;
  embedding_model: string;
  vector_etp_id: string;
  similarity_threshold: number;
  max_l2_candidates: number;
  charge_quota_on_hit: boolean;
}

export interface AiForm {
  quota_etp_id: string;
  model_mappings: AiModelMappingForm[];
  max_body_bytes: number;
  idle_timeout_ms: number;
  guardrail: AiGuardrailForm;
  cache: AiCacheForm;
}

export interface XdpForm {
  interface: string;
  engine: 'pass_filter' | 'af_xdp';
  attach_mode: 'skb' | 'drv' | 'hw';
  zero_copy: boolean;
  frame_count: number;
  drop_ipv4_text: string;
}

export interface ListenerFormState {
  id: string;
  address: string;
  transport: 'tcp' | 'udp';
  appProto: AppProto;
  ingressMode: 'socket' | 'xdp';
  xdp: XdpForm;
  streamClient: boolean;
  streamServer: boolean;
  tlsEnabled: boolean;
  enabled: boolean;
  samplingRate: number;
  http1: Http1Form;
  http2: Http2Form;
  http3: Http3Form;
  grpc: GrpcForm;
  raw: RawForm;
  ai: AiForm;
}

const DEFAULT_XDP: XdpForm = {
  interface: 'eth0',
  engine: 'pass_filter',
  attach_mode: 'drv',
  zero_copy: false,
  frame_count: 2048,
  drop_ipv4_text: '',
};

const DEFAULT_ALT_SVC: AltSvcForm = {
  enabled: false,
  port: 443,
  max_age: 86400,
  persist: false,
};

const DEFAULT_HTTP1: Http1Form = {
  max_body_size: 10 * 1024 * 1024,
  max_header_size: 64 * 1024,
  idle_timeout_ms: 60_000,
  max_keepalive_requests: 1000,
  header_read_timeout_ms: 10_000,
  client_body_buffer_size: 64 * 1024,
  initial_buffer_capacity: 8 * 1024,
  shrink_threshold: 64 * 1024,
  alt_svc: { ...DEFAULT_ALT_SVC },
};

const DEFAULT_HTTP2: Http2Form = {
  max_body_size: 10 * 1024 * 1024,
  max_header_size: 64 * 1024,
  idle_timeout_ms: 60_000,
  max_concurrent_streams: 256,
  initial_connection_window_size: 1024 * 1024,
  initial_stream_window_size: 256 * 1024,
  max_frame_size: 16_384,
  enable_push: false,
  max_consecutive_resets: 100,
  max_pending_control_frames: 1000,
  max_continuation_frames: 16,
  max_send_buffer_size: 512 * 1024,
  max_requests_per_connection: 10_000,
  max_connection_duration_secs: 3600,
  alt_svc: { ...DEFAULT_ALT_SVC },
};

const DEFAULT_HTTP3: Http3Form = {
  max_body_size: 10 * 1024 * 1024,
  max_header_size: 64 * 1024,
  idle_timeout_ms: 30_000,
  max_concurrent_streams: 256,
  max_concurrent_uni_streams: 16,
  max_qpack_table_capacity: 4096,
};

const DEFAULT_GRPC: GrpcForm = {
  max_message_size: 4 * 1024 * 1024,
  max_header_size: 64 * 1024,
  idle_timeout_ms: 60_000,
  max_concurrent_streams: 256,
  keepalive_ping_interval_ms: 30_000,
  keepalive_ping_timeout_ms: 10_000,
  max_call_duration_ms: 300_000,
};

const DEFAULT_RAW: RawForm = {
  copy_buffer_size: 64 * 1024,
  idle_timeout_ms: 60_000,
};

const DEFAULT_AI_GUARDRAIL: AiGuardrailForm = {
  enabled: false,
  action: 'block',
  scan_output: false,
  detect_secrets: true,
  detect_pii: true,
  detect_prompt_injection: true,
  blocked_terms: [],
};

const DEFAULT_AI_CACHE: AiCacheForm = {
  enabled: false,
  l1_max_bytes: 64 * 1024 * 1024,
  ttl_secs: 300,
  semantic_enabled: false,
  embedding_upstream_id: '',
  embedding_model: '',
  vector_etp_id: '',
  similarity_threshold: 0.92,
  max_l2_candidates: 128,
  charge_quota_on_hit: false,
};

const DEFAULT_AI: AiForm = {
  quota_etp_id: '',
  model_mappings: [],
  max_body_bytes: 4 * 1024 * 1024,
  idle_timeout_ms: 60_000,
  guardrail: { ...DEFAULT_AI_GUARDRAIL, blocked_terms: [] },
  cache: { ...DEFAULT_AI_CACHE },
};

function posNum(raw: unknown, fallback: number): number {
  const n = typeof raw === 'number' ? raw : Number(raw);
  return Number.isFinite(n) && n > 0 ? n : fallback;
}

function hydrateAltSvc(raw: unknown): AltSvcForm {
  if (!raw || typeof raw !== 'object') return { ...DEFAULT_ALT_SVC };
  const r = raw as Record<string, unknown>;
  return {
    enabled: true,
    port: posNum(r.port, DEFAULT_ALT_SVC.port),
    max_age: posNum(r.max_age, DEFAULT_ALT_SVC.max_age),
    persist: Boolean(r.persist),
  };
}

function hydrateHttp1(raw: unknown): Http1Form {
  if (!raw || typeof raw !== 'object') return { ...DEFAULT_HTTP1, alt_svc: { ...DEFAULT_ALT_SVC } };
  const r = raw as Record<string, unknown>;
  return {
    max_body_size: posNum(r.max_body_size, DEFAULT_HTTP1.max_body_size),
    max_header_size: posNum(r.max_header_size, DEFAULT_HTTP1.max_header_size),
    idle_timeout_ms: posNum(r.idle_timeout_ms, DEFAULT_HTTP1.idle_timeout_ms),
    max_keepalive_requests: posNum(r.max_keepalive_requests, DEFAULT_HTTP1.max_keepalive_requests),
    header_read_timeout_ms: posNum(r.header_read_timeout_ms, DEFAULT_HTTP1.header_read_timeout_ms),
    client_body_buffer_size: posNum(r.client_body_buffer_size, DEFAULT_HTTP1.client_body_buffer_size),
    initial_buffer_capacity: posNum(r.initial_buffer_capacity, DEFAULT_HTTP1.initial_buffer_capacity),
    shrink_threshold: posNum(r.shrink_threshold, DEFAULT_HTTP1.shrink_threshold),
    alt_svc: hydrateAltSvc(r.alt_svc),
  };
}

function hydrateHttp2(raw: unknown): Http2Form {
  if (!raw || typeof raw !== 'object') return { ...DEFAULT_HTTP2, alt_svc: { ...DEFAULT_ALT_SVC } };
  const r = raw as Record<string, unknown>;
  return {
    max_body_size: posNum(r.max_body_size, DEFAULT_HTTP2.max_body_size),
    max_header_size: posNum(r.max_header_size, DEFAULT_HTTP2.max_header_size),
    idle_timeout_ms: posNum(r.idle_timeout_ms, DEFAULT_HTTP2.idle_timeout_ms),
    max_concurrent_streams: posNum(r.max_concurrent_streams, DEFAULT_HTTP2.max_concurrent_streams),
    initial_connection_window_size: posNum(
      r.initial_connection_window_size,
      DEFAULT_HTTP2.initial_connection_window_size,
    ),
    initial_stream_window_size: posNum(
      r.initial_stream_window_size,
      DEFAULT_HTTP2.initial_stream_window_size,
    ),
    max_frame_size: posNum(r.max_frame_size, DEFAULT_HTTP2.max_frame_size),
    enable_push: Boolean(r.enable_push),
    max_consecutive_resets: posNum(r.max_consecutive_resets, DEFAULT_HTTP2.max_consecutive_resets),
    max_pending_control_frames: posNum(
      r.max_pending_control_frames,
      DEFAULT_HTTP2.max_pending_control_frames,
    ),
    max_continuation_frames: posNum(r.max_continuation_frames, DEFAULT_HTTP2.max_continuation_frames),
    max_send_buffer_size: posNum(r.max_send_buffer_size, DEFAULT_HTTP2.max_send_buffer_size),
    max_requests_per_connection: posNum(
      r.max_requests_per_connection,
      DEFAULT_HTTP2.max_requests_per_connection,
    ),
    max_connection_duration_secs: posNum(
      r.max_connection_duration_secs,
      DEFAULT_HTTP2.max_connection_duration_secs,
    ),
    alt_svc: hydrateAltSvc(r.alt_svc),
  };
}

function hydrateHttp3(raw: unknown): Http3Form {
  if (!raw || typeof raw !== 'object') return { ...DEFAULT_HTTP3 };
  const r = raw as Record<string, unknown>;
  return {
    max_body_size: posNum(r.max_body_size, DEFAULT_HTTP3.max_body_size),
    max_header_size: posNum(r.max_header_size, DEFAULT_HTTP3.max_header_size),
    idle_timeout_ms: posNum(r.idle_timeout_ms, DEFAULT_HTTP3.idle_timeout_ms),
    max_concurrent_streams: posNum(r.max_concurrent_streams, DEFAULT_HTTP3.max_concurrent_streams),
    max_concurrent_uni_streams: posNum(
      r.max_concurrent_uni_streams,
      DEFAULT_HTTP3.max_concurrent_uni_streams,
    ),
    max_qpack_table_capacity: posNum(r.max_qpack_table_capacity, DEFAULT_HTTP3.max_qpack_table_capacity),
  };
}

function hydrateGrpc(raw: unknown): GrpcForm {
  if (!raw || typeof raw !== 'object') return { ...DEFAULT_GRPC };
  const r = raw as Record<string, unknown>;
  return {
    max_message_size: posNum(r.max_message_size, DEFAULT_GRPC.max_message_size),
    max_header_size: posNum(r.max_header_size, DEFAULT_GRPC.max_header_size),
    idle_timeout_ms: posNum(r.idle_timeout_ms, DEFAULT_GRPC.idle_timeout_ms),
    max_concurrent_streams: posNum(r.max_concurrent_streams, DEFAULT_GRPC.max_concurrent_streams),
    keepalive_ping_interval_ms: posNum(
      r.keepalive_ping_interval_ms,
      DEFAULT_GRPC.keepalive_ping_interval_ms,
    ),
    keepalive_ping_timeout_ms: posNum(
      r.keepalive_ping_timeout_ms,
      DEFAULT_GRPC.keepalive_ping_timeout_ms,
    ),
    max_call_duration_ms: posNum(r.max_call_duration_ms, DEFAULT_GRPC.max_call_duration_ms),
  };
}

function hydrateRaw(raw: unknown): RawForm {
  if (!raw || typeof raw !== 'object') return { ...DEFAULT_RAW };
  const r = raw as Record<string, unknown>;
  return {
    copy_buffer_size: posNum(r.copy_buffer_size, DEFAULT_RAW.copy_buffer_size),
    idle_timeout_ms: posNum(r.idle_timeout_ms, DEFAULT_RAW.idle_timeout_ms),
  };
}

function hydrateAiGuardrail(raw: unknown): AiGuardrailForm {
  if (!raw || typeof raw !== 'object') {
    return { ...DEFAULT_AI_GUARDRAIL, blocked_terms: [] };
  }
  const r = raw as Record<string, unknown>;
  return {
    enabled: Boolean(r.enabled),
    action: r.action === 'redact' ? 'redact' : 'block',
    scan_output: Boolean(r.scan_output),
    detect_secrets: typeof r.detect_secrets === 'boolean' ? r.detect_secrets : true,
    detect_pii: typeof r.detect_pii === 'boolean' ? r.detect_pii : true,
    detect_prompt_injection:
      typeof r.detect_prompt_injection === 'boolean' ? r.detect_prompt_injection : true,
    blocked_terms: Array.isArray(r.blocked_terms)
      ? r.blocked_terms.filter((t): t is string => typeof t === 'string')
      : [],
  };
}

function hydrateAiCache(raw: unknown): AiCacheForm {
  if (!raw || typeof raw !== 'object') {
    return { ...DEFAULT_AI_CACHE };
  }
  const r = raw as Record<string, unknown>;
  const sim = typeof r.similarity_threshold === 'number' ? r.similarity_threshold : Number(r.similarity_threshold);
  return {
    enabled: Boolean(r.enabled),
    l1_max_bytes: posNum(r.l1_max_bytes, DEFAULT_AI_CACHE.l1_max_bytes),
    ttl_secs: posNum(r.ttl_secs, DEFAULT_AI_CACHE.ttl_secs),
    semantic_enabled: Boolean(r.semantic_enabled),
    embedding_upstream_id: typeof r.embedding_upstream_id === 'string' ? r.embedding_upstream_id : '',
    embedding_model: typeof r.embedding_model === 'string' ? r.embedding_model : '',
    vector_etp_id: typeof r.vector_etp_id === 'string' ? r.vector_etp_id : '',
    similarity_threshold: Number.isFinite(sim) && sim >= 0.8 && sim <= 0.9999 ? sim : DEFAULT_AI_CACHE.similarity_threshold,
    max_l2_candidates: posNum(r.max_l2_candidates, DEFAULT_AI_CACHE.max_l2_candidates),
    charge_quota_on_hit: Boolean(r.charge_quota_on_hit),
  };
}

function hydrateAi(raw: unknown): AiForm {
  if (!raw || typeof raw !== 'object') {
    return {
      ...DEFAULT_AI,
      model_mappings: [],
      guardrail: { ...DEFAULT_AI_GUARDRAIL, blocked_terms: [] },
      cache: { ...DEFAULT_AI_CACHE },
    };
  }
  const r = raw as Record<string, unknown>;
  const mappings: AiModelMappingForm[] = Array.isArray(r.model_mappings)
    ? r.model_mappings
        .filter((m): m is Record<string, unknown> => Boolean(m && typeof m === 'object'))
        .map((m) => ({
          model: typeof m.model === 'string' ? m.model : '',
          llm_upstream_id: typeof m.llm_upstream_id === 'string' ? m.llm_upstream_id : '',
        }))
    : [];
  return {
    quota_etp_id: typeof r.quota_etp_id === 'string' ? r.quota_etp_id : '',
    model_mappings: mappings,
    max_body_bytes: posNum(r.max_body_bytes, DEFAULT_AI.max_body_bytes),
    idle_timeout_ms: posNum(r.idle_timeout_ms, DEFAULT_AI.idle_timeout_ms),
    guardrail: hydrateAiGuardrail(r.guardrail),
    cache: hydrateAiCache(r.cache),
  };
}

export function createDefaultListenerForm(): ListenerFormState {
  return {
    id: '',
    address: '0.0.0.0:8080',
    transport: 'tcp',
    appProto: 'http',
    ingressMode: 'socket',
    xdp: { ...DEFAULT_XDP },
    streamClient: false,
    streamServer: false,
    tlsEnabled: false,
    enabled: true,
    samplingRate: 1.0,
    http1: { ...DEFAULT_HTTP1, alt_svc: { ...DEFAULT_ALT_SVC } },
    http2: { ...DEFAULT_HTTP2, alt_svc: { ...DEFAULT_ALT_SVC } },
    http3: { ...DEFAULT_HTTP3 },
    grpc: { ...DEFAULT_GRPC },
    raw: { ...DEFAULT_RAW },
    ai: {
      ...DEFAULT_AI,
      model_mappings: [],
      guardrail: { ...DEFAULT_AI_GUARDRAIL, blocked_terms: [] },
      cache: { ...DEFAULT_AI_CACHE },
    },
  };
}

export function hydrateListenerForm(item: Listener): ListenerFormState {
  const rate = item.telemetry_sampling?.rate;
  const pc = (item.protocol_config ?? {}) as Record<string, unknown>;
  const appProto: AppProto = item.application_protocol;
  const rawXdp = item.xdp;
  const xdpForm: XdpForm = rawXdp
    ? {
        interface: rawXdp.interface || DEFAULT_XDP.interface,
        engine: rawXdp.engine === 'af_xdp' ? 'af_xdp' : 'pass_filter',
        attach_mode:
          rawXdp.attach_mode === 'skb' || rawXdp.attach_mode === 'hw' ? rawXdp.attach_mode : 'drv',
        zero_copy: Boolean(rawXdp.zero_copy),
        frame_count: posNum(rawXdp.frame_count, DEFAULT_XDP.frame_count),
        drop_ipv4_text: Array.isArray(rawXdp.drop_ipv4) ? rawXdp.drop_ipv4.join(', ') : '',
      }
    : { ...DEFAULT_XDP };
  return {
    id: item.id,
    address: item.address,
    transport: item.transport_protocol,
    appProto,
    ingressMode: rawXdp ? 'xdp' : 'socket',
    xdp: xdpForm,
    streamClient: item.streaming?.includes('client') ?? false,
    streamServer: item.streaming?.includes('server') ?? false,
    tlsEnabled: item.tls_enabled,
    enabled: item.enabled,
    samplingRate: typeof rate === 'number' && Number.isFinite(rate) ? rate : 1.0,
    http1: hydrateHttp1(pc.http1),
    http2: hydrateHttp2(pc.http2),
    http3: hydrateHttp3(pc.http3),
    grpc: hydrateGrpc(pc.grpc),
    raw: hydrateRaw(pc.raw),
    ai: hydrateAi(pc.ai),
  };
}

function serializeHttp1(h: Http1Form) {
  const out: Record<string, unknown> = {
    max_body_size: h.max_body_size,
    max_header_size: h.max_header_size,
    idle_timeout_ms: h.idle_timeout_ms,
    max_keepalive_requests: h.max_keepalive_requests,
    header_read_timeout_ms: h.header_read_timeout_ms,
    client_body_buffer_size: h.client_body_buffer_size,
    initial_buffer_capacity: h.initial_buffer_capacity,
    shrink_threshold: h.shrink_threshold,
  };
  if (h.alt_svc.enabled) {
    out.alt_svc = { port: h.alt_svc.port, max_age: h.alt_svc.max_age, persist: h.alt_svc.persist };
  }
  return out;
}

function serializeHttp2(h: Http2Form) {
  const out: Record<string, unknown> = {
    max_body_size: h.max_body_size,
    max_header_size: h.max_header_size,
    idle_timeout_ms: h.idle_timeout_ms,
    max_concurrent_streams: h.max_concurrent_streams,
    initial_connection_window_size: h.initial_connection_window_size,
    initial_stream_window_size: h.initial_stream_window_size,
    max_frame_size: h.max_frame_size,
    enable_push: h.enable_push,
    max_consecutive_resets: h.max_consecutive_resets,
    max_pending_control_frames: h.max_pending_control_frames,
    max_continuation_frames: h.max_continuation_frames,
    max_send_buffer_size: h.max_send_buffer_size,
    max_requests_per_connection: h.max_requests_per_connection,
    max_connection_duration_secs: h.max_connection_duration_secs,
  };
  if (h.alt_svc.enabled) {
    out.alt_svc = { port: h.alt_svc.port, max_age: h.alt_svc.max_age, persist: h.alt_svc.persist };
  }
  return out;
}

export function formatDurationMs(ms?: number | null): string {
  if (!ms || !Number.isFinite(ms) || ms <= 0) return 'unset';
  if (ms < 1000) return `${ms}ms`;
  if (ms % 60_000 === 0) return `${ms / 60_000}m`;
  if (ms % 1000 === 0) return `${ms / 1000}s`;
  return `${(ms / 1000).toFixed(1)}s`;
}

export function formatDurationSecs(secs?: number | null): string {
  if (!secs || !Number.isFinite(secs) || secs <= 0) return 'unset';
  if (secs % 86400 === 0) return `${secs / 86400}d`;
  if (secs % 3600 === 0) return `${secs / 3600}h`;
  if (secs % 60 === 0) return `${secs / 60}m`;
  return `${secs}s`;
}

export function formatBytes(bytes?: number | null): string {
  if (!bytes || !Number.isFinite(bytes) || bytes <= 0) return '0 B';
  if (bytes >= 1024 * 1024 && bytes % (1024 * 1024) === 0) return `${bytes / (1024 * 1024)} MiB`;
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
  if (bytes >= 1024 && bytes % 1024 === 0) return `${bytes / 1024} KiB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${bytes} B`;
}

export function listenerProtoLabel(transport: 'tcp' | 'udp', appProto: AppProto): string {
  if (appProto === 'http') return transport === 'udp' ? 'HTTP/3' : 'HTTP';
  if (appProto === 'grpc') return transport === 'udp' ? 'gRPC/H3' : 'gRPC';
  if (appProto === 'etp') return 'ETP L4';
  if (appProto === 'ai') return transport === 'udp' ? 'AI/H3' : 'AI Gateway';
  return transport === 'udp' ? 'RAW UDP' : 'RAW TCP';
}

export function listenerProtoTone(
  transport: 'tcp' | 'udp',
  appProto: AppProto,
): 'blue' | 'emerald' | 'purple' | 'amber' {
  if (appProto === 'http') return 'blue';
  if (appProto === 'grpc') return 'emerald';
  if (appProto === 'etp') return 'amber';
  if (appProto === 'ai') return 'purple';
  return transport === 'udp' ? 'amber' : 'purple';
}

export function duplicateListenerForm(
  item: Listener,
  existingIds: Set<string>,
): ListenerFormState {
  const base = hydrateListenerForm(item);
  let candidate = `${item.id}-copy`;
  let idx = 2;
  while (existingIds.has(candidate)) {
    candidate = `${item.id}-copy-${idx}`;
    idx += 1;
  }
  return { ...base, id: candidate };
}

export function getListenerValidationWarnings(form: ListenerFormState): string[] {
  const warnings: string[] = [];
  const addr = form.address.trim();
  const lastColon = addr.lastIndexOf(':');
  const portNum = lastColon >= 0 ? Number(addr.slice(lastColon + 1)) : NaN;
  if (!addr || lastColon <= 0 || !Number.isInteger(portNum) || portNum < 1 || portNum > 65535) {
    warnings.push('Bind address must be a valid host:port with port 1–65535 (e.g. 0.0.0.0:8080).');
  }
  if (
    form.transport === 'udp' &&
    (form.appProto === 'http' || form.appProto === 'grpc' || form.appProto === 'ai') &&
    !form.tlsEnabled
  ) {
    warnings.push(
      `${listenerProtoLabel(form.transport, form.appProto)} runs over QUIC and requires TLS Termination enabled.`,
    );
  }
  if (form.appProto === 'etp' && form.transport !== 'tcp') {
    warnings.push('ETP L4 listener requires TCP transport.');
  }
  if (form.appProto === 'ai') {
    if (!form.ai.quota_etp_id.trim()) {
      warnings.push('AI Gateway listener requires a mandatory Quota ETP (KV or SQL storage ETP).');
    }
    if (form.ai.max_body_bytes <= 0 || form.ai.max_body_bytes > 16 * 1024 * 1024) {
      warnings.push('AI Gateway max_body_bytes must be between 1 byte and 16 MiB.');
    }
  }
  if (form.appProto !== 'raw' && form.appProto !== 'etp' && form.appProto !== 'ai' && (!Number.isFinite(form.samplingRate) || form.samplingRate < 0 || form.samplingRate > 1)) {
    warnings.push('Telemetry sampling rate must be between 0.0 and 1.0.');
  }
  if (form.appProto === 'http' && form.transport === 'tcp') {
    if (form.http2.initial_connection_window_size < 65535 || form.http2.initial_stream_window_size < 65535) {
      warnings.push('HTTP/2 initial connection and stream window sizes must be >= 65535 bytes.');
    }
    if (form.http2.max_frame_size < 16384 || form.http2.max_frame_size > 16777215) {
      warnings.push('HTTP/2 max_frame_size must be between 16384 and 16777215 bytes.');
    }
  }
  if (form.ingressMode === 'xdp') {
    if (!form.xdp.interface.trim()) {
      warnings.push('XDP ingress requires a network interface name (e.g. eth0 or enp1s0).');
    }
    if (form.xdp.engine === 'af_xdp' && form.transport !== 'udp') {
      warnings.push('AF_XDP ingress engine requires UDP transport (use PassFilter for TCP listeners).');
    }
    if (form.xdp.engine === 'af_xdp') {
      if (form.xdp.zero_copy && form.xdp.attach_mode === 'skb') {
        warnings.push('AF_XDP Zero-Copy DMA requires Native Driver (drv) or SmartNIC (hw) attach mode.');
      }
      const fc = form.xdp.frame_count;
      if (!Number.isInteger(fc) || fc < 64 || (fc & (fc - 1)) !== 0) {
        warnings.push('AF_XDP UMEM frame_count must be a power of two >= 64 (e.g. 1024, 2048, 4096).');
      }
    }
    if (form.xdp.engine === 'pass_filter' && form.xdp.drop_ipv4_text.trim()) {
      const ips = parseDropIpv4List(form.xdp.drop_ipv4_text);
      const ipv4Re = /^(25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)(\.(25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)){3}$/;
      const bad = ips.filter((ip) => !ipv4Re.test(ip));
      if (bad.length > 0) {
        warnings.push(`Invalid IPv4 address(es) in XDP drop list: ${bad.join(', ')}`);
      }
    }
  }
  return warnings;
}

function parseDropIpv4List(raw: string): string[] {
  return raw
    .split(/[\s,]+/)
    .map((s) => s.trim())
    .filter(Boolean);
}

export function buildListenerPayload(form: ListenerFormState) {
  const streaming: string[] = [];
  if (form.appProto !== 'raw' && form.appProto !== 'etp' && form.appProto !== 'ai') {
    if (form.streamClient) streaming.push('client');
    if (form.streamServer) streaming.push('server');
  }
  const protocol_config: Record<string, unknown> = {};
  if (form.appProto === 'http') {
    if (form.transport === 'udp') {
      protocol_config.http3 = { ...form.http3 };
    } else {
      protocol_config.http1 = serializeHttp1(form.http1);
      protocol_config.http2 = serializeHttp2(form.http2);
    }
  } else if (form.appProto === 'grpc') {
    protocol_config.grpc = { ...form.grpc };
  } else if (form.appProto === 'raw' || form.appProto === 'etp') {
    protocol_config.raw = { ...form.raw };
  } else if (form.appProto === 'ai') {
    const g = form.ai.guardrail;
    const c = form.ai.cache;
    const cleanTerms = g.blocked_terms.map((t) => t.trim()).filter(Boolean);
    protocol_config.ai = {
      quota_etp_id: form.ai.quota_etp_id.trim(),
      model_mappings: form.ai.model_mappings
        .map((m) => ({ model: m.model.trim(), llm_upstream_id: m.llm_upstream_id.trim() }))
        .filter((m) => m.model && m.llm_upstream_id),
      max_body_bytes: form.ai.max_body_bytes,
      idle_timeout_ms: form.ai.idle_timeout_ms,
      ...(g.enabled
        ? {
            guardrail: {
              enabled: true,
              action: g.action,
              scan_output: g.scan_output,
              detect_secrets: g.detect_secrets,
              detect_pii: g.detect_pii,
              detect_prompt_injection: g.detect_prompt_injection,
              blocked_terms: cleanTerms,
            },
          }
        : {}),
      ...(c.enabled
        ? {
            cache: {
              enabled: true,
              l1_max_bytes: c.l1_max_bytes,
              ttl_secs: c.ttl_secs,
              semantic_enabled: c.semantic_enabled,
              ...(c.semantic_enabled
                ? {
                    embedding_upstream_id: c.embedding_upstream_id.trim(),
                    embedding_model: c.embedding_model.trim(),
                    ...(c.vector_etp_id.trim() ? { vector_etp_id: c.vector_etp_id.trim() } : {}),
                    similarity_threshold: c.similarity_threshold,
                    max_l2_candidates: c.max_l2_candidates,
                  }
                : {}),
              charge_quota_on_hit: c.charge_quota_on_hit,
            },
          }
        : {}),
    };
  }

  const xdp =
    form.ingressMode === 'xdp'
      ? {
          interface: form.xdp.interface.trim(),
          engine: form.xdp.engine,
          attach_mode: form.xdp.attach_mode,
          ...(form.xdp.engine === 'af_xdp'
            ? {
                zero_copy: form.xdp.zero_copy,
                frame_count: form.xdp.frame_count,
              }
            : {}),
          ...(form.xdp.engine === 'pass_filter' && parseDropIpv4List(form.xdp.drop_ipv4_text).length > 0
            ? { drop_ipv4: parseDropIpv4List(form.xdp.drop_ipv4_text) }
            : {}),
        }
      : null;

  return {
    id: form.id.trim(),
    address: form.address.trim(),
    transport_protocol: form.transport,
    application_protocol: form.appProto,
    streaming,
    tls_enabled: form.tlsEnabled,
    telemetry_sampling:
      form.appProto === 'raw' || form.appProto === 'etp' || form.appProto === 'ai'
        ? null
        : { rate: form.samplingRate },
    xdp,
    protocol_config,
    enabled: form.enabled,
  };
}
