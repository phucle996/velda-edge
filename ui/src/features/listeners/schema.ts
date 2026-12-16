import type { Listener, ListenerProtocol, XdpZeroCopyMode } from '../../api/types';

export type AppProto = ListenerProtocol;

export function isUdpProtocol(proto: ListenerProtocol): boolean {
  return proto === 'http3' || proto === 'grpc_h3' || proto === 'udp';
}

export function isQuicProtocol(proto: ListenerProtocol): boolean {
  return proto === 'http3' || proto === 'grpc_h3';
}

export function isL4OrAiProtocol(proto: ListenerProtocol): boolean {
  return proto === 'tcp' || proto === 'udp' || proto === 'etp' || proto === 'ai';
}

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

export interface TcpForm {
  copy_buffer_size: number;
  idle_timeout_ms: number;
}

export interface AiForm {
  quota_etp_id: string;
  model_ids: string[];
  max_body_bytes: number;
  idle_timeout_ms: number;
}

export interface XdpForm {
  interface: string;
  engine: 'pass_filter' | 'af_xdp';
  attach_mode: 'skb' | 'drv' | 'hw';
  zero_copy_mode: XdpZeroCopyMode;
  frame_count: number;
  drop_ipv4_text: string;
}

export interface ListenerFormState {
  id: string;
  address: string;
  protocol: ListenerProtocol;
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
  tcp: TcpForm;
  ai: AiForm;
}

