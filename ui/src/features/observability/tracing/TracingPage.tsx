import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useNavigate, useSearchParams } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import {
  ChevronDown,
  ChevronRight,
  Copy,
  FileText,
  GitBranch,
  Layers,
  Search,
  Sparkles,
} from 'lucide-react';
import { apiRequest, copyToClipboard, formatRelativeTime } from '../../../api/client';
import type { ListResponse, ObsConnection } from '../../../api/types';
import {
  Badge,
  Button,
  Drawer,
  EmptyState,
  Input,
  PageHeader,
  Panel,
  Select,
  StatCard,
  Table,
  sortRows,
  type SortState,
} from '../../../components/ui';

interface TempoSearchTrace {
  traceID: string;
  rootServiceName?: string;
  rootTraceName?: string;
  durationMs?: number;
  startTimeUnixNano?: string;
  spanSet?: { spans?: unknown[]; matched?: number };
  spanSets?: { spans?: unknown[]; matched?: number }[];
}

interface OtlpAttr {
  key: string;
  value?: {
    stringValue?: string;
    intValue?: string | number;
    doubleValue?: number;
    boolValue?: boolean;
  };
}

interface OtlpSpan {
  traceId?: string;
  spanId: string;
  parentSpanId?: string;
  name: string;
  kind?: string | number;
  startTimeUnixNano: string;
  endTimeUnixNano: string;
  attributes?: OtlpAttr[];
  status?: { code?: string | number; message?: string };
}

interface OtlpBatch {
  resource?: { attributes?: OtlpAttr[] };
  scopeSpans?: { scope?: { name?: string }; spans?: OtlpSpan[] }[];
}

interface ParsedSpan {
  spanId: string;
  parentSpanId: string;
  service: string;
  scope: string;
  name: string;
  kind: string;
  startNs: number;
  endNs: number;
  durationUs: number;
  isError: boolean;
  attributes: Record<string, string>;
  resourceAttrs: Record<string, string>;
  depth: number;
}

const SERVICE_COLORS = ['#5794F2', '#73BF69', '#FF9830', '#B877D9', '#56D4E8', '#F2495C'];

const RANGES = [
  { mins: 15, label: '15m' },
  { mins: 60, label: '1h' },
  { mins: 360, label: '6h' },
  { mins: 1440, label: '24h' },
] as const;

const TEMPO_PRESETS = [
  { label: 'All Edge Traces', q: '{ resource.service.name="velda-edge" }' },
  { label: '5xx Server Errors', q: '{ resource.service.name="velda-edge" && span.status_code >= 500 }' },
  { label: '429 Rate Limited', q: '{ resource.service.name="velda-edge" && span.status_code = 429 }' },
  { label: 'Error Spans', q: '{ resource.service.name="velda-edge" && status = error }' },
  { label: 'Slow (> 10ms)', q: '{ resource.service.name="velda-edge" && duration > 10ms }' },
  { label: 'Plugin Pipeline', q: '{ resource.service.name="velda-edge" && name=~"plugin\\..*" }' },
];

const JAEGER_PRESETS = [
  { label: 'All Edge Traces', q: 'service=velda-edge' },
  { label: '5xx Server Errors', q: 'service=velda-edge status_code=500' },
  { label: '429 Rate Limited', q: 'service=velda-edge status_code=429' },
  { label: 'Upstream Proxy', q: 'service=velda-edge operation=upstream.proxy' },
];

function decodeIdToHex(raw?: string): string {
  if (!raw) return '';
  if (/^[0-9a-fA-F]{16,32}$/.test(raw)) return raw.toLowerCase();
  try {
    const bin = atob(raw);
    let hex = '';
    for (let i = 0; i < bin.length; i++) {
      hex += bin.charCodeAt(i).toString(16).padStart(2, '0');
    }
    return hex;
  } catch {
    return raw;
  }
}

function attrMap(attrs?: OtlpAttr[]): Record<string, string> {
  const out: Record<string, string> = {};
  for (const a of attrs ?? []) {
    if (!a.key || !a.value) continue;
    const v = a.value;
    if (v.stringValue !== undefined) out[a.key] = v.stringValue;
    else if (v.intValue !== undefined) out[a.key] = String(v.intValue);
    else if (v.doubleValue !== undefined) out[a.key] = String(v.doubleValue);
    else if (v.boolValue !== undefined) out[a.key] = String(v.boolValue);
  }
  return out;
}

function normalizeKind(kind?: string | number): string {
  if (kind === 2 || kind === 'SPAN_KIND_SERVER') return 'SERVER';
  if (kind === 3 || kind === 'SPAN_KIND_CLIENT') return 'CLIENT';
  if (kind === 4 || kind === 'SPAN_KIND_PRODUCER') return 'PRODUCER';
  if (kind === 5 || kind === 'SPAN_KIND_CONSUMER') return 'CONSUMER';
  return 'INTERNAL';
}

function formatDurationUs(us: number): string {
  if (!Number.isFinite(us) || us <= 0) return '<1µs';
  if (us < 1000) return `${Math.round(us)}µs`;
  if (us < 1_000_000) return `${(us / 1000).toFixed(2)}ms`;
  return `${(us / 1_000_000).toFixed(2)}s`;
}

