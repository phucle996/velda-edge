import type { Listener, Plugin, Route, Upstream } from '../../api/types';

export type RouteKind = 'l7' | 'l4';
export type RouteProtocol = 'http' | 'grpc' | 'tcp' | 'udp' | 'etp';
export type PathMatchMode = 'prefix' | 'exact';
export type AffinityType = 'client_ip' | 'token';

export const HTTP_ONLY_PLUGIN_KINDS = new Set([
  'cors_preflight',
  'https_redirect',
  'resource_limit',
  'waf_lite',
  'method_filter',
  'hmac_auth',
  'csrf',
  'bot_detection',
  'url_rewrite',
  'http_cache_lookup',
  'request_termination',
  'serverless_invoke',
  'security_headers',
  'cors',
  'http_cache_store',
  'response_header_mutation',
  'response_compression',
  'openai_token_quota',
  'custom_script',
]);

export type RouteTargetType = 'upstream' | 'container' | 'etp';

export interface RouteFormState {
  id: string;
  listenerId: string;
  targetType: RouteTargetType;
  upstreamId: string;
  containerId: string;
  etpId: string;
  host: string;
  pathMode: PathMatchMode;
  pathValue: string;
  preRoute: string[];
  preUpstream: string[];
  postResponse: string[];
  downstreamIdleMs: number;
  affinityType: AffinityType;
  affinityOffset: number;
  affinityLen: number;
  enabled: boolean;
  fallbackProtocol: RouteProtocol;
}

function positiveNum(raw: unknown, fallback: number): number {
  const n = typeof raw === 'number' ? raw : Number(raw);
  return Number.isFinite(n) && n > 0 ? n : fallback;
}

export function resolveListenerProtocol(listener?: Listener): RouteProtocol | null {
  if (!listener) return null;
  if (listener.application_protocol === 'grpc') return 'grpc';
  if (listener.application_protocol === 'etp') return 'etp';
  if (listener.application_protocol === 'raw') {
    return listener.transport_protocol === 'udp' ? 'udp' : 'tcp';
  }
  return 'http';
}

export function resolveRouteProtocol(route: Route, listener?: Listener): RouteProtocol {
  const fromListener = resolveListenerProtocol(listener);
  if (fromListener) return fromListener;
  if (route.etp_id?.trim()) return 'etp';
  if (route.kind === 'l4') {
    return route.match?.protocol === 'udp' ? 'udp' : 'tcp';
  }
  return route.match?.protocol === 'grpc' ? 'grpc' : 'http';
}

export function protocolToKind(proto: RouteProtocol): RouteKind {
  return proto === 'tcp' || proto === 'udp' || proto === 'etp' ? 'l4' : 'l7';
}

export function isUpstreamCompatible(upstream: Upstream, proto: RouteProtocol): boolean {
  switch (proto) {
    case 'http':
      return (
        upstream.application_protocol === 'http1' ||
        upstream.application_protocol === 'http2' ||
        upstream.application_protocol === 'http3'
      );
    case 'grpc':
      return upstream.application_protocol === 'grpc';
    case 'tcp':
      return upstream.application_protocol === 'raw' && upstream.transport_protocol === 'tcp';
    case 'udp':
      return upstream.application_protocol === 'raw' && upstream.transport_protocol === 'udp';
    case 'etp':
      return false;
  }
}

export function isPluginCompatible(plugin: Plugin, proto: RouteProtocol): boolean {
  if (proto === 'tcp' || proto === 'udp' || proto === 'etp') return false;
  if (plugin.phase === 'background') return false;
  if (proto === 'grpc' && HTTP_ONLY_PLUGIN_KINDS.has(plugin.kind)) return false;
  return true;
}

export function protocolTone(proto: RouteProtocol): 'blue' | 'emerald' | 'purple' | 'amber' {
  switch (proto) {
    case 'http':
      return 'blue';
    case 'grpc':
      return 'emerald';
    case 'tcp':
      return 'purple';
    case 'udp':
    case 'etp':
      return 'amber';
  }
}

export function protocolLabel(proto: RouteProtocol): string {
  switch (proto) {
    case 'http':
      return 'HTTP';
    case 'grpc':
      return 'gRPC';
    case 'tcp':
      return 'TCP';
    case 'udp':
      return 'UDP';
    case 'etp':
      return 'ETP';
  }
}

