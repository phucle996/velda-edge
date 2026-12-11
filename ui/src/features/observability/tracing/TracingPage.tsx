import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useNavigate, useSearchParams } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import {
  ChevronDown,
  ChevronRight,
  Copy,
  Download,
  FileText,
  Flame,
  GitBranch,
  Layers,
  PlusCircle,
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
import {
  TimeRangePicker,
  resolveTimeBoundsMs,
  type TimeWindow,
} from '../shared/TimeRangePicker';
import { QueryHistoryPopover, useQueryHistory } from '../shared/QueryHistoryPopover';
import { downloadTextFile } from '../shared/export';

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
  selfDurationUs: number;
  childCount: number;
  isError: boolean;
  attributes: Record<string, string>;
  resourceAttrs: Record<string, string>;
  depth: number;
}

const SERVICE_COLORS = ['#5794F2', '#73BF69', '#FF9830', '#B877D9', '#56D4E8', '#F2495C'];

function computeSelfDurationUs(
  span: { startNs: number; endNs: number },
  children: { startNs: number; endNs: number }[],
): number {
  const totalNs = Math.max(0, span.endNs - span.startNs);
  if (children.length === 0 || totalNs === 0) return totalNs / 1000;
  const intervals = children
    .map((c) => [Math.max(span.startNs, c.startNs), Math.min(span.endNs, c.endNs)] as [number, number])
    .filter(([s, e]) => e > s)
    .sort((a, b) => a[0] - b[0]);
  let covered = 0;
  let curS = -1;
  let curE = -1;
  for (const [s, e] of intervals) {
    if (curS < 0) {
      curS = s;
      curE = e;
    } else if (s <= curE) {
      curE = Math.max(curE, e);
    } else {
      covered += curE - curS;
      curS = s;
      curE = e;
    }
  }
  if (curS >= 0) covered += curE - curS;
  return Math.max(0, totalNs - covered) / 1000;
}