function parseTempoTrace(raw: { batches?: OtlpBatch[]; resourceSpans?: OtlpBatch[] }): ParsedSpan[] {
  const batches = raw.batches ?? raw.resourceSpans ?? [];
  const flat: Omit<ParsedSpan, 'depth'>[] = [];
  for (const b of batches) {
    const resAttrs = attrMap(b.resource?.attributes);
    const service = resAttrs['service.name'] || 'unknown';
    for (const ss of b.scopeSpans ?? []) {
      const scope = ss.scope?.name || '';
      for (const sp of ss.spans ?? []) {
        const attrs = attrMap(sp.attributes);
        const startNs = Number(sp.startTimeUnixNano || 0);
        const endNs = Number(sp.endTimeUnixNano || startNs);
        const statusNum = Number(attrs['status_code'] || attrs['http.status_code'] || 0);
        const isError =
          sp.status?.code === 'STATUS_CODE_ERROR' || sp.status?.code === 2 || statusNum >= 500;
        flat.push({
          spanId: decodeIdToHex(sp.spanId),
          parentSpanId: decodeIdToHex(sp.parentSpanId),
          service,
          scope,
          name: sp.name || 'span',
          kind: normalizeKind(sp.kind),
          startNs,
          endNs,
          durationUs: Math.max(0, (endNs - startNs) / 1000),
          isError,
          attributes: attrs,
          resourceAttrs: resAttrs,
        });
      }
    }
  }
  if (flat.length === 0) return [];

  const byId = new Map(flat.map((s) => [s.spanId, s]));
  const children = new Map<string, Omit<ParsedSpan, 'depth'>[]>();
  const roots: Omit<ParsedSpan, 'depth'>[] = [];

  for (const s of flat) {
    if (s.parentSpanId && byId.has(s.parentSpanId)) {
      const list = children.get(s.parentSpanId) ?? [];
      list.push(s);
      children.set(s.parentSpanId, list);
    } else {
      roots.push(s);
    }
  }

  const sortByStart = (arr: Omit<ParsedSpan, 'depth'>[]) => arr.sort((a, b) => a.startNs - b.startNs);
  sortByStart(roots);
  for (const list of children.values()) sortByStart(list);

  const ordered: ParsedSpan[] = [];
  const walk = (node: Omit<ParsedSpan, 'depth'>, depth: number) => {
    ordered.push({ ...node, depth });
    for (const ch of children.get(node.spanId) ?? []) {
      walk(ch, depth + 1);
    }
  };
  for (const r of roots) walk(r, 0);
  return ordered;
}

function splitMethodOp(op?: string): { method?: string; path: string } {
  if (!op) return { path: '—' };
  const idx = op.indexOf(' ');
  if (idx > 0 && ['GET', 'POST', 'PUT', 'PATCH', 'DELETE', 'HEAD', 'OPTIONS'].includes(op.slice(0, idx))) {
    return { method: op.slice(0, idx), path: op.slice(idx + 1) };
  }
  return { path: op };
}

const TRACEQL_RESOURCE_ATTRS = [
  'resource.service.name',
  'resource.service.version',
  'resource.host.name',
  'resource.deployment.environment',
];

const TRACEQL_SPAN_ATTRS = [
  'span.status_code',
  'span.http.method',
  'span.http.route',
  'span.http.status_code',
  'span.http.url',
  'span.reason',
  'span.route_id',
  'span.upstream_id',
  'span.upstream.addr',
  'span.protocol',
  'span.plugin.id',
  'span.client.ip',
  'span.bytes_rx',
  'span.bytes_tx',
];

const TRACEQL_INTRINSICS = [
  { value: 'status = error', badge: 'intrinsic' },
  { value: 'status = ok', badge: 'intrinsic' },
  { value: 'duration > 10ms', badge: 'intrinsic' },
  { value: 'duration > 100ms', badge: 'intrinsic' },
  { value: 'name=~"', badge: 'intrinsic' },
  { value: 'kind = server', badge: 'intrinsic' },
  { value: 'kind = client', badge: 'intrinsic' },
  { value: 'rootServiceName="', badge: 'intrinsic' },
  { value: 'rootName="', badge: 'intrinsic' },
  { value: 'traceDuration > 50ms', badge: 'intrinsic' },
  { value: '&& ', badge: 'op' },
  { value: '|| ', badge: 'op' },
];

const JAEGER_KEYS = [
  'service=',
  'operation=',
  'status_code=',
  'reason=',
  'http.method=',
  'route_id=',
  'upstream_id=',
  'error=true',
];

const COMMON_TRACE_VALUES: Record<string, string[]> = {
  'resource.service.name': ['velda-edge'],
  service: ['velda-edge'],
  status: ['error', 'ok', 'unset'],
  kind: ['server', 'client', 'internal', 'producer', 'consumer'],
  'span.http.method': ['GET', 'POST', 'PUT', 'PATCH', 'DELETE'],
  'span.protocol': ['http', 'http1', 'http2', 'http3', 'grpc'],
  'span.reason': [
    'ok',
    'rate_limited',
    'upstream_error',
    'upstream_timeout',
    'route_not_found',
    'auth_failed',
  ],
};