export function formatDurationMs(ms?: number | null): string {
  if (!ms || !Number.isFinite(ms) || ms <= 0) return 'unset';
  if (ms < 1000) return `${ms}ms`;
  if (ms % 60_000 === 0) return `${ms / 60_000}m`;
  if (ms % 1000 === 0) return `${ms / 1000}s`;
  return `${(ms / 1000).toFixed(1)}s`;
}

export function getIdleTimeoutMs(route: Route): number | undefined {
  const v = (route.timeouts as { downstream_idle_ms?: unknown } | undefined)?.downstream_idle_ms;
  const n = typeof v === 'number' ? v : Number(v);
  return Number.isFinite(n) && n > 0 ? n : undefined;
}

export function getAttachedPlugins(route: Route): {
  preRoute: string[];
  preUpstream: string[];
  postResponse: string[];
  all: string[];
} {
  const preRoute = route.plugins?.pre_route ?? [];
  const preUpstream = route.plugins?.pre_upstream ?? [];
  const postResponse = route.plugins?.post_response ?? [];
  return {
    preRoute,
    preUpstream,
    postResponse,
    all: [...preRoute, ...preUpstream, ...postResponse],
  };
}

export function createDefaultRouteForm(
  listeners: Listener[],
  upstreams: Upstream[],
  presetListenerId?: string,
): RouteFormState {
  const listener =
    (presetListenerId ? listeners.find((l) => l.id === presetListenerId) : undefined) ??
    listeners[0];
  const proto = resolveListenerProtocol(listener) ?? 'http';
  const compatibleUpstream = upstreams.find((u) => isUpstreamCompatible(u, proto));

  return {
    id: '',
    listenerId: listener?.id ?? '',
    targetType: proto === 'etp' ? 'etp' : 'upstream',
    upstreamId: compatibleUpstream?.id ?? '',
    containerId: '',
    etpId: '',
    host: '',
    pathMode: 'prefix',
    pathValue: proto === 'http' ? '/' : '',
    preRoute: [],
    preUpstream: [],
    postResponse: [],
    downstreamIdleMs: 60_000,
    affinityType: 'client_ip',
    affinityOffset: 0,
    affinityLen: 8,
    enabled: true,
    fallbackProtocol: proto,
  };
}

export function hydrateRouteForm(item: Route, listener?: Listener): RouteFormState {
  const to = (item.timeouts ?? {}) as Record<string, unknown>;
  const aff = (item.session_affinity ?? {}) as Record<string, unknown>;
  const hasExact = Boolean(item.match?.path?.trim());

  const isContainer = Boolean(item.container_id?.trim());
  const isEtp = Boolean(item.etp_id?.trim());

  return {
    id: item.id,
    listenerId: item.listener_id,
    targetType: isEtp ? 'etp' : isContainer ? 'container' : 'upstream',
    upstreamId: item.upstream_id ?? '',
    containerId: item.container_id ?? '',
    etpId: item.etp_id ?? '',
    host: item.match?.host ?? '',
    pathMode: hasExact ? 'exact' : 'prefix',
    pathValue: hasExact ? (item.match?.path ?? '') : (item.match?.path_prefix ?? ''),
    preRoute: [...(item.plugins?.pre_route ?? [])],
    preUpstream: [...(item.plugins?.pre_upstream ?? [])],
    postResponse: [...(item.plugins?.post_response ?? [])],
    downstreamIdleMs: positiveNum(to.downstream_idle_ms, 60_000),
    affinityType: aff.type === 'token' ? 'token' : 'client_ip',
    affinityOffset: typeof aff.offset === 'number' && aff.offset >= 0 ? aff.offset : 0,
    affinityLen: positiveNum(aff.len, 8),
    enabled: item.enabled,
    fallbackProtocol: resolveRouteProtocol(item, listener),
  };
}

export function duplicateRouteForm(
  item: Route,
  existingIds: Set<string>,
  listener?: Listener,
): RouteFormState {
  const base = hydrateRouteForm(item, listener);
  let candidate = `${item.id}-copy`;
  let idx = 2;
  while (existingIds.has(candidate)) {
    candidate = `${item.id}-copy-${idx}`;
    idx += 1;
  }
  return { ...base, id: candidate };
}