const DEFAULT_XDP: XdpForm = {
  interface: 'eth0',
  engine: 'pass_filter',
  attach_mode: 'drv',
  zero_copy_mode: 'copy',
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

const DEFAULT_TCP: TcpForm = {
  copy_buffer_size: 64 * 1024,
  idle_timeout_ms: 60_000,
};

const DEFAULT_AI: AiForm = {
  quota_etp_id: '',
  model_ids: [],
  max_body_bytes: 4 * 1024 * 1024,
  idle_timeout_ms: 60_000,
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

function hydrateTcp(raw: unknown): TcpForm {
  if (!raw || typeof raw !== 'object') return { ...DEFAULT_TCP };
  const r = raw as Record<string, unknown>;
  return {
    copy_buffer_size: posNum(r.copy_buffer_size, DEFAULT_TCP.copy_buffer_size),
    idle_timeout_ms: posNum(r.idle_timeout_ms, DEFAULT_TCP.idle_timeout_ms),
  };
}

function hydrateAi(raw: unknown): AiForm {
  if (!raw || typeof raw !== 'object') {
    return {
      ...DEFAULT_AI,
      model_ids: [],
    };
  }
  const r = raw as Record<string, unknown>;
  const model_ids: string[] = Array.isArray(r.model_ids)
    ? r.model_ids.filter((m): m is string => typeof m === 'string' && m.trim().length > 0)
    : [];
  return {
    quota_etp_id: typeof r.quota_etp_id === 'string' ? r.quota_etp_id : '',
    model_ids,
    max_body_bytes: posNum(r.max_body_bytes, DEFAULT_AI.max_body_bytes),
    idle_timeout_ms: posNum(r.idle_timeout_ms, DEFAULT_AI.idle_timeout_ms),
  };
}

export function createDefaultListenerForm(): ListenerFormState {
  return {
    id: '',
    address: '0.0.0.0:8080',
    protocol: 'http',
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
    tcp: { ...DEFAULT_TCP },
    ai: {
      ...DEFAULT_AI,
      model_ids: [],
    },
  };
}

export function hydrateListenerForm(item: Listener): ListenerFormState {
  const rate = item.telemetry_sampling?.rate;
  const pc = (item.protocol_config ?? {}) as Record<string, unknown>;
  const rawXdp = item.xdp;
  const xdpForm: XdpForm = rawXdp
    ? {
        interface: rawXdp.interface || DEFAULT_XDP.interface,
        engine: rawXdp.engine === 'af_xdp' ? 'af_xdp' : 'pass_filter',
        attach_mode:
          rawXdp.attach_mode === 'skb' || rawXdp.attach_mode === 'hw' ? rawXdp.attach_mode : 'drv',
        zero_copy_mode:
          rawXdp.zero_copy_mode === 'zero_copy' || rawXdp.zero_copy_mode === 'auto'
            ? rawXdp.zero_copy_mode
            : 'copy',
        frame_count: posNum(rawXdp.frame_count, DEFAULT_XDP.frame_count),
        drop_ipv4_text: Array.isArray(rawXdp.drop_ipv4) ? rawXdp.drop_ipv4.join(', ') : '',
      }
    : { ...DEFAULT_XDP };
  return {
    id: item.id,
    address: item.address,
    protocol: item.protocol,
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
    tcp: hydrateTcp(pc.tcp),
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

export function listenerProtoLabel(proto: ListenerProtocol): string {
  switch (proto) {
    case 'http':
      return 'HTTP';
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
    case 'etp':
      return 'ETP';
    case 'ai':
      return 'AI Gateway';
  }
}

export function listenerProtoTone(
  proto: ListenerProtocol,
): 'blue' | 'emerald' | 'purple' | 'amber' {
  if (proto === 'http' || proto === 'http3') return 'blue';
  if (proto === 'grpc_h2' || proto === 'grpc_h3') return 'emerald';
  if (proto === 'etp' || proto === 'udp') return 'amber';
  return 'purple';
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
  if (isQuicProtocol(form.protocol) && !form.tlsEnabled) {
    warnings.push(
      `${listenerProtoLabel(form.protocol)} runs over QUIC and requires TLS Termination enabled.`,
    );
  }
  if (form.protocol === 'ai') {
    if (!form.ai.quota_etp_id.trim()) {
      warnings.push('AI Gateway listener requires a mandatory Quota ETP (KV or SQL storage ETP).');
    }
    if (form.ai.max_body_bytes <= 0 || form.ai.max_body_bytes > 16 * 1024 * 1024) {
      warnings.push('AI Gateway max_body_bytes must be between 1 byte and 16 MiB.');
    }
  }
  if (!isL4OrAiProtocol(form.protocol) && (!Number.isFinite(form.samplingRate) || form.samplingRate < 0 || form.samplingRate > 1)) {
    warnings.push('Telemetry sampling rate must be between 0.0 and 1.0.');
  }
  if (form.protocol === 'http') {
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
    if (form.xdp.engine === 'af_xdp' && !isUdpProtocol(form.protocol)) {
      warnings.push('AF_XDP ingress engine requires a UDP protocol (HTTP/3, gRPC/H3, or UDP).');
    }
    if (form.xdp.engine === 'af_xdp') {
      if (form.xdp.zero_copy_mode === 'zero_copy' && form.xdp.attach_mode === 'skb') {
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
  if (!isL4OrAiProtocol(form.protocol)) {
    if (form.streamClient) streaming.push('client');
    if (form.streamServer) streaming.push('server');
  }
  const protocol_config: Record<string, unknown> = {};
  if (form.protocol === 'http') {
    protocol_config.http1 = serializeHttp1(form.http1);
    protocol_config.http2 = serializeHttp2(form.http2);
  } else if (form.protocol === 'http3') {
    protocol_config.http3 = { ...form.http3 };
  } else if (form.protocol === 'grpc_h2' || form.protocol === 'grpc_h3') {
    protocol_config.grpc = { ...form.grpc };
  } else if (form.protocol === 'tcp' || form.protocol === 'etp') {
    protocol_config.tcp = { ...form.tcp };
  } else if (form.protocol === 'ai') {
    protocol_config.ai = {
      quota_etp_id: form.ai.quota_etp_id.trim(),
      model_ids: form.ai.model_ids.map((m) => m.trim()).filter(Boolean),
      max_body_bytes: form.ai.max_body_bytes,
      idle_timeout_ms: form.ai.idle_timeout_ms,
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
                zero_copy_mode: form.xdp.zero_copy_mode,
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
    protocol: form.protocol,
    streaming,
    tls_enabled: form.tlsEnabled,
    telemetry_sampling: isL4OrAiProtocol(form.protocol) ? null : { rate: form.samplingRate },
    xdp,
    protocol_config,
    enabled: form.enabled,
  };
}