function extractTraceToken(text: string, cursor: number): {
  token: string;
  start: number;
  end: number;
  valueKey: string | null;
} {
  const safeCursor = Math.max(0, Math.min(cursor, text.length));
  const left = text.slice(0, safeCursor);

  const valMatch = left.match(/([a-zA-Z0-9_.-]+)\s*(?:=|!=|=~|!~)\s*"?([a-zA-Z0-9_./:-]*)$/);
  if (valMatch) {
    const val = valMatch[2];
    return { token: val, start: safeCursor - val.length, end: safeCursor, valueKey: valMatch[1] };
  }

  const m = left.match(/[a-zA-Z_.&|][a-zA-Z0-9_.-]*$/);
  const start = m ? safeCursor - m[0].length : safeCursor;
  return { token: m ? m[0] : '', start, end: safeCursor, valueKey: null };
}

export function TracingPage() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const [searchParams, setSearchParams] = useSearchParams();

  const [conns, setConns] = useState<ObsConnection[]>([]);
  const [connId, setConnId] = useState('');
  const [query, setQuery] = useState(TEMPO_PRESETS[0].q);
  const activeConn = useMemo(() => conns.find((c) => c.id === connId), [conns, connId]);
  const provider = activeConn?.provider ?? 'tempo';
  const presets = provider === 'jaeger' ? JAEGER_PRESETS : TEMPO_PRESETS;
  const [rangeMins, setRangeMins] = useState(60);
  const [limit, setLimit] = useState(50);
  const [minDuration, setMinDuration] = useState('');
  const [traces, setTraces] = useState<TempoSearchTrace[]>([]);
  const [sort, setSort] = useState<SortState | null>(null);
  const [loading, setLoading] = useState(false);

  // Waterfall drawer state
  const [activeTraceId, setActiveTraceId] = useState<string | null>(null);
  const [traceSpans, setTraceSpans] = useState<ParsedSpan[]>([]);
  const [traceLoading, setTraceLoading] = useState(false);
  const [selectedSpanId, setSelectedSpanId] = useState<string | null>(null);
  const [spanSearch, setSpanSearch] = useState('');
  const [acOpen, setAcOpen] = useState(false);
  const [acIdx, setAcIdx] = useState(0);
  const [cursorPos, setCursorPos] = useState(0);
  const queryBoxRef = useRef<HTMLDivElement>(null);
  const queryInputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    const onDocDown = (e: MouseEvent) => {
      if (queryBoxRef.current && !queryBoxRef.current.contains(e.target as Node)) {
        setAcOpen(false);
      }
    };
    window.addEventListener('mousedown', onDocDown);
    return () => window.removeEventListener('mousedown', onDocDown);
  }, []);

  const observedTraceData = useMemo(() => {
    const services = new Set<string>(['velda-edge']);
    const operations = new Set<string>();
    const spanAttrs = new Set<string>(TRACEQL_SPAN_ATTRS);
    const valuesByKey = new Map<string, Set<string>>();
    const addVal = (k: string, v: string) => {
      if (!v) return;
      let s = valuesByKey.get(k);
      if (!s) {
        s = new Set();
        valuesByKey.set(k, s);
      }
      if (s.size < 20) s.add(v);
    };
    for (const tr of traces) {
      if (tr.rootServiceName) {
        services.add(tr.rootServiceName);
        addVal('resource.service.name', tr.rootServiceName);
        addVal('service', tr.rootServiceName);
        addVal('rootServiceName', tr.rootServiceName);
      }
      if (tr.rootTraceName) {
        operations.add(tr.rootTraceName);
        addVal('name', tr.rootTraceName);
        addVal('operation', tr.rootTraceName);
        addVal('rootName', tr.rootTraceName);
      }
    }
    for (const sp of traceSpans) {
      if (sp.name) {
        operations.add(sp.name);
        addVal('name', sp.name);
      }
      for (const [k, v] of Object.entries(sp.attributes)) {
        spanAttrs.add(`span.${k}`);
        addVal(`span.${k}`, v);
        addVal(k, v);
      }
    }
    return { services, operations, spanAttrs: Array.from(spanAttrs), valuesByKey };
  }, [traces, traceSpans]);

  const tokenSpan = useMemo(() => extractTraceToken(query, cursorPos), [query, cursorPos]);

  const suggestions = useMemo(() => {
    const needle = tokenSpan.token.toLowerCase();

    if (tokenSpan.valueKey) {
      const merged = new Set<string>([
        ...(observedTraceData.valuesByKey.get(tokenSpan.valueKey) ?? []),
        ...(COMMON_TRACE_VALUES[tokenSpan.valueKey] ?? []),
      ]);
      return Array.from(merged)
        .filter((v) => !needle || v.toLowerCase().includes(needle))
        .slice(0, 12)
        .map((v) => ({
          value: v,
          badge: 'value',
          badgeClass: 'text-emerald-600 dark:text-[#73BF69]',
        }));
    }

    if (provider === 'jaeger') {
      return JAEGER_KEYS.filter((k) => !needle || k.toLowerCase().includes(needle))
        .slice(0, 12)
        .map((k) => ({
          value: k,
          badge: 'filter',
          badgeClass: 'text-[#3871DC] dark:text-[#73A7FF]',
        }));
    }

    const resItems = TRACEQL_RESOURCE_ATTRS.filter(
      (a) => !needle || a.toLowerCase().includes(needle),
    ).map((a) => ({
      value: `${a}="`,
      badge: 'resource',
      badgeClass: 'text-purple-600 dark:text-[#CA95E5]',
    }));
    const spanItems = observedTraceData.spanAttrs
      .filter((a) => !needle || a.toLowerCase().includes(needle))
      .map((a) => ({
        value: `${a}=`,
        badge: 'span',
        badgeClass: 'text-amber-600 dark:text-[#FF9830]',
      }));
    const intrinsicItems = TRACEQL_INTRINSICS.filter(
      (i) => !needle || i.value.toLowerCase().includes(needle),
    ).map((i) => ({
      value: i.value,
      badge: i.badge,
      badgeClass: 'text-[#3871DC] dark:text-[#73A7FF]',
    }));

    return [...resItems, ...spanItems, ...intrinsicItems].slice(0, 12);
  }, [observedTraceData, provider, tokenSpan.token, tokenSpan.valueKey]);

  const applySuggestion = (suggestionValue: string) => {
    const before = query.slice(0, tokenSpan.start);
    const after = query.slice(tokenSpan.end);
    const nextQuery = `${before}${suggestionValue}${after}`;
    const nextCursor = before.length + suggestionValue.length;
    setQuery(nextQuery);
    setCursorPos(nextCursor);
    setAcIdx(0);
    setAcOpen(suggestionValue.endsWith('="') || suggestionValue.endsWith('='));
    requestAnimationFrame(() => {
      const inp = queryInputRef.current;
      if (inp) {
        inp.focus();
        inp.setSelectionRange(nextCursor, nextCursor);
      }
    });
  };

  useEffect(() => {
    apiRequest<ListResponse<ObsConnection>>('/api/v1/obs/connections?signal=traces')
      .then((res) => {
        const list = res.items ?? [];
        setConns(list);
        if (list.length > 0) {
          const def = list.find((c) => c.is_default) ?? list[0];
          setConnId(def.id);
          if (def.provider === 'jaeger') setQuery(JAEGER_PRESETS[0].q);
        }
      })
      .catch(() => {});
  }, []);

  const searchTraces = useCallback(
    async (overrideQ?: string) => {
      if (!connId) return;
      const q = (overrideQ ?? query).trim();
      setLoading(true);
      try {
        const end = Math.floor(Date.now() / 1000);
        const start = end - rangeMins * 60;
        const res = await apiRequest<{ traces?: TempoSearchTrace[] }>('/api/v1/obs/traces/search', {
          method: 'POST',
          body: {
            connection_id: connId,
            q,
            limit,
            start: String(start),
            end: String(end),
            min_duration: minDuration,
          },
        });
        setTraces(res.traces ?? []);
      } catch (err) {
        toast.error(err instanceof Error ? err.message : 'Tempo trace search failed');
      } finally {
        setLoading(false);
      }
    },
    [connId, query, rangeMins, limit, minDuration],
  );

  const openTrace = useCallback(
    async (traceId: string) => {
      if (!connId || !traceId) return;
      setActiveTraceId(traceId);
      setTraceSpans([]);
      setSelectedSpanId(null);
      setSpanSearch('');
      setTraceLoading(true);
      try {
        const raw = await apiRequest<{ batches?: OtlpBatch[]; resourceSpans?: OtlpBatch[] }>(
          `/api/v1/obs/traces/${encodeURIComponent(traceId)}?connection_id=${encodeURIComponent(connId)}`,
        );
        const parsed = parseTempoTrace(raw);
        setTraceSpans(parsed);
        if (parsed.length > 0) setSelectedSpanId(parsed[0].spanId);
      } catch (err) {
        toast.error(err instanceof Error ? err.message : 'Failed to load trace spans');
      } finally {
        setTraceLoading(false);
      }
    },
    [connId],
  );

  useEffect(() => {
    if (connId) void searchTraces();
  }, [connId, rangeMins, limit, minDuration]);

  // Auto-open trace when navigated from Logs Explorer (?traceId=...)
  useEffect(() => {
    const tid = searchParams.get('traceId');
    if (tid && connId) {
      void openTrace(tid);
      searchParams.delete('traceId');
      setSearchParams(searchParams, { replace: true });
    }
  }, [connId, searchParams, openTrace, setSearchParams]);

  const stats = useMemo(() => {
    const durs = traces
      .map((t) => t.durationMs ?? 0)
      .filter((d) => Number.isFinite(d))
      .sort((a, b) => a - b);
    if (durs.length === 0) return { avg: 0, p95: 0, max: 0 };
    const avg = durs.reduce((a, b) => a + b, 0) / durs.length;
    const p95 = durs[Math.min(durs.length - 1, Math.floor(durs.length * 0.95))];
    const max = durs[durs.length - 1];
    return { avg, p95, max };
  }, [traces]);

  const maxTraceMs = Math.max(1, stats.max);

  const sortedTraces = useMemo(
    () =>
      sortRows(traces, sort, {
        id: (t) => t.traceID,
        service: (t) => `${t.rootServiceName ?? ''} ${t.rootTraceName ?? ''}`,
        start: (t) => Number(t.startTimeUnixNano ?? 0),
        duration: (t) => t.durationMs ?? 0,
      }),
    [traces, sort],
  );

  const waterfallMeta = useMemo(() => {
    if (traceSpans.length === 0) return null;
    const minNs = Math.min(...traceSpans.map((s) => s.startNs));
    const maxNs = Math.max(...traceSpans.map((s) => s.endNs));
    const totalUs = Math.max(1, (maxNs - minNs) / 1000);
    const services = Array.from(new Set(traceSpans.map((s) => s.service)));
    const svcColor = new Map(services.map((s, i) => [s, SERVICE_COLORS[i % SERVICE_COLORS.length]]));
    return { minNs, maxNs, totalUs, services, svcColor };
  }, [traceSpans]);

  const handleSelectConn = (nextId: string) => {
    const nextConn = conns.find((c) => c.id === nextId);
    const nextProvider = nextConn?.provider ?? 'tempo';
    setConnId(nextId);
    if (nextProvider !== provider) {
      setQuery(nextProvider === 'jaeger' ? JAEGER_PRESETS[0].q : TEMPO_PRESETS[0].q);
    }
  };

  return (
    <div className="space-y-4">
      <PageHeader
        title={t('pages.tracing.title')}
        subtitle={t('pages.tracing.subtitle')}
        actions={
          <div className="flex flex-wrap items-center gap-2">
            <Select className="w-48" value={connId} onChange={(e) => handleSelectConn(e.target.value)}>
              <option value="">Select Tracing Source…</option>
              {conns.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
            </Select>
            <Select className="w-32" value={minDuration} onChange={(e) => setMinDuration(e.target.value)}>
              <option value="">Min: Any</option>
              <option value="5ms">Min: 5ms</option>
              <option value="10ms">Min: 10ms</option>
              <option value="25ms">Min: 25ms</option>
              <option value="100ms">Min: 100ms</option>
            </Select>
            <Select className="w-28" value={String(limit)} onChange={(e) => setLimit(Number(e.target.value))}>
              <option value="20">Limit 20</option>
              <option value="50">Limit 50</option>
              <option value="100">Limit 100</option>
            </Select>
            <Button variant="primary" onClick={() => void searchTraces()} disabled={loading}>
              <Search className="w-3.5 h-3.5" /> {loading ? 'Searching…' : 'Search Traces'}
            </Button>
          </div>
        }
      />

      {/* TraceQL Query Bar */}
      <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] p-3.5 space-y-3">
        <div className="flex flex-wrap items-center gap-2">
          <div ref={queryBoxRef} className="relative flex-1 min-w-[260px] flex items-center gap-2">
            <span className="rounded bg-[#B877D9]/15 text-purple-700 dark:text-[#CA95E5] px-2 py-1.5 text-[11px] font-semibold mono shrink-0">
              {provider === 'jaeger' ? 'Jaeger' : 'TraceQL'}
            </span>
            <div className="relative flex-1">
              <input
                ref={queryInputRef}
                type="text"
                className="w-full rounded border border-[#DCE1E7] bg-white px-2.5 py-1.5 text-[13px] mono text-[#24292E] placeholder:text-slate-400 focus:border-[var(--velda-accent)] focus:outline-none focus:ring-2 focus:ring-[var(--velda-accent-ring)] dark:border-[#2C3235] dark:bg-[#111217] dark:text-[#CCCCDC] dark:placeholder:text-[#6E7687] dark:focus:border-[var(--velda-accent-dark)]"
                value={query}
                onChange={(e) => {
                  const val = e.target.value;
                  const pos = e.target.selectionStart ?? val.length;
                  setQuery(val);
                  setCursorPos(pos);
                  setAcIdx(0);
                  setAcOpen(true);
                }}
                onClick={(e) => {
                  const pos = e.currentTarget.selectionStart ?? query.length;
                  setCursorPos(pos);
                  setAcOpen(true);
                }}
                onKeyDown={(e) => {
                  if (acOpen && suggestions.length > 0) {
                    if (e.key === 'ArrowDown') {
                      e.preventDefault();
                      setAcIdx((i) => (i + 1) % suggestions.length);
                      return;
                    }
                    if (e.key === 'ArrowUp') {
                      e.preventDefault();
                      setAcIdx((i) => (i - 1 + suggestions.length) % suggestions.length);
                      return;
                    }
                    if (e.key === 'Tab' || (e.key === 'Enter' && !e.ctrlKey && !e.metaKey)) {
                      e.preventDefault();
                      applySuggestion(suggestions[Math.min(acIdx, suggestions.length - 1)].value);
                      return;
                    }
                    if (e.key === 'Escape') {
                      e.preventDefault();
                      setAcOpen(false);
                      return;
                    }
                  }
                  if (e.key === ' ' && e.ctrlKey) {
                    e.preventDefault();
                    setCursorPos(e.currentTarget.selectionStart ?? query.length);
                    setAcIdx(0);
                    setAcOpen(true);
                    return;
                  }
                  if (e.key === 'Enter') {
                    setAcOpen(false);
                    void searchTraces();
                  }
                }}
                placeholder={
                  provider === 'jaeger'
                    ? 'service=velda-edge operation=upstream.proxy'
                    : '{ resource.service.name="velda-edge" }'
                }
              />

              {acOpen && suggestions.length > 0 && (
                <div className="absolute left-0 right-0 top-full mt-1 z-40 max-h-64 overflow-y-auto rounded-lg border border-[#DCE1E7] dark:border-[#30363D] bg-white dark:bg-[#181B1F] p-1 shadow-xl shadow-black/15 dark:shadow-black/60">
                  {suggestions.map((s, idx) => (
                    <button
                      key={`${s.value}-${idx}`}
                      type="button"
                      onMouseEnter={() => setAcIdx(idx)}
                      onMouseDown={(e) => {
                        e.preventDefault();
                        applySuggestion(s.value);
                      }}
                      className={`w-full flex items-center justify-between gap-3 rounded-md px-2.5 py-1.5 text-left text-[12px] mono transition-colors cursor-pointer ${
                        idx === acIdx
                          ? 'bg-[var(--velda-accent-soft)] text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]'
                          : 'text-[#24292E] dark:text-[#D8DEE9] hover:bg-slate-100 dark:hover:bg-[#22252B]'
                      }`}
                    >
                      <span className="truncate">{s.value}</span>
                      <span className={`text-[10.5px] shrink-0 ${s.badgeClass}`}>{s.badge}</span>
                    </button>
                  ))}
                </div>
              )}
            </div>
          </div>

          <div className="inline-flex items-center rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#111217] p-0.5">
            {RANGES.map((r) => (
              <button
                key={r.mins}
                type="button"
                onClick={() => setRangeMins(r.mins)}
                className={`px-2 py-1 rounded text-xs font-medium transition-colors cursor-pointer ${
                  rangeMins === r.mins
                    ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white shadow-xs'
                    : 'text-slate-600 hover:text-slate-900 dark:text-[#8E95A5] dark:hover:text-[#F0F2F5]'
                }`}
              >
                {r.label}
              </button>
            ))}
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-1.5 pt-1 border-t border-slate-100 dark:border-[#242830]">
          <span className="text-[11px] text-slate-400 dark:text-[#6E7687] mr-0.5 flex items-center gap-1">
            <Sparkles className="w-3 h-3" /> Presets:
          </span>
          {presets.map((p) => (
            <button
              key={p.label}
              type="button"
              onClick={() => {
                setQuery(p.q);
                void searchTraces(p.q);
              }}
              className={`px-2 py-0.5 rounded text-[11px] font-medium border transition-colors cursor-pointer ${
                query.trim() === p.q
                  ? 'border-[var(--velda-accent)] dark:border-[var(--velda-accent-dark)] bg-[var(--velda-accent-soft)] text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]'
                  : 'border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] text-slate-600 dark:text-[#A5AEBE] hover:border-[var(--velda-accent)] dark:hover:border-[var(--velda-accent-dark)]'
              }`}
            >
              {p.label}
            </button>
          ))}
        </div>
      </div>

      {/* KPI Strip */}
      <div className="grid grid-cols-2 lg:grid-cols-4 gap-3">
        <StatCard label="Traces Matched" value={traces.length} sub={`last ${rangeMins}m`} tone="blue" />
        <StatCard label="Avg Duration" value={`${stats.avg.toFixed(1)}ms`} sub="mean latency" tone="green" />
        <StatCard label="P95 Duration" value={`${stats.p95.toFixed(1)}ms`} sub="95th percentile" tone="amber" />
        <StatCard label="Max Duration" value={`${stats.max}ms`} sub="slowest trace" tone="red" />
      </div>

      {/* Traces Table */}
      <Panel
        title="Trace Results"
        subtitle="Click any trace row to inspect its full OTLP span waterfall and attributes"
      >
        {traces.length === 0 ? (
          <EmptyState
            icon={<GitBranch className="w-5 h-5" />}
            title="No traces found"
            description="Adjust your TraceQL filter, min duration, or expand the time window."
          />
        ) : (
          <Table
            sort={sort}
            onSort={setSort}
            headers={[
              { label: 'Trace ID', sortKey: 'id' },
              { label: 'Service & Operation', sortKey: 'service' },
              'Spans',
              { label: 'Start Time', sortKey: 'start' },
              { label: 'Duration', sortKey: 'duration' },
            ]}
          >
            {sortedTraces.map((t) => {
              const { method, path } = splitMethodOp(t.rootTraceName);
              const startMs = t.startTimeUnixNano ? Number(BigInt(t.startTimeUnixNano) / 1_000_000n) : 0;
              const dur = t.durationMs ?? 0;
              const pct = Math.max(4, Math.min(100, (dur / maxTraceMs) * 100));
              const durTone = dur >= 15 ? 'bg-[#F2495C]' : dur >= 6 ? 'bg-[#FF9830]' : 'bg-[#73BF69]';
              const spanCount =
                t.spanSet?.matched ??
                t.spanSet?.spans?.length ??
                t.spanSets?.reduce((acc, s) => acc + (s.matched ?? s.spans?.length ?? 0), 0) ??
                0;
              return (
                <tr
                  key={t.traceID}
                  onClick={() => void openTrace(t.traceID)}
                  className="hover:bg-slate-50 dark:hover:bg-[#22252B]/70 cursor-pointer"
                >
                  <td className="py-2.5 px-3 mono text-[12px] text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)] font-medium">
                    {t.traceID.slice(0, 16)}…
                  </td>
                  <td className="py-2.5 px-3">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <Badge tone="neutral">{t.rootServiceName ?? 'unknown'}</Badge>
                      {method && (
                        <Badge tone={method === 'POST' ? 'green' : method === 'DELETE' ? 'red' : 'blue'}>
                          {method}
                        </Badge>
                      )}
                      <span className="mono text-[12px] font-medium text-[#24292E] dark:text-[#F0F2F5]">
                        {path}
                      </span>
                    </div>
                  </td>
                  <td className="py-2.5 px-3">
                    <Badge tone="blue">
                      <Layers className="w-3 h-3" /> {spanCount || '—'}
                    </Badge>
                  </td>
                  <td className="py-2.5 px-3 text-xs text-slate-500 dark:text-[#8E95A5] whitespace-nowrap">
                    {startMs ? formatRelativeTime(new Date(startMs).toISOString()) : '—'}
                  </td>
                  <td className="py-2.5 px-3 w-48">
                    <div className="flex items-center gap-2">
                      <div className="flex-1 h-2 rounded-full bg-slate-100 dark:bg-[#22252B] overflow-hidden">
                        <div style={{ width: `${pct}%` }} className={`h-full rounded-full ${durTone}`} />
                      </div>
                      <span className="mono text-[12px] font-semibold text-[#24292E] dark:text-[#F0F2F5] w-14 text-right shrink-0">
                        {t.durationMs !== undefined ? `${t.durationMs}ms` : '<1ms'}
                      </span>
                    </div>
                  </td>
                </tr>
              );
            })}
          </Table>
        )}
      </Panel>

      {/* Interactive Span Waterfall Drawer */}
      <Drawer
        open={Boolean(activeTraceId)}
        onClose={() => setActiveTraceId(null)}
        title={activeTraceId ? `Trace ${activeTraceId.slice(0, 16)}…` : 'Trace Waterfall'}
        subtitle={
          waterfallMeta
            ? `${traceSpans.length} spans · ${waterfallMeta.services.length} service(s) · total ${formatDurationUs(waterfallMeta.totalUs)}`
            : activeTraceId ?? ''
        }
        width="max-w-4xl"
        footer={
          activeTraceId && (
            <div className="flex flex-wrap items-center justify-between gap-2 w-full">
              <div className="flex items-center gap-2">
                <Button
                  size="sm"
                  variant="secondary"
                  onClick={async () => {
                    if (await copyToClipboard(activeTraceId)) toast.success('Trace ID copied');
                  }}
                >
                  <Copy className="w-3.5 h-3.5" /> Copy Trace ID
                </Button>
                <Button
                  size="sm"
                  variant="primary"
                  onClick={() => {
                    const q = `{service_name="velda-edge"} |= "${activeTraceId}"`;
                    setActiveTraceId(null);
                    navigate(`/obs/logs?q=${encodeURIComponent(q)}`);
                  }}
                >
                  <FileText className="w-3.5 h-3.5" /> View Correlated Logs in Loki
                </Button>
              </div>
              <Button onClick={() => setActiveTraceId(null)}>Close</Button>
            </div>
          )
        }
      >
        {traceLoading ? (
          <div className="py-12 text-center text-xs text-slate-500 dark:text-[#8E95A5]">
            Fetching full OTLP span tree from Tempo…
          </div>
        ) : !waterfallMeta || traceSpans.length === 0 ? (
          <EmptyState
            title="No spans returned"
            description="Tempo may still be flushing this trace or the trace ID has expired."
          />
        ) : (
          <div className="space-y-4">
            {/* Service Legend + Span Search */}
            <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
              <div className="flex flex-wrap items-center gap-2">
                {waterfallMeta.services.map((svc) => (
                  <span
                    key={svc}
                    className="inline-flex items-center gap-1.5 rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] px-2 py-0.5 mono text-[11px]"
                  >
                    <span
                      className="w-2.5 h-2.5 rounded-xs"
                      style={{ backgroundColor: waterfallMeta.svcColor.get(svc) }}
                    />
                    {svc}
                  </span>
                ))}
              </div>
              <div className="relative">
                <Search className="w-3.5 h-3.5 text-slate-400 absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
                <Input
                  className="w-56 pl-8 py-1 text-xs"
                  placeholder="Find span or attribute…"
                  value={spanSearch}
                  onChange={(e) => setSpanSearch(e.target.value)}
                />
              </div>
            </div>

            {/* Gantt Waterfall */}
            <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] overflow-hidden">
              {/* Timeline Ruler Header */}
              <div className="grid grid-cols-[minmax(220px,38%)_1fr] border-b border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] px-3 py-1.5 text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">
                <div>Service &amp; Span</div>
                <div className="flex justify-between mono font-normal">
                  <span>0ms</span>
                  <span>{formatDurationUs(waterfallMeta.totalUs * 0.25)}</span>
                  <span>{formatDurationUs(waterfallMeta.totalUs * 0.5)}</span>
                  <span>{formatDurationUs(waterfallMeta.totalUs * 0.75)}</span>
                  <span>{formatDurationUs(waterfallMeta.totalUs)}</span>
                </div>
              </div>

              <div className="divide-y divide-slate-200/70 dark:divide-[#242830] bg-white dark:bg-[#111217]">
                {traceSpans.map((sp) => {
                  const isSelected = selectedSpanId === sp.spanId;
                  const needle = spanSearch.trim().toLowerCase();
                  const isMatch =
                    needle !== '' &&
                    (sp.name.toLowerCase().includes(needle) ||
                      sp.service.toLowerCase().includes(needle) ||
                      Object.entries(sp.attributes).some(
                        ([k, v]) => k.toLowerCase().includes(needle) || v.toLowerCase().includes(needle),
                      ));
                  const dimmed = needle !== '' && !isMatch;
                  const offsetUs = (sp.startNs - waterfallMeta.minNs) / 1000;
                  const leftPct = Math.max(0, Math.min(99, (offsetUs / waterfallMeta.totalUs) * 100));
                  const widthPct = Math.max(1.2, Math.min(100 - leftPct, (sp.durationUs / waterfallMeta.totalUs) * 100));
                  const color = sp.isError ? '#F2495C' : waterfallMeta.svcColor.get(sp.service) || '#5794F2';

                  return (
                    <div key={sp.spanId} className={dimmed ? 'opacity-35' : ''}>
                      <div
                        onClick={() => setSelectedSpanId(isSelected ? null : sp.spanId)}
                        className={`grid grid-cols-[minmax(220px,38%)_1fr] items-center px-3 py-2 cursor-pointer transition-colors hover:bg-slate-50 dark:hover:bg-[#1B1F27] ${
                          isMatch
                            ? 'bg-amber-500/12'
                            : isSelected
                              ? 'bg-[var(--velda-accent-soft)]'
                              : ''
                        }`}
                      >
                        <div
                          className="flex items-center gap-1.5 min-w-0 pr-3"
                          style={{ paddingLeft: `${sp.depth * 16}px` }}
                        >
                          <span className="text-slate-400 shrink-0">
                            {isSelected ? <ChevronDown className="w-3.5 h-3.5" /> : <ChevronRight className="w-3.5 h-3.5" />}
                          </span>
                          <span className="w-1.5 h-4 rounded-full shrink-0" style={{ backgroundColor: color }} />
                          <div className="min-w-0">
                            <div className="text-[12px] font-medium text-[#24292E] dark:text-[#F0F2F5] truncate mono">
                              {sp.name}
                            </div>
                            <div className="text-[10.5px] text-slate-500 dark:text-[#8E95A5] truncate">
                              {sp.service} · {sp.kind}
                            </div>
                          </div>
                        </div>

                        <div className="relative h-6 flex items-center">
                          {/* Faint quarter gridlines */}
                          {[25, 50, 75].map((p) => (
                            <span
                              key={p}
                              style={{ left: `${p}%` }}
                              className="absolute top-0 bottom-0 w-px bg-slate-200/70 dark:bg-[#242830]"
                            />
                          ))}
                          <div
                            style={{ left: `${leftPct}%`, width: `${widthPct}%`, backgroundColor: color }}
                            className="absolute h-3.5 rounded-[3px] shadow-xs"
                          />
                          <span
                            style={{
                              left: leftPct + widthPct > 78 ? undefined : `${Math.min(82, leftPct + widthPct + 1)}%`,
                              right: leftPct + widthPct > 78 ? `${Math.min(82, 100 - leftPct + 1)}%` : undefined,
                            }}
                            className="absolute text-[10.5px] mono font-medium text-slate-600 dark:text-[#CCCCDC] whitespace-nowrap"
                          >
                            {formatDurationUs(sp.durationUs)}
                          </span>
                        </div>
                      </div>

                      {isSelected && (
                        <div className="bg-slate-50/80 dark:bg-[#141619] border-t border-slate-200/70 dark:border-[#242830] px-4 py-3 space-y-3 text-xs">
                          <div className="flex flex-wrap gap-x-5 gap-y-1 mono text-[11px] text-slate-500 dark:text-[#8E95A5]">
                            <span>
                              span_id=<strong className="text-[#24292E] dark:text-[#F0F2F5]">{sp.spanId}</strong>
                            </span>
                            {sp.parentSpanId && (
                              <span>
                                parent=<strong className="text-[#24292E] dark:text-[#F0F2F5]">{sp.parentSpanId}</strong>
                              </span>
                            )}
                            <span>
                              offset=<strong className="text-[#24292E] dark:text-[#F0F2F5]">+{formatDurationUs(offsetUs)}</strong>
                            </span>
                            <span>
                              duration=<strong className="text-[#24292E] dark:text-[#F0F2F5]">{formatDurationUs(sp.durationUs)}</strong>
                            </span>
                            {sp.scope && (
                              <span>
                                scope=<strong className="text-[#24292E] dark:text-[#F0F2F5]">{sp.scope}</strong>
                              </span>
                            )}
                          </div>

                          <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
                            <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#111217] p-2.5 space-y-1">
                              <div className="text-[10.5px] font-semibold uppercase tracking-wider text-slate-400 dark:text-[#6E7687]">
                                Span Attributes
                              </div>
                              {Object.keys(sp.attributes).length === 0 ? (
                                <div className="text-[11px] text-slate-400">No attributes</div>
                              ) : (
                                Object.entries(sp.attributes).map(([k, v]) => (
                                  <div key={k} className="flex justify-between gap-2 mono text-[11px]">
                                    <span className="text-slate-500 dark:text-[#8E95A5]">{k}</span>
                                    <span className="text-[#24292E] dark:text-[#F0F2F5] truncate">{v}</span>
                                  </div>
                                ))
                              )}
                            </div>

                            <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#111217] p-2.5 space-y-1">
                              <div className="text-[10.5px] font-semibold uppercase tracking-wider text-slate-400 dark:text-[#6E7687]">
                                Resource Tags
                              </div>
                              {Object.entries(sp.resourceAttrs).map(([k, v]) => (
                                <div key={k} className="flex justify-between gap-2 mono text-[11px]">
                                  <span className="text-slate-500 dark:text-[#8E95A5]">{k}</span>
                                  <span className="text-[#24292E] dark:text-[#F0F2F5] truncate">{v}</span>
                                </div>
                              ))}
                            </div>
                          </div>
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            </div>
          </div>
        )}
      </Drawer>
    </div>
  );
}