export function buildRoutePayload(form: RouteFormState, listener?: Listener) {
  const proto = resolveListenerProtocol(listener) ?? form.fallbackProtocol;
  const kind = protocolToKind(proto);
  const pathVal = form.pathValue.trim();

  const match =
    kind === 'l7'
      ? {
          ...(form.host.trim() ? { host: form.host.trim() } : {}),
          ...(pathVal
            ? form.pathMode === 'exact'
              ? { path: pathVal }
              : { path_prefix: pathVal }
            : {}),
        }
      : { protocol: proto === 'etp' ? 'tcp' : proto };

  const useEtp = form.targetType === 'etp';
  const useContainer = form.targetType === 'container';

  return {
    id: form.id.trim(),
    kind,
    listener_id: form.listenerId,
    ...(useEtp
      ? { etp_id: form.etpId }
      : useContainer
        ? { container_id: form.containerId }
        : { upstream_id: form.upstreamId }),
    match,
    timeouts: {
      downstream_idle_ms: form.downstreamIdleMs,
    },
    session_affinity:
      proto === 'udp'
        ? {
            type: form.affinityType,
            offset: form.affinityType === 'token' ? form.affinityOffset : 0,
            len: form.affinityType === 'token' ? form.affinityLen : 8,
          }
        : null,
    plugins:
      kind === 'l7'
        ? {
            pre_route: form.preRoute,
            pre_upstream: form.preUpstream,
            post_response: form.postResponse,
          }
        : {},
    enabled: form.enabled,
  };
}

export function getRouteValidationWarnings(
  form: RouteFormState,
  listeners: Listener[],
  upstreams: Upstream[],
  plugins: Plugin[],
): string[] {
  const warnings: string[] = [];
  const listener = listeners.find((l) => l.id === form.listenerId);
  const upstream = upstreams.find((u) => u.id === form.upstreamId);
  const proto = resolveListenerProtocol(listener) ?? form.fallbackProtocol;

  if (form.targetType === 'etp') {
    if (listener && proto !== 'etp') {
      warnings.push(`ETPs can only be exposed on L4 ETP listeners, not ${protocolLabel(proto)}.`);
    } else if (!form.etpId) {
      warnings.push('Select an ETP target.');
    }
  } else if (form.targetType === 'container') {
    if (listener && proto !== 'http') {
      warnings.push(`Containers can only be targeted by HTTP listeners, not ${protocolLabel(proto)}.`);
    } else if (!form.containerId) {
      warnings.push('Select a Serverless Container target.');
    }
  } else if (listener && proto === 'etp') {
    warnings.push('L4 ETP listeners require an ETP target.');
  } else if (upstream && !isUpstreamCompatible(upstream, proto)) {
    warnings.push(
      `Upstream "${upstream.id}" (${upstream.transport_protocol}/${upstream.application_protocol}) is incompatible with ${protocolLabel(proto)} listener "${form.listenerId}".`,
    );
  }

  if (proto === 'http' || proto === 'grpc') {
    const pathVal = form.pathValue.trim();
    if (!form.host.trim() && !pathVal) {
      warnings.push(
        proto === 'grpc'
          ? 'gRPC route must declare an Authority or a Service / Method path.'
          : 'HTTP route must declare a Host or a Path match rule.',
      );
    }
    if (pathVal && !pathVal.startsWith('/')) {
      warnings.push(
        proto === 'grpc'
          ? form.pathMode === 'exact'
            ? 'gRPC Method must start with "/" (e.g. /pkg.Service/Method).'
            : 'gRPC Service must start with "/" (e.g. /pkg.Service).'
          : 'Path must start with "/".',
      );
    }
  }

  if (proto === 'grpc') {
    const pluginMap = new Map(plugins.map((p) => [p.id, p]));
    const attached = [...form.preRoute, ...form.preUpstream, ...form.postResponse];
    for (const pid of attached) {
      const p = pluginMap.get(pid);
      if (p && HTTP_ONLY_PLUGIN_KINDS.has(p.kind)) {
        warnings.push(`Plugin "${p.id}" (${p.kind}) is HTTP-only and cannot attach to a gRPC route.`);
      }
    }
  }

  if (proto === 'udp' && form.affinityType === 'token') {
    if (!Number.isInteger(form.affinityLen) || form.affinityLen < 1 || form.affinityLen > 16) {
      warnings.push('UDP token affinity length must be between 1 and 16 bytes.');
    }
    if (!Number.isInteger(form.affinityOffset) || form.affinityOffset < 0 || form.affinityOffset + form.affinityLen > 65535) {
      warnings.push('UDP token affinity offset + length must be within 0..65535 bytes.');
    }
  }

  if (!Number.isFinite(form.downstreamIdleMs) || form.downstreamIdleMs <= 0) {
    warnings.push('Downstream idle timeout must be greater than 0 ms.');
  }

  return warnings;
}