function computeCriticalPathIds(spans: ParsedSpan[]): Set<string> {
  const crit = new Set<string>();
  if (spans.length === 0) return crit;
  const byParent = new Map<string, ParsedSpan[]>();
  const byId = new Map(spans.map((s) => [s.spanId, s]));
  const roots: ParsedSpan[] = [];
  for (const s of spans) {
    if (s.parentSpanId && byId.has(s.parentSpanId)) {
      const list = byParent.get(s.parentSpanId) ?? [];
      list.push(s);
      byParent.set(s.parentSpanId, list);
    } else {
      roots.push(s);
    }
  }
  const walk = (node: ParsedSpan) => {
    crit.add(node.spanId);
    const kids = byParent.get(node.spanId) ?? [];
    if (kids.length === 0) return;
    // Latest-finishing child defines the blocking critical path
    const sorted = [...kids].sort((a, b) => b.endNs - a.endNs);
    let cursorStart = node.endNs;
    for (const ch of sorted) {
      if (ch.endNs <= cursorStart && ch.startNs < cursorStart) {
        walk(ch);
        cursorStart = ch.startNs;
      }
    }
    if (crit.size === 1 && sorted[0]) walk(sorted[0]);
  };
  const mainRoot = [...roots].sort((a, b) => b.endNs - a.endNs)[0];
  if (mainRoot) walk(mainRoot);
  return crit;
}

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
  const flat: Omit<ParsedSpan, 'depth' | 'selfDurationUs' | 'childCount'>[] = [];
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
  const children = new Map<string, Omit<ParsedSpan, 'depth' | 'selfDurationUs' | 'childCount'>[]>();
  const roots: Omit<ParsedSpan, 'depth' | 'selfDurationUs' | 'childCount'>[] = [];

  for (const s of flat) {
    if (s.parentSpanId && byId.has(s.parentSpanId)) {
      const list = children.get(s.parentSpanId) ?? [];
      list.push(s);
      children.set(s.parentSpanId, list);
    } else {
      roots.push(s);
    }
  }

  const sortByStart = (arr: Omit<ParsedSpan, 'depth' | 'selfDurationUs' | 'childCount'>[]) =>
    arr.sort((a, b) => a.startNs - b.startNs);
  sortByStart(roots);
  for (const list of children.values()) sortByStart(list);

  const ordered: ParsedSpan[] = [];
  const walk = (node: Omit<ParsedSpan, 'depth' | 'selfDurationUs' | 'childCount'>, depth: number) => {
    const kids = children.get(node.spanId) ?? [];
    ordered.push({
      ...node,
      depth,
      childCount: kids.length,
      selfDurationUs: computeSelfDurationUs(node, kids),
    });
    for (const ch of kids) {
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
  const [timeWindow, setTimeWindow] = useState<TimeWindow>({ mode: 'relative', rangeMins: 60 });
  const [limit, setLimit] = useState(50);
  const [minDuration, setMinDuration] = useState('');
  const [maxDuration, setMaxDuration] = useState('');
  const [traces, setTraces] = useState<TempoSearchTrace[]>([]);
  const [sort, setSort] = useState<SortState | null>(null);
  const [loading, setLoading] = useState(false);
  const [hoverTrace, setHoverTrace] = useState<TempoSearchTrace | null>(null);
  const history = useQueryHistory('velda_obs_traces_history_v1');

  // Waterfall drawer state
  const [activeTraceId, setActiveTraceId] = useState<string | null>(null);
  const [traceSpans, setTraceSpans] = useState<ParsedSpan[]>([]);
  const [rawTracePayload, setRawTracePayload] = useState<unknown>(null);
  const [traceLoading, setTraceLoading] = useState(false);
  const [selectedSpanId, setSelectedSpanId] = useState<string | null>(null);
  const [spanSearch, setSpanSearch] = useState('');
  const [showCriticalPath, setShowCriticalPath] = useState(false);
  const [foldedSpans, setFoldedSpans] = useState<Record<string, boolean>>({});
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

  const openTrace = useCallback(
    async (traceId: string) => {
      if (!connId || !traceId) return;
      setActiveTraceId(traceId);
      setTraceSpans([]);
      setRawTracePayload(null);
      setSelectedSpanId(null);
      setSpanSearch('');
      setFoldedSpans({});
      setTraceLoading(true);
      try {
        const raw = await apiRequest<{ batches?: OtlpBatch[]; resourceSpans?: OtlpBatch[] }>(
          `/api/v1/obs/traces/${encodeURIComponent(traceId)}?connection_id=${encodeURIComponent(connId)}`,
        );
        setRawTracePayload(raw);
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

  const searchTraces = useCallback(
    async (overrideQ?: string, overrideWindow?: TimeWindow) => {
      if (!connId) return;
      const q = (overrideQ ?? query).trim();
      if (/^[0-9a-fA-F]{16,32}$/.test(q)) {
        void openTrace(q.toLowerCase());
        return;
      }
      const { startMs, endMs } = resolveTimeBoundsMs(overrideWindow ?? timeWindow);
      setLoading(true);
      try {
        const start = Math.floor(startMs / 1000);
        const end = Math.floor(endMs / 1000);
        const res = await apiRequest<{ traces?: TempoSearchTrace[] }>('/api/v1/obs/traces/search', {
          method: 'POST',
          body: {
            connection_id: connId,
            q,
            limit,
            start: String(start),
            end: String(end),
            min_duration: minDuration,
            max_duration: maxDuration,
          },
        });
        if (q) history.record(q);
        setTraces(res.traces ?? []);
      } catch (err) {
        toast.error(err instanceof Error ? err.message : 'Tempo trace search failed');
      } finally {
        setLoading(false);
      }
    },
    [connId, query, timeWindow, limit, minDuration, maxDuration, openTrace],
  );

  useEffect(() => {
    if (connId) void searchTraces();
  }, [connId, timeWindow, limit, minDuration, maxDuration]);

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
    const svcSelfUs = new Map<string, number>();
    let sumSelfUs = 0;
    for (const sp of traceSpans) {
      svcSelfUs.set(sp.service, (svcSelfUs.get(sp.service) ?? 0) + sp.selfDurationUs);
      sumSelfUs += sp.selfDurationUs;
    }
    const svcShare = services.map((svc) => ({
      service: svc,
      color: svcColor.get(svc) || '#5794F2',
      pct: sumSelfUs > 0 ? Math.round(((svcSelfUs.get(svc) ?? 0) / sumSelfUs) * 100) : 0,
      us: svcSelfUs.get(svc) ?? 0,
    }));
    const criticalIds = computeCriticalPathIds(traceSpans);
    return { minNs, maxNs, totalUs, services, svcColor, svcShare, criticalIds };
  }, [traceSpans]);

  const visibleSpans = useMemo(() => {
    const out: ParsedSpan[] = [];
    let hiddenDepth: number | null = null;
    for (const sp of traceSpans) {
      if (hiddenDepth !== null) {
        if (sp.depth > hiddenDepth) continue;
        hiddenDepth = null;
      }
      out.push(sp);
      if (foldedSpans[sp.spanId]) {
        hiddenDepth = sp.depth;
      }
    }
    return out;
  }, [traceSpans, foldedSpans]);

  const scatterPoints = useMemo(() => {
    const valid = traces
      .map((tr) => ({
        trace: tr,
        startMs: tr.startTimeUnixNano ? Number(BigInt(tr.startTimeUnixNano) / 1_000_000n) : 0,
        dur: tr.durationMs ?? 0,
      }))
      .filter((p) => p.startMs > 0);
    if (valid.length === 0) return null;
    const minT = Math.min(...valid.map((p) => p.startMs));
    const maxT = Math.max(...valid.map((p) => p.startMs));
    const maxD = Math.max(1, ...valid.map((p) => p.dur));
    return {
      points: valid,
      minT,
      maxT: maxT > minT ? maxT : minT + 1000,
      maxD,
    };
  }, [traces]);

  const filterByAttr = (scope: 'span' | 'resource', key: string, val: string) => {
    const nextQ =
      provider === 'jaeger'
        ? `${key}=${val}`
        : `{ ${scope}.${key}="${val.replace(/"/g, '\\"')}" }`;
    setActiveTraceId(null);
    setQuery(nextQ);
    void searchTraces(nextQ);
  };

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
            <Select className="w-44" value={connId} onChange={(e) => handleSelectConn(e.target.value)}>
              <option value="">Select Tracing Source…</option>
              {conns.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
            </Select>
            <Select className="w-28" value={minDuration} onChange={(e) => setMinDuration(e.target.value)}>
              <option value="">Min: Any</option>
              <option value="5ms">Min: 5ms</option>
              <option value="10ms">Min: 10ms</option>
              <option value="25ms">Min: 25ms</option>
              <option value="100ms">Min: 100ms</option>
              <option value="500ms">Min: 500ms</option>
            </Select>
            <Select className="w-28" value={maxDuration} onChange={(e) => setMaxDuration(e.target.value)}>
              <option value="">Max: Any</option>
              <option value="50ms">Max: 50ms</option>
              <option value="200ms">Max: 200ms</option>
              <option value="1s">Max: 1s</option>
              <option value="5s">Max: 5s</option>
            </Select>
            <Select className="w-26" value={String(limit)} onChange={(e) => setLimit(Number(e.target.value))}>
              <option value="20">Limit 20</option>
              <option value="50">Limit 50</option>
              <option value="100">Limit 100</option>
            </Select>
            <QueryHistoryPopover
              entries={history.entries}
              onSelect={(q) => {
                setQuery(q);
                void searchTraces(q);
              }}
              onToggleStar={history.toggleStar}
              onRemove={history.remove}
              onClear={history.clearUnstarred}
            />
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
                    ? 'service=velda-edge operation=upstream.proxy or paste Trace ID'
                    : '{ resource.service.name="velda-edge" } or paste 32-char Trace ID'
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

          <TimeRangePicker
            value={timeWindow}
            onChange={setTimeWindow}
            quickRanges={[15, 60, 360, 1440]}
          />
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
        <StatCard label="Traces Matched" value={traces.length} sub={`last ${timeWindow.rangeMins}m`} tone="blue" />
        <StatCard label="Avg Duration" value={`${stats.avg.toFixed(1)}ms`} sub="mean latency" tone="green" />
        <StatCard label="P95 Duration" value={`${stats.p95.toFixed(1)}ms`} sub="95th percentile" tone="amber" />
        <StatCard label="Max Duration" value={`${stats.max}ms`} sub="slowest trace" tone="red" />
      </div>

      {/* Interactive Latency Scatter Plot */}
      {scatterPoints && scatterPoints.points.length > 0 && (
        <Panel
          title="Latency Distribution (Scatter)"
          subtitle="Click any dot to inspect its full OTLP span waterfall"
          actions={
            hoverTrace ? (
              <span className="mono text-[11px] text-slate-500 dark:text-[#9DA5B4]">
                {hoverTrace.rootServiceName ?? 'svc'} · {hoverTrace.rootTraceName ?? hoverTrace.traceID.slice(0, 12)} ·{' '}
                <strong className="text-[#24292E] dark:text-[#F0F2F5]">{hoverTrace.durationMs ?? 0}ms</strong>
              </span>
            ) : (
              <span className="text-[11px] text-slate-400 dark:text-[#6E7687]">
                Hover or click outlier dots
              </span>
            )
          }
        >
          <div className="w-full overflow-hidden rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/70 dark:bg-[#111217]">
            <svg viewBox="0 0 900 132" className="block w-full h-32 select-none">
              {[0, 0.5, 1].map((f) => {
                const y = 14 + (1 - f) * 92;
                return (
                  <g key={f}>
                    <line
                      x1={52}
                      x2={884}
                      y1={y}
                      y2={y}
                      stroke="currentColor"
                      strokeOpacity={f === 0 ? 0.14 : 0.08}
                      strokeDasharray={f === 0 ? undefined : '3 3'}
                    />
                    <text
                      x={46}
                      y={y + 3}
                      textAnchor="end"
                      className="fill-slate-400 dark:fill-[#6E7687] text-[10px] mono"
                    >
                      {Math.round(scatterPoints.maxD * f)}ms
                    </text>
                  </g>
                );
              })}
              {scatterPoints.points.map((pt) => {
                const x =
                  52 +
                  ((pt.startMs - scatterPoints.minT) / (scatterPoints.maxT - scatterPoints.minT)) *
                    832;
                const y = 14 + (1 - pt.dur / scatterPoints.maxD) * 92;
                const fill =
                  pt.dur >= stats.p95 && stats.p95 > 0
                    ? '#F2495C'
                    : pt.dur >= stats.avg
                      ? '#FF9830'
                      : '#73BF69';
                const isHover = hoverTrace?.traceID === pt.trace.traceID;
                return (
                  <circle
                    key={pt.trace.traceID}
                    cx={x}
                    cy={y}
                    r={isHover ? 6 : 4}
                    fill={fill}
                    fillOpacity={isHover ? 1 : 0.8}
                    stroke={isHover ? '#FFFFFF' : 'none'}
                    strokeWidth={1.5}
                    className="cursor-pointer transition-all"
                    onMouseEnter={() => setHoverTrace(pt.trace)}
                    onMouseLeave={() => setHoverTrace(null)}
                    onClick={() => void openTrace(pt.trace.traceID)}
                  />
                );
              })}
              <text x={52} y={124} className="fill-slate-400 dark:fill-[#6E7687] text-[10px] mono">
                {new Date(scatterPoints.minT).toLocaleTimeString([], { hour12: false })}
              </text>
              <text
                x={884}
                y={124}
                textAnchor="end"
                className="fill-slate-400 dark:fill-[#6E7687] text-[10px] mono"
              >
                {new Date(scatterPoints.maxT).toLocaleTimeString([], { hour12: false })}
              </text>
            </svg>
          </div>
        </Panel>
      )}

      {/* Traces Table */}
      <Panel
        title="Trace Results"
        subtitle="Click any trace row to inspect its full OTLP span waterfall and attributes"
        actions={
          traces.length > 0 && (
            <Button
              size="sm"
              variant="ghost"
              onClick={() => {
                downloadTextFile(
                  `velda-traces-${Date.now()}.json`,
                  JSON.stringify(traces, null, 2),
                  'application/json;charset=utf-8',
                );
                toast.success('Exported trace list JSON');
              }}
            >
              <Download className="w-3 h-3" /> Export JSON
            </Button>
          )
        }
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
                {rawTracePayload !== null && (
                  <Button
                    size="sm"
                    variant="secondary"
                    onClick={() => {
                      downloadTextFile(
                        `trace-${activeTraceId.slice(0, 12)}.json`,
                        JSON.stringify(rawTracePayload, null, 2),
                        'application/json;charset=utf-8',
                      );
                      toast.success('Exported OTLP trace JSON');
                    }}
                  >
                    <Download className="w-3.5 h-3.5" /> Export OTLP JSON
                  </Button>
                )}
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
            {/* Service Time Breakdown Bar */}
            {waterfallMeta.svcShare.length > 0 && (
              <div className="space-y-1.5">
                <div className="flex h-2 w-full overflow-hidden rounded-full bg-slate-100 dark:bg-[#22252B]">
                  {waterfallMeta.svcShare.map((s) =>
                    s.pct > 0 ? (
                      <div
                        key={s.service}
                        style={{ width: `${s.pct}%`, backgroundColor: s.color }}
                        title={`${s.service}: ${formatDurationUs(s.us)} (${s.pct}%)`}
                      />
                    ) : null,
                  )}
                </div>
                <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                  <div className="flex flex-wrap items-center gap-2">
                    {waterfallMeta.svcShare.map((s) => (
                      <span
                        key={s.service}
                        className="inline-flex items-center gap-1.5 rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] px-2 py-0.5 mono text-[11px]"
                      >
                        <span
                          className="w-2.5 h-2.5 rounded-xs"
                          style={{ backgroundColor: s.color }}
                        />
                        <span>{s.service}</span>
                        <span className="text-slate-400 dark:text-[#6E7687]">{s.pct}%</span>
                      </span>
                    ))}
                  </div>
                  <div className="flex items-center gap-2">
                    <Button
                      size="sm"
                      variant={showCriticalPath ? 'amber' : 'secondary'}
                      onClick={() => setShowCriticalPath((v) => !v)}
                      title="Highlight blocking critical path spans"
                    >
                      <Flame className="w-3.5 h-3.5" /> Critical Path
                    </Button>
                    <div className="relative">
                      <Search className="w-3.5 h-3.5 text-slate-400 absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
                      <Input
                        className="w-52 pl-8 py-1 text-xs"
                        placeholder="Find span or attribute…"
                        value={spanSearch}
                        onChange={(e) => setSpanSearch(e.target.value)}
                      />
                    </div>
                  </div>
                </div>
              </div>
            )}

            {/* Gantt Waterfall */}
            <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] overflow-hidden">
              {/* Timeline Ruler Header */}
              <div className="grid grid-cols-[minmax(220px,38%)_1fr] border-b border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] px-3 py-1.5 text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">
                <div>Service &amp; Span</div>
                <div className="flex justify-between mono font-normal normal-case">
                  <span>0ms</span>
                  <span>{formatDurationUs(waterfallMeta.totalUs * 0.25)}</span>
                  <span>{formatDurationUs(waterfallMeta.totalUs * 0.5)}</span>
                  <span>{formatDurationUs(waterfallMeta.totalUs * 0.75)}</span>
                  <span>{formatDurationUs(waterfallMeta.totalUs)}</span>
                </div>
              </div>

              <div className="divide-y divide-slate-200/70 dark:divide-[#242830] bg-white dark:bg-[#111217]">
                {visibleSpans.map((sp) => {
                  const isSelected = selectedSpanId === sp.spanId;
                  const isFolded = Boolean(foldedSpans[sp.spanId]);
                  const isCritical = waterfallMeta.criticalIds.has(sp.spanId);
                  const needle = spanSearch.trim().toLowerCase();
                  const isMatch =
                    needle !== '' &&
                    (sp.name.toLowerCase().includes(needle) ||
                      sp.service.toLowerCase().includes(needle) ||
                      Object.entries(sp.attributes).some(
                        ([k, v]) => k.toLowerCase().includes(needle) || v.toLowerCase().includes(needle),
                      ));
                  const dimmed =
                    (needle !== '' && !isMatch) || (showCriticalPath && !isCritical);
                  const offsetUs = (sp.startNs - waterfallMeta.minNs) / 1000;
                  const leftPct = Math.max(0, Math.min(99, (offsetUs / waterfallMeta.totalUs) * 100));
                  const widthPct = Math.max(1.2, Math.min(100 - leftPct, (sp.durationUs / waterfallMeta.totalUs) * 100));
                  const color = sp.isError ? '#F2495C' : waterfallMeta.svcColor.get(sp.service) || '#5794F2';

                  return (
                    <div key={sp.spanId} className={dimmed ? 'opacity-30' : ''}>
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
                          {sp.childCount > 0 ? (
                            <button
                              type="button"
                              title={isFolded ? 'Expand child spans' : 'Collapse child spans'}
                              onClick={(e) => {
                                e.stopPropagation();
                                setFoldedSpans((prev) => ({ ...prev, [sp.spanId]: !prev[sp.spanId] }));
                              }}
                              className="p-0.5 rounded hover:bg-slate-200 dark:hover:bg-[#2C3235] text-slate-400 shrink-0 cursor-pointer"
                            >
                              {isFolded ? (
                                <ChevronRight className="w-3.5 h-3.5" />
                              ) : (
                                <ChevronDown className="w-3.5 h-3.5" />
                              )}
                            </button>
                          ) : (
                            <span className="w-4 shrink-0" />
                          )}
                          <span className="w-1.5 h-4 rounded-full shrink-0" style={{ backgroundColor: color }} />
                          <div className="min-w-0">
                            <div className="flex items-center gap-1.5 text-[12px] font-medium text-[#24292E] dark:text-[#F0F2F5] truncate mono">
                              <span className="truncate">{sp.name}</span>
                              {isFolded && (
                                <Badge tone="neutral">+{sp.childCount}</Badge>
                              )}
                            </div>
                            <div className="text-[10.5px] text-slate-500 dark:text-[#8E95A5] truncate">
                              {sp.service} · {sp.kind} · self {formatDurationUs(sp.selfDurationUs)}
                            </div>
                          </div>
                        </div>

                        <div className="relative h-6 flex items-center">
                          {[25, 50, 75].map((p) => (
                            <span
                              key={p}
                              style={{ left: `${p}%` }}
                              className="absolute top-0 bottom-0 w-px bg-slate-200/70 dark:bg-[#242830]"
                            />
                          ))}
                          <div
                            style={{ left: `${leftPct}%`, width: `${widthPct}%`, backgroundColor: color }}
                            className={`absolute h-3.5 rounded-[3px] shadow-xs ${
                              showCriticalPath && isCritical
                                ? 'ring-2 ring-amber-400 dark:ring-amber-300'
                                : ''
                            }`}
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
                              total=<strong className="text-[#24292E] dark:text-[#F0F2F5]">{formatDurationUs(sp.durationUs)}</strong>
                            </span>
                            <span>
                              self=<strong className="text-[#3871DC] dark:text-[#73A7FF]">{formatDurationUs(sp.selfDurationUs)}</strong>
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
                                  <div key={k} className="flex items-center justify-between gap-2 mono text-[11px]">
                                    <span className="text-slate-500 dark:text-[#8E95A5] shrink-0">{k}</span>
                                    <div className="flex items-center gap-1.5 min-w-0">
                                      <span className="text-[#24292E] dark:text-[#F0F2F5] truncate" title={v}>{v}</span>
                                      <button
                                        type="button"
                                        title={`Search traces with span.${k}="${v}"`}
                                        onClick={() => filterByAttr('span', k, v)}
                                        className="text-slate-400 hover:text-[var(--velda-accent)] dark:hover:text-[var(--velda-accent-dark)] cursor-pointer shrink-0"
                                      >
                                        <PlusCircle className="w-3 h-3" />
                                      </button>
                                    </div>
                                  </div>
                                ))
                              )}
                            </div>

                            <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#111217] p-2.5 space-y-1">
                              <div className="text-[10.5px] font-semibold uppercase tracking-wider text-slate-400 dark:text-[#6E7687]">
                                Resource Tags
                              </div>
                              {Object.entries(sp.resourceAttrs).map(([k, v]) => (
                                <div key={k} className="flex items-center justify-between gap-2 mono text-[11px]">
                                  <span className="text-slate-500 dark:text-[#8E95A5] shrink-0">{k}</span>
                                  <div className="flex items-center gap-1.5 min-w-0">
                                    <span className="text-[#24292E] dark:text-[#F0F2F5] truncate" title={v}>{v}</span>
                                    <button
                                      type="button"
                                      title={`Search traces with resource.${k}="${v}"`}
                                      onClick={() => filterByAttr('resource', k, v)}
                                      className="text-slate-400 hover:text-[var(--velda-accent)] dark:hover:text-[var(--velda-accent-dark)] cursor-pointer shrink-0"
                                    >
                                      <PlusCircle className="w-3 h-3" />
                                    </button>
                                  </div>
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
