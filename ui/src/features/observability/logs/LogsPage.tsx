import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useNavigate, useSearchParams } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import {
  ArrowDownUp,
  ChevronDown,
  ChevronRight,
  Copy,
  Download,
  FileText,
  GitBranch,
  MinusCircle,
  PanelLeft,
  Play,
  PlusCircle,
  Radio,
  Search,
  Sparkles,
  WrapText,
} from 'lucide-react';
import { apiRequest, copyToClipboard } from '../../../api/client';
import type { ListResponse, ObsConnection } from '../../../api/types';
import {
  Badge,
  Button,
  EmptyState,
  Input,
  PageHeader,
  Panel,
  Select,
} from '../../../components/ui';
import {
  TimeRangePicker,
  resolveTimeBoundsMs,
  type TimeWindow,
} from '../shared/TimeRangePicker';
import { QueryHistoryPopover, useQueryHistory } from '../shared/QueryHistoryPopover';
import { csvEscape, downloadTextFile } from '../shared/export';

interface LokiStream {
  stream: Record<string, string>;
  values: [string, string][];
}

type LogSeverity = 'info' | 'warn' | 'error';

interface ParsedLogLine {
  id: string;
  tsMs: number;
  tsLabel: string;
  iso: string;
  raw: string;
  stream: Record<string, string>;
  fields: Record<string, string>;
  severity: LogSeverity;
  traceId?: string;
}

const LOKI_PRESETS = [
  { label: 'All Velda Logs', expr: '{service_name="velda-edge"}' },
  { label: 'HTTP Traffic', expr: '{service_name="velda-edge", protocol="http"}' },
  { label: 'gRPC Traffic', expr: '{service_name="velda-edge", protocol="grpc"}' },
  { label: 'Errors & Timeouts', expr: '{service_name="velda-edge"} |~ "level=error|reason=(upstream_error|upstream_timeout|internal_error)"' },
  { label: 'Rate Limited', expr: '{service_name="velda-edge"} |~ "reason=rate_limited|status_code=(429|08)"' },
  { label: 'Slow (> 10ms)', expr: '{service_name="velda-edge"} | logfmt | duration_ns > 10000000' },
];

const ES_PRESETS = [
  { label: 'All Access Logs', expr: '*' },
  { label: 'Errors & Timeouts', expr: 'reason:(upstream_error OR upstream_timeout OR auth_failed)' },
  { label: 'Rate Limited', expr: 'reason:rate_limited' },
  { label: 'Slow (> 10ms)', expr: 'duration_ns:>10000000' },
];

function getClickHousePresets(settings?: Record<string, unknown>) {
  const table = typeof settings?.table === 'string' && settings.table.trim() ? settings.table.trim() : 'velda_access_logs';
  const timeCol = typeof settings?.time_column === 'string' && settings.time_column.trim() ? settings.time_column.trim() : 'timestamp';
  return [
    { label: 'Latest Logs', expr: `SELECT * FROM ${table} ORDER BY ${timeCol} DESC LIMIT 200` },
    { label: 'Errors & Timeouts', expr: `SELECT * FROM ${table} WHERE reason IN ('upstream_error','upstream_timeout','auth_failed') ORDER BY ${timeCol} DESC LIMIT 200` },
    { label: 'Rate Limited', expr: `SELECT * FROM ${table} WHERE reason = 'rate_limited' ORDER BY ${timeCol} DESC LIMIT 200` },
    { label: 'Slow (> 10ms)', expr: `SELECT * FROM ${table} WHERE duration_ns > 10000000 ORDER BY ${timeCol} DESC LIMIT 200` },
  ];
}

function formatDurationField(fields: Record<string, string>): string | null {
  if (fields.duration_ns) {
    const ns = Number(fields.duration_ns);
    if (Number.isFinite(ns)) {
      if (ns >= 1_000_000_000) return `${(ns / 1_000_000_000).toFixed(2)}s`;
      if (ns >= 1_000_000) return `${(ns / 1_000_000).toFixed(2)}ms`;
      if (ns >= 1_000) return `${Math.round(ns / 1_000)}µs`;
      return `${ns}ns`;
    }
  }
  if (fields.duration_ms) {
    const ms = Number(fields.duration_ms);
    if (Number.isFinite(ms)) return `${ms.toFixed(1)}ms`;
  }
  return null;
}

function formatBytesCompact(raw?: string): string | null {
  if (!raw) return null;
  const n = Number(raw);
  if (!Number.isFinite(n)) return null;
  if (n >= 1_048_576) return `${(n / 1_048_576).toFixed(1)}MB`;
  if (n >= 1_024) return `${(n / 1_024).toFixed(1)}KB`;
  return `${n}B`;
}

function parseLogfmt(line: string): Record<string, string> {
  const out: Record<string, string> = {};
  const re = /([a-zA-Z0-9_.-]+)=("([^"]*)"|[^\s]+)/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(line)) !== null) {
    out[m[1]] = m[3] !== undefined ? m[3] : m[2];
  }
  return out;
}

function classifySeverity(fields: Record<string, string>, raw: string): LogSeverity {
  const lvl = (fields.level || '').toLowerCase();
  if (lvl === 'error' || lvl === 'fatal') return 'error';
  if (lvl === 'warn' || lvl === 'warning') return 'warn';
  if (lvl === 'info') return 'info';

  const ist = (fields.reason || '').toLowerCase();
  const rawCode = fields.status_code ?? fields.status ?? '';
  const status = Number(rawCode || 0);
  const isGrpcCode = rawCode.length === 2;
  if (
    status >= 500 ||
    (isGrpcCode && (status === 2 || status === 4 || status === 13 || status === 14 || status === 15)) ||
    ist === 'upstream_error' ||
    ist === 'upstream_timeout' ||
    ist === 'upstream_connect_failed' ||
    ist === 'internal_error'
  ) {
    return 'error';
  }
  if (
    (status >= 400 && status < 500) ||
    (isGrpcCode && status > 0) ||
    ist === 'rate_limited' ||
    ist === 'route_not_found' ||
    ist === 'auth_failed' ||
    ist === 'client_disconnected' ||
    ist === 'bad_request'
  ) {
    return 'warn';
  }
  if (raw.toLowerCase().includes('error')) return 'error';
  return 'info';
}

function statusCodeTone(rawCode: string, proto: string): 'emerald' | 'amber' | 'red' | 'neutral' {
  const n = Number(rawCode);
  if (!Number.isFinite(n)) return 'neutral';
  if (proto === 'GRPC' || rawCode.length === 2) {
    if (n === 0) return 'emerald';
    if (n === 2 || n === 4 || n === 13 || n === 14 || n === 15) return 'red';
    return 'amber';
  }
  if (n >= 500) return 'red';
  if (n >= 400) return 'amber';
  if (n >= 200 && n < 400) return 'emerald';
  return 'neutral';
}

function formatTsCompact(ms: number): string {
  const d = new Date(ms);
  const hh = String(d.getHours()).padStart(2, '0');
  const mm = String(d.getMinutes()).padStart(2, '0');
  const ss = String(d.getSeconds()).padStart(2, '0');
  const mmm = String(d.getMilliseconds()).padStart(3, '0');
  return `${hh}:${mm}:${ss}.${mmm}`;
}

const LOKI_FIELDS = [
  'service_name',
  'protocol',
  'method',
  'path',
  'status_code',
  'reason',
  'duration_ns',
  'route_id',
  'upstream_id',
  'client_ip',
  'trace_id',
  'request_id',
  'bytes_rx',
  'bytes_tx',
  'level',
  'plugin_id',
];

const LOGQL_STAGES = [
  { value: '|= ""', badge: 'filter' },
  { value: '!= ""', badge: 'filter' },
  { value: '|~ ""', badge: 'regex' },
  { value: '!~ ""', badge: 'regex' },
  { value: '| logfmt', badge: 'parser' },
  { value: '| json', badge: 'parser' },
  { value: '| line_format "{{.path}} {{.status_code}}"', badge: 'format' },
  { value: 'count_over_time(', badge: 'func' },
  { value: 'rate(', badge: 'func' },
  { value: 'sum by (', badge: 'func' },
];

const SQL_KEYWORDS = [
  'SELECT',
  'FROM',
  'WHERE',
  'AND',
  'OR',
  'IN',
  'LIKE',
  'ORDER BY',
  'GROUP BY',
  'DESC',
  'ASC',
  'LIMIT',
];

const ES_OPERATORS = ['AND', 'OR', 'NOT'];

const COMMON_FIELD_VALUES: Record<string, string[]> = {
  service_name: ['velda-edge'],
  protocol: ['http', 'http1', 'http2', 'http3', 'grpc', 'tcp', 'udp'],
  level: ['info', 'warn', 'error'],
  method: ['GET', 'POST', 'PUT', 'PATCH', 'DELETE', 'HEAD', 'OPTIONS'],
  reason: [
    'ok',
    'rate_limited',
    'upstream_error',
    'upstream_timeout',
    'upstream_connect_failed',
    'route_not_found',
    'auth_failed',
    'waf_blocked',
    'ip_blocked',
    'bot_blocked',
    'internal_error',
  ],
};

function extractLogToken(text: string, cursor: number): {
  token: string;
  start: number;
  end: number;
  valueKey: string | null;
} {
  const safeCursor = Math.max(0, Math.min(cursor, text.length));
  const left = text.slice(0, safeCursor);

  const valMatch = left.match(/([a-zA-Z0-9_.-]+)\s*(?:=|!=|=~|!~|:)\s*"?([a-zA-Z0-9_./:-]*)$/);
  if (valMatch) {
    const val = valMatch[2];
    return { token: val, start: safeCursor - val.length, end: safeCursor, valueKey: valMatch[1] };
  }

  const pipeMatch = left.match(/\|[=~]?\s*[a-zA-Z_]*$/);
  if (pipeMatch) {
    return {
      token: pipeMatch[0],
      start: safeCursor - pipeMatch[0].length,
      end: safeCursor,
      valueKey: null,
    };
  }

  const m = left.match(/[a-zA-Z_][a-zA-Z0-9_.-]*$/);
  const start = m ? safeCursor - m[0].length : safeCursor;
  return { token: m ? m[0] : '', start, end: safeCursor, valueKey: null };
}

const FACET_FIELDS = [
  { key: 'status_code', label: 'Status Code' },
  { key: 'method', label: 'Method' },
  { key: 'reason', label: 'Reason' },
  { key: 'protocol', label: 'Protocol' },
  { key: 'route', label: 'Route' },
  { key: 'upstream', label: 'Upstream' },
  { key: 'client', label: 'Client IP' },
  { key: 'user_agent', label: 'User Agent' },
] as const;

function renderHighlighted(text: string, matcher: RegExp | null) {
  if (!matcher) return text;
  const parts: (string | { m: string; i: number })[] = [];
  let last = 0;
  let match: RegExpExecArray | null;
  const re = new RegExp(matcher.source, matcher.flags.includes('g') ? matcher.flags : `${matcher.flags}g`);
  let guard = 0;
  while ((match = re.exec(text)) !== null && guard++ < 60) {
    if (match[0].length === 0) {
      re.lastIndex++;
      continue;
    }
    if (match.index > last) parts.push(text.slice(last, match.index));
    parts.push({ m: match[0], i: match.index });
    last = match.index + match[0].length;
  }
  if (last < text.length) parts.push(text.slice(last));
  if (parts.length === 0) return text;
  return parts.map((p, idx) =>
    typeof p === 'string' ? (
      <span key={idx}>{p}</span>
    ) : (
      <mark
        key={idx}
        className="rounded-xs bg-amber-300/70 dark:bg-amber-400/35 text-inherit px-0.5"
      >
        {p.m}
      </mark>
    ),
  );
}

export function LogsPage() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const [searchParams] = useSearchParams();
  const initialQuery = searchParams.get('q') || LOKI_PRESETS[0].expr;

  const [conns, setConns] = useState<ObsConnection[]>([]);
  const [connId, setConnId] = useState('');
  const [query, setQuery] = useState(initialQuery);
  const activeConn = useMemo(() => conns.find((c) => c.id === connId), [conns, connId]);
  const provider = activeConn?.provider ?? 'loki';
  const presets = useMemo(() => {
    if (provider === 'clickhouse') return getClickHousePresets(activeConn?.settings);
    if (provider === 'elasticsearch') return ES_PRESETS;
    return LOKI_PRESETS;
  }, [provider, activeConn?.settings]);
  const queryLangBadge = provider === 'clickhouse' ? 'SQL' : provider === 'elasticsearch' ? 'ES / DSL' : 'LogQL';
  const queryPlaceholder =
    provider === 'clickhouse'
      ? presets[0].expr
      : provider === 'elasticsearch'
        ? 'reason:upstream_error OR {"query":{"match_all":{}}}'
        : '{service_name="velda-edge"}';
  const fieldsHeading = provider === 'clickhouse' ? 'Columns:' : provider === 'elasticsearch' ? 'Fields:' : 'Labels:';
  const [timeWindow, setTimeWindow] = useState<TimeWindow>({ mode: 'relative', rangeMins: 15 });
  const [limit, setLimit] = useState(200);
  const [liveTail, setLiveTail] = useState(false);
  const [sevFilter, setSevFilter] = useState<'all' | LogSeverity>('all');
  const [textFilter, setTextFilter] = useState('');
  const [regexFilter, setRegexFilter] = useState(false);
  const [showFacets, setShowFacets] = useState(true);
  const [wrapLines, setWrapLines] = useState(false);
  const [viewMode, setViewMode] = useState<'structured' | 'raw'>('structured');
  const [showLabels, setShowLabels] = useState(false);
  const [newestFirst, setNewestFirst] = useState(true);
  const [expandedId, setExpandedId] = useState<string | null>(null);
  const [zoomWindow, setZoomWindow] = useState<{ startMs: number; endMs: number } | null>(null);
  const [labels, setLabels] = useState<string[]>([]);
  const [lines, setLines] = useState<ParsedLogLine[]>([]);
  const [loading, setLoading] = useState(false);
  const [lastExecMs, setLastExecMs] = useState<number | null>(null);
  const history = useQueryHistory('velda_obs_logs_history_v1');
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

  const observedValues = useMemo(() => {
    const map = new Map<string, Set<string>>();
    const add = (k: string, v: string) => {
      if (!v) return;
      let s = map.get(k);
      if (!s) {
        s = new Set();
        map.set(k, s);
      }
      if (s.size < 20) s.add(v);
    };
    for (const ln of lines) {
      for (const [k, v] of Object.entries(ln.stream)) add(k, v);
      for (const [k, v] of Object.entries(ln.fields)) add(k, v);
    }
    return map;
  }, [lines]);

  const tokenSpan = useMemo(() => extractLogToken(query, cursorPos), [query, cursorPos]);

  const suggestions = useMemo(() => {
    const needle = tokenSpan.token.toLowerCase();

    if (tokenSpan.valueKey) {
      const merged = new Set<string>([
        ...(observedValues.get(tokenSpan.valueKey) ?? []),
        ...(COMMON_FIELD_VALUES[tokenSpan.valueKey] ?? []),
      ]);
      return Array.from(merged)
        .filter((v) => !needle || v.toLowerCase().includes(needle))
        .slice(0, 12)
        .map((v) => ({
          value: v,
          badge: 'value',
          badgeClass: 'text-purple-600 dark:text-[#CA95E5]',
        }));
    }

    if (provider === 'clickhouse') {
      const cols = labels
        .filter((c) => !needle || c.toLowerCase().includes(needle))
        .map((c) => ({
          value: c,
          badge: 'column',
          badgeClass: 'text-emerald-600 dark:text-[#73BF69]',
        }));
      const kws = SQL_KEYWORDS.filter((k) => !needle || k.toLowerCase().startsWith(needle)).map(
        (k) => ({
          value: `${k} `,
          badge: 'sql',
          badgeClass: 'text-[#3871DC] dark:text-[#73A7FF]',
        }),
      );
      return [...cols, ...kws].slice(0, 12);
    }

    if (provider === 'elasticsearch') {
      const allFields = Array.from(new Set([...labels, ...LOKI_FIELDS]));
      const fieldItems = allFields
        .filter((f) => !needle || f.toLowerCase().includes(needle))
        .map((f) => ({
          value: `${f}:`,
          badge: 'field',
          badgeClass: 'text-emerald-600 dark:text-[#73BF69]',
        }));
      const opItems = ES_OPERATORS.filter((op) => !needle || op.toLowerCase().startsWith(needle)).map(
        (op) => ({
          value: `${op} `,
          badge: 'op',
          badgeClass: 'text-[#3871DC] dark:text-[#73A7FF]',
        }),
      );
      return [...fieldItems, ...opItems].slice(0, 12);
    }

    if (needle.startsWith('|')) {
      return LOGQL_STAGES.filter((s) => s.value.toLowerCase().includes(needle))
        .slice(0, 12)
        .map((s) => ({
          value: s.value,
          badge: s.badge,
          badgeClass: 'text-[#3871DC] dark:text-[#73A7FF]',
        }));
    }

    const labelItems = labels
      .filter((l) => !needle || l.toLowerCase().includes(needle))
      .map((l) => ({
        value: `${l}="`,
        badge: 'label',
        badgeClass: 'text-emerald-600 dark:text-[#73BF69]',
      }));
    const labelSet = new Set(labels);
    const fieldItems = LOKI_FIELDS.filter(
      (f) => !labelSet.has(f) && (!needle || f.toLowerCase().includes(needle)),
    ).map((f) => ({
      value: `${f}=`,
      badge: 'field',
      badgeClass: 'text-amber-600 dark:text-[#FF9830]',
    }));
    const stageItems = LOGQL_STAGES.filter(
      (s) => !needle || s.value.toLowerCase().includes(needle),
    ).map((s) => ({
      value: s.value,
      badge: s.badge,
      badgeClass: 'text-[#3871DC] dark:text-[#73A7FF]',
    }));

    return [...labelItems, ...fieldItems, ...stageItems].slice(0, 12);
  }, [labels, observedValues, provider, tokenSpan.token, tokenSpan.valueKey]);

  const applySuggestion = (suggestionValue: string) => {
    const before = query.slice(0, tokenSpan.start);
    const after = query.slice(tokenSpan.end);
    const nextQuery = `${before}${suggestionValue}${after}`;
    const nextCursor = before.length + suggestionValue.length;
    setQuery(nextQuery);
    setCursorPos(nextCursor);
    setAcIdx(0);
    setAcOpen(suggestionValue.endsWith('="') || suggestionValue.endsWith('=') || suggestionValue.endsWith(':'));
    requestAnimationFrame(() => {
      const inp = queryInputRef.current;
      if (inp) {
        inp.focus();
        inp.setSelectionRange(nextCursor, nextCursor);
      }
    });
  };

  useEffect(() => {
    const qParam = searchParams.get('q');
    if (qParam) setQuery(qParam);
  }, [searchParams]);

  useEffect(() => {
    apiRequest<ListResponse<ObsConnection>>('/api/v1/obs/connections?signal=logs')
      .then((res) => {
        const list = res.items ?? [];
        setConns(list);
        if (list.length > 0) {
          const def = list.find((c) => c.is_default) ?? list[0];
          setConnId(def.id);
          if (!searchParams.get('q')) {
            if (def.provider === 'clickhouse') setQuery(getClickHousePresets(def.settings)[0].expr);
            else if (def.provider === 'elasticsearch') setQuery(ES_PRESETS[0].expr);
          }
        }
      })
      .catch(() => {});
  }, []);

  useEffect(() => {
    if (!connId) return;
    apiRequest<{ data?: string[] }>(`/api/v1/obs/logs/labels?connection_id=${encodeURIComponent(connId)}`)
      .then((res) => setLabels(res.data ?? []))
      .catch(() => setLabels([]));
  }, [connId]);

  const runQuery = useCallback(
    async (overrideExpr?: string, overrideWindow?: TimeWindow) => {
      if (!connId) return;
      const expr = (overrideExpr ?? query).trim();
      if (!expr) return;
      const { startMs, endMs } = resolveTimeBoundsMs(overrideWindow ?? timeWindow);
      setLoading(true);
      const t0 = performance.now();
      try {
        const startNs = BigInt(Math.floor(startMs)) * 1_000_000n;
        const endNs = BigInt(Math.floor(endMs)) * 1_000_000n;
        const res = await apiRequest<{ data?: { result?: LokiStream[] } }>('/api/v1/obs/logs/query', {
          method: 'POST',
          body: {
            connection_id: connId,
            query: expr,
            start: startNs.toString(),
            end: endNs.toString(),
            limit,
          },
        });
        history.record(expr);
        const parsed: ParsedLogLine[] = (res.data?.result ?? []).flatMap((st, sIdx) =>
          st.values.map(([ts, raw], lIdx) => {
            const tsMs = Number(BigInt(ts) / 1_000_000n);
            const fields = parseLogfmt(raw);
            const traceId = fields.trace_id || fields.traceID || fields.traceId || fields.request_id;
            return {
              id: `${ts}-${sIdx}-${lIdx}`,
              tsMs,
              tsLabel: formatTsCompact(tsMs),
              iso: new Date(tsMs).toISOString(),
              raw,
              stream: st.stream,
              fields,
              severity: classifySeverity(fields, raw),
              traceId,
            };
          }),
        );
        setLines(parsed);
        setLastExecMs(Math.round(performance.now() - t0));
      } catch (err) {
        toast.error(err instanceof Error ? err.message : 'Loki query failed');
      } finally {
        setLoading(false);
      }
    },
    [connId, query, timeWindow, limit],
  );

  useEffect(() => {
    if (connId) void runQuery();
  }, [connId, timeWindow, limit]);

  useEffect(() => {
    if (!connId || !liveTail) return;
    const id = setInterval(() => void runQuery(), 3000);
    return () => clearInterval(id);
  }, [connId, liveTail, runQuery]);

  const counts = useMemo(() => {
    let info = 0;
    let warn = 0;
    let error = 0;
    for (const l of lines) {
      if (l.severity === 'error') error++;
      else if (l.severity === 'warn') warn++;
      else info++;
    }
    return { total: lines.length, info, warn, error };
  }, [lines]);

  const highlightMatcher = useMemo(() => {
    const raw = textFilter.trim();
    if (!raw) return null;
    try {
      const pattern = regexFilter ? raw : raw.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
      return new RegExp(pattern, 'gi');
    } catch {
      return null;
    }
  }, [textFilter, regexFilter]);

  const visibleLines = useMemo(() => {
    const tf = textFilter.trim();
    const filtered = lines.filter((l) => {
      if (sevFilter !== 'all' && l.severity !== sevFilter) return false;
      if (zoomWindow && (l.tsMs < zoomWindow.startMs || l.tsMs > zoomWindow.endMs)) return false;
      if (tf) {
        if (regexFilter && highlightMatcher) {
          highlightMatcher.lastIndex = 0;
          if (!highlightMatcher.test(l.raw)) return false;
        } else if (!l.raw.toLowerCase().includes(tf.toLowerCase())) {
          return false;
        }
      }
      return true;
    });
    return filtered.sort((a, b) => (newestFirst ? b.tsMs - a.tsMs : a.tsMs - b.tsMs));
  }, [lines, sevFilter, zoomWindow, textFilter, regexFilter, highlightMatcher, newestFirst]);

  const facets = useMemo(() => {
    const total = visibleLines.length;
    if (total === 0) return [];
    return FACET_FIELDS.map((f) => {
      const countsMap = new Map<string, number>();
      for (const l of visibleLines) {
        const val = l.fields[f.key] ?? l.stream[f.key];
        if (!val) continue;
        countsMap.set(val, (countsMap.get(val) ?? 0) + 1);
      }
      const top = Array.from(countsMap.entries())
        .sort((a, b) => b[1] - a[1])
        .slice(0, 5)
        .map(([value, count]) => ({ value, count, pct: Math.round((count / total) * 100) }));
      return { key: f.key, label: f.label, top };
    }).filter((f) => f.top.length > 0);
  }, [visibleLines]);

  const histogram = useMemo(() => {
    const BUCKETS = 40;
    const bounds = zoomWindow ?? resolveTimeBoundsMs(timeWindow);
    const startMs = bounds.startMs;
    const endMs = bounds.endMs;
    const span = Math.max(1, endMs - startMs);
    const bucketMs = span / BUCKETS;
    const data = Array.from({ length: BUCKETS }, (_, i) => ({
      idx: i,
      startMs: startMs + i * bucketMs,
      endMs: startMs + (i + 1) * bucketMs,
      ts: startMs + (i + 0.5) * bucketMs,
      info: 0,
      warn: 0,
      error: 0,
    }));
    for (const l of visibleLines) {
      const ratio = (l.tsMs - startMs) / span;
      if (ratio < 0 || ratio > 1) continue;
      const idx = Math.min(BUCKETS - 1, Math.max(0, Math.floor(ratio * BUCKETS)));
      data[idx][l.severity]++;
    }
    const maxTotal = Math.max(1, ...data.map((b) => b.info + b.warn + b.error));
    return { data, maxTotal, startMs, endMs };
  }, [visibleLines, timeWindow, zoomWindow]);

  const appendFilter = (key: string, val: string, mode: 'include' | 'exclude' = 'include') => {
    let next: string;
    if (provider === 'clickhouse') {
      const safe = val.replace(/'/g, "''");
      const op = mode === 'exclude' ? '<>' : '=';
      const base = query.trim().replace(/\s+ORDER\s+BY[\s\S]*$/i, '').replace(/\s+LIMIT\s+\d+$/i, '');
      const hasWhere = /\bWHERE\b/i.test(base);
      next = `${base} ${hasWhere ? 'AND' : 'WHERE'} ${key} ${op} '${safe}' LIMIT ${limit}`;
    } else if (provider === 'elasticsearch') {
      const cur = query.trim();
      const clause = mode === 'exclude' ? `NOT ${key}:"${val}"` : `${key}:"${val}"`;
      next = cur === '*' || cur === '' ? clause : `(${cur}) AND ${clause}`;
    } else {
      const op = mode === 'exclude' ? '!=' : '|=';
      next = `${query.trim()} ${op} "${key}=${val}"`;
    }
    setQuery(next);
    void runQuery(next);
  };

  const exportNdjson = () => {
    if (visibleLines.length === 0) return;
    const body = visibleLines
      .map((l) => JSON.stringify({ timestamp: l.iso, severity: l.severity, stream: l.stream, fields: l.fields, raw: l.raw }))
      .join('\n');
    downloadTextFile(`velda-logs-${Date.now()}.ndjson`, body, 'application/x-ndjson;charset=utf-8');
    toast.success(`Exported ${visibleLines.length} lines (NDJSON)`);
  };

  const exportCsv = () => {
    if (visibleLines.length === 0) return;
    const rows = ['timestamp,severity,protocol,method,status_code,reason,url,duration_ns,trace_id,raw'];
    for (const l of visibleLines) {
      rows.push(
        [
          l.iso,
          l.severity,
          l.stream.protocol ?? '',
          l.fields.method ?? '',
          l.fields.status_code ?? l.fields.status ?? '',
          l.fields.reason ?? '',
          l.fields.url ?? l.fields.path ?? '',
          l.fields.duration_ns ?? '',
          l.traceId ?? '',
          l.raw,
        ]
          .map(csvEscape)
          .join(','),
      );
    }
    downloadTextFile(`velda-logs-${Date.now()}.csv`, rows.join('\n'), 'text/csv;charset=utf-8');
    toast.success(`Exported ${visibleLines.length} lines (CSV)`);
  };

  const handleSelectConn = (nextId: string) => {
    const nextConn = conns.find((c) => c.id === nextId);
    const nextProvider = nextConn?.provider ?? 'loki';
    setConnId(nextId);
    if (nextProvider !== provider) {
      const nextDefault =
        nextProvider === 'clickhouse'
          ? getClickHousePresets(nextConn?.settings)[0].expr
          : nextProvider === 'elasticsearch'
            ? ES_PRESETS[0].expr
            : LOKI_PRESETS[0].expr;
      setQuery(nextDefault);
    }
  };

  return (
    <div className="space-y-4">
      <PageHeader
        title={t('pages.logs.title')}
        subtitle={t('pages.logs.subtitle')}
        actions={
          <div className="flex flex-wrap items-center gap-2">
            <Select className="w-48" value={connId} onChange={(e) => handleSelectConn(e.target.value)}>
              <option value="">Select Logs Source…</option>
              {conns.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
            </Select>
            <Select className="w-28" value={String(limit)} onChange={(e) => setLimit(Number(e.target.value))}>
              <option value="100">Limit 100</option>
              <option value="200">Limit 200</option>
              <option value="500">Limit 500</option>
              <option value="1000">Limit 1000</option>
            </Select>
            <Button
              variant={liveTail ? 'amber' : 'secondary'}
              onClick={() => setLiveTail((v) => !v)}
            >
              <Radio className={`w-3.5 h-3.5 ${liveTail ? 'animate-pulse' : ''}`} />
              {liveTail ? 'Live Tail ON' : 'Live Tail'}
            </Button>
            <QueryHistoryPopover
              entries={history.entries}
              onSelect={(expr) => {
                setQuery(expr);
                void runQuery(expr);
              }}
              onToggleStar={history.toggleStar}
              onRemove={history.remove}
              onClear={history.clearUnstarred}
            />
            <Button variant="primary" onClick={() => void runQuery()} disabled={loading}>
              <Play className="w-3.5 h-3.5" /> {loading ? 'Querying…' : 'Run Query'}
            </Button>
          </div>
        }
      />

      {/* LogQL Query Bar */}
      <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] p-3.5 space-y-3">
        <div className="flex flex-wrap items-center gap-2">
          <div ref={queryBoxRef} className="relative flex-1 min-w-[260px] flex items-center gap-2">
            <span className="rounded bg-[var(--velda-accent-soft)] text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)] px-2 py-1.5 text-[11px] font-semibold mono shrink-0">
              {queryLangBadge}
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
                    void runQuery();
                  }
                }}
                placeholder={queryPlaceholder}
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
            onChange={(next) => {
              setZoomWindow(null);
              setTimeWindow(next);
            }}
          />
        </div>

        <div className="flex flex-wrap items-center justify-between gap-2 pt-1 border-t border-slate-100 dark:border-[#242830]">
          <div className="flex flex-wrap items-center gap-1.5">
            <span className="text-[11px] text-slate-400 dark:text-[#6E7687] mr-0.5 flex items-center gap-1">
              <Sparkles className="w-3 h-3" /> Presets:
            </span>
            {presets.map((p) => (
              <button
                key={p.label}
                type="button"
                onClick={() => {
                  setQuery(p.expr);
                  void runQuery(p.expr);
                }}
                className={`px-2 py-0.5 rounded text-[11px] font-medium border transition-colors cursor-pointer ${
                  query.trim() === p.expr
                    ? 'border-[var(--velda-accent)] dark:border-[var(--velda-accent-dark)] bg-[var(--velda-accent-soft)] text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]'
                    : 'border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] text-slate-600 dark:text-[#A5AEBE] hover:border-[var(--velda-accent)] dark:hover:border-[var(--velda-accent-dark)]'
                }`}
              >
                {p.label}
              </button>
            ))}
          </div>

          {labels.length > 0 && (
            <div className="flex items-center gap-1 text-[11px] text-slate-400 dark:text-[#6E7687] mono">
              <span>{fieldsHeading}</span>
              {labels.slice(0, 6).map((lbl) => (
                <Badge key={lbl} tone="neutral">
                  {lbl}
                </Badge>
              ))}
            </div>
          )}
        </div>
      </div>

      {/* Log Volume Histogram */}
      <Panel
        title="Log Volume"
        subtitle={`${visibleLines.length} of ${counts.total} lines shown · last ${timeWindow.rangeMins}m${lastExecMs !== null ? ` · ${lastExecMs}ms` : ''}`}
        actions={
          <div className="flex items-center gap-2 text-[11px] mono">
            {zoomWindow && (
              <Button size="sm" variant="primary" onClick={() => setZoomWindow(null)}>
                Reset Zoom
              </Button>
            )}
            <span className="inline-flex items-center gap-1 text-emerald-600 dark:text-[#73BF69]">
              <span className="w-2 h-2 rounded-xs bg-[#73BF69]" /> info {counts.info}
            </span>
            <span className="inline-flex items-center gap-1 text-amber-600 dark:text-[#FF9830]">
              <span className="w-2 h-2 rounded-xs bg-[#FF9830]" /> warn {counts.warn}
            </span>
            <span className="inline-flex items-center gap-1 text-rose-600 dark:text-[#F2495C]">
              <span className="w-2 h-2 rounded-xs bg-[#F2495C]" /> error {counts.error}
            </span>
          </div>
        }
      >
        <div className="space-y-1">
          <div className="h-20 flex items-end gap-[3px] rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/70 dark:bg-[#111217] px-2 pt-2 pb-1">
            {histogram.data.map((b) => {
              const sum = b.info + b.warn + b.error;
              const pct = (sum / histogram.maxTotal) * 100;
              const errH = sum ? (b.error / sum) * pct : 0;
              const warnH = sum ? (b.warn / sum) * pct : 0;
              const infoH = sum ? (b.info / sum) * pct : 0;
              return (
                <div
                  key={b.idx}
                  onClick={() => {
                    if (sum > 0) setZoomWindow({ startMs: b.startMs, endMs: b.endMs });
                  }}
                  title={`${formatTsCompact(b.ts)} — info:${b.info} warn:${b.warn} error:${b.error} (click to zoom)`}
                  className={`flex-1 h-full flex flex-col justify-end ${sum > 0 ? 'cursor-pointer hover:opacity-80' : ''}`}
                >
                  {errH > 0 && (
                    <div
                      style={{ height: `${Math.max(3, errH)}%` }}
                      className="w-full bg-[#F2495C] rounded-t-[1px]"
                    />
                  )}
                  {warnH > 0 && (
                    <div
                      style={{ height: `${Math.max(3, warnH)}%` }}
                      className="w-full bg-[#FF9830]"
                    />
                  )}
                  {infoH > 0 && (
                    <div
                      style={{ height: `${Math.max(3, infoH)}%` }}
                      className="w-full bg-[#73BF69]/85 rounded-t-[1px]"
                    />
                  )}
                </div>
              );
            })}
          </div>
          <div className="flex justify-between text-[10px] mono text-slate-400 dark:text-[#6E7687] px-0.5">
            <span>{formatTsCompact(histogram.startMs)}</span>
            <span>{formatTsCompact((histogram.startMs + histogram.endMs) / 2)}</span>
            <span>{formatTsCompact(histogram.endMs)}</span>
          </div>
        </div>
      </Panel>

      {/* Log Stream Viewer */}
      <Panel
        title="Log Stream"
        actions={
          <div className="flex flex-wrap items-center gap-1.5">
            <div className="relative flex items-center gap-1">
              <Search className="w-3.5 h-3.5 text-slate-400 absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
              <Input
                className="w-44 pl-8 py-1 text-xs"
                placeholder={regexFilter ? 'Regex filter…' : 'Filter visible lines…'}
                value={textFilter}
                onChange={(e) => setTextFilter(e.target.value)}
              />
              <button
                type="button"
                title="Toggle Regular Expression filter"
                onClick={() => setRegexFilter((v) => !v)}
                className={`px-1.5 py-1 rounded border text-[10.5px] mono font-semibold cursor-pointer transition-colors ${
                  regexFilter
                    ? 'border-[var(--velda-accent)] dark:border-[var(--velda-accent-dark)] bg-[var(--velda-accent-soft)] text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]'
                    : 'border-[#DCE1E7] dark:border-[#2C3235] text-slate-500 dark:text-[#8E95A5]'
                }`}
              >
                .*
              </button>
            </div>

            <div className="inline-flex rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#111217] p-0.5 text-[11px]">
              {(['all', 'info', 'warn', 'error'] as const).map((s) => (
                <button
                  key={s}
                  type="button"
                  onClick={() => setSevFilter(s)}
                  className={`px-2 py-0.5 rounded capitalize cursor-pointer ${
                    sevFilter === s ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white' : 'text-slate-500 dark:text-[#8E95A5]'
                  }`}
                >
                  {s}
                </button>
              ))}
            </div>

            <div className="inline-flex rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#111217] p-0.5 text-[11px]">
              <button
                type="button"
                onClick={() => setViewMode('structured')}
                className={`px-2 py-0.5 rounded cursor-pointer ${
                  viewMode === 'structured' ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white' : 'text-slate-500 dark:text-[#8E95A5]'
                }`}
              >
                Structured
              </button>
              <button
                type="button"
                onClick={() => setViewMode('raw')}
                className={`px-2 py-0.5 rounded cursor-pointer ${
                  viewMode === 'raw' ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white' : 'text-slate-500 dark:text-[#8E95A5]'
                }`}
              >
                Raw
              </button>
            </div>

            {viewMode === 'raw' && (
              <Button size="sm" variant={wrapLines ? 'primary' : 'ghost'} onClick={() => setWrapLines((v) => !v)}>
                <WrapText className="w-3.5 h-3.5" /> Wrap
              </Button>
            )}
            <Button size="sm" variant={showFacets ? 'primary' : 'ghost'} onClick={() => setShowFacets((v) => !v)} title="Toggle Field Facets panel">
              <PanelLeft className="w-3.5 h-3.5" /> Fields
            </Button>
            <Button size="sm" variant={showLabels ? 'primary' : 'ghost'} onClick={() => setShowLabels((v) => !v)}>
              Labels
            </Button>
            <Button size="sm" variant="ghost" onClick={() => setNewestFirst((v) => !v)}>
              <ArrowDownUp className="w-3.5 h-3.5" /> {newestFirst ? 'Newest' : 'Oldest'}
            </Button>
            <Button size="sm" variant="ghost" onClick={exportNdjson} disabled={visibleLines.length === 0} title="Export NDJSON">
              <Download className="w-3 h-3" /> NDJSON
            </Button>
            <Button size="sm" variant="ghost" onClick={exportCsv} disabled={visibleLines.length === 0} title="Export CSV">
              CSV
            </Button>
          </div>
        }
      >
        {visibleLines.length === 0 ? (
          <EmptyState
            icon={<FileText className="w-5 h-5" />}
            title="No matching log lines"
            description="Adjust your LogQL query, level filter, or expand the time window."
          />
        ) : (
          <div className={showFacets && facets.length > 0 ? 'grid grid-cols-1 lg:grid-cols-[230px_minmax(0,1fr)] gap-3 items-start' : ''}>
            {showFacets && facets.length > 0 && (
              <aside className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/50 dark:bg-[#111217] p-2.5 space-y-3 max-h-[62vh] overflow-y-auto">
                <div className="text-[10.5px] font-semibold uppercase tracking-wider text-slate-400 dark:text-[#6E7687] px-1">
                  Field Breakdown ({visibleLines.length})
                </div>
                {facets.map((facet) => (
                  <div key={facet.key} className="space-y-1">
                    <div className="text-[11px] font-semibold text-[#24292E] dark:text-[#E6E9F0] px-1">
                      {facet.label}
                    </div>
                    <div className="space-y-1">
                      {facet.top.map((item) => (
                        <div
                          key={item.value}
                          className="group rounded px-1.5 py-1 hover:bg-slate-100 dark:hover:bg-[#1C2027] transition-colors space-y-1"
                        >
                          <div className="flex items-center justify-between gap-1 text-[11px] mono">
                            <span
                              className="truncate text-[#24292E] dark:text-[#CCCCDC]"
                              title={item.value}
                            >
                              {item.value}
                            </span>
                            <div className="flex items-center gap-1 shrink-0">
                              <span className="text-[10px] text-slate-400 dark:text-[#6E7687] tabular-nums">
                                {item.pct}%
                              </span>
                              <button
                                type="button"
                                title={`Include ${facet.key}=${item.value}`}
                                onClick={() => appendFilter(facet.key, item.value, 'include')}
                                className="opacity-70 hover:opacity-100 text-emerald-600 dark:text-[#73BF69] cursor-pointer"
                              >
                                <PlusCircle className="w-3 h-3" />
                              </button>
                              <button
                                type="button"
                                title={`Exclude ${facet.key}=${item.value}`}
                                onClick={() => appendFilter(facet.key, item.value, 'exclude')}
                                className="opacity-70 hover:opacity-100 text-rose-500 dark:text-[#F2495C] cursor-pointer"
                              >
                                <MinusCircle className="w-3 h-3" />
                              </button>
                            </div>
                          </div>
                          <div className="h-1 rounded-full bg-slate-200/80 dark:bg-[#242830] overflow-hidden">
                            <div
                              style={{ width: `${Math.max(4, item.pct)}%` }}
                              className="h-full bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] rounded-full"
                            />
                          </div>
                        </div>
                      ))}
                    </div>
                  </div>
                ))}
              </aside>
            )}

            <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/40 dark:bg-[#0D0E12] divide-y divide-slate-200/70 dark:divide-[#1F232A] max-h-[62vh] overflow-y-auto mono text-[11.5px] min-w-0">
            {visibleLines.map((l) => {
              const isOpen = expandedId === l.id;
              const barColor =
                l.severity === 'error'
                  ? 'bg-[#F2495C]'
                  : l.severity === 'warn'
                    ? 'bg-[#FF9830]'
                    : 'bg-[#73BF69]';
              const proto = (l.stream.protocol || '').toUpperCase();
              const statusCodeRaw = l.fields.status_code ?? l.fields.status ?? '';
              const showStatusCode =
                statusCodeRaw !== '' && (proto === 'GRPC' || Number(statusCodeRaw) > 0);
              const reason = l.fields.reason;
              const urlVal = l.fields.url || l.fields.path;
              const routeVal = l.fields.route;
              const durLabel = formatDurationField(l.fields);
              const ua = l.fields.user_agent;
              const clientOs = l.fields.client_os;
              const clientIp = l.fields.client;
              const endpoint = l.fields.endpoint || l.fields.upstream;
              const pipe = l.fields.pipe;
              const rx = formatBytesCompact(l.fields.bytes_rx);
              const tx = formatBytesCompact(l.fields.bytes_tx);
              const isStructuredVelda = viewMode === 'structured' && Boolean(urlVal || reason || ua);
              return (
                <div key={l.id} className="group">
                  <div
                    onClick={() => setExpandedId(isOpen ? null : l.id)}
                    className={`relative flex items-center gap-2 pl-3 pr-3 py-1.5 cursor-pointer transition-colors hover:bg-slate-100/80 dark:hover:bg-[#1B1F27] ${
                      isOpen ? 'bg-slate-100/90 dark:bg-[#181C24]' : ''
                    }`}
                  >
                    <span className={`absolute left-0 top-0.5 bottom-0.5 w-[3px] rounded-r ${barColor}`} />
                    <span className="text-slate-400 dark:text-[#6E7687] shrink-0">
                      {isOpen ? <ChevronDown className="w-3.5 h-3.5" /> : <ChevronRight className="w-3.5 h-3.5" />}
                    </span>
                    <span className="text-slate-400 dark:text-[#7D8596] shrink-0 tabular-nums">
                      {l.tsLabel}
                    </span>

                    {proto && (
                      <Badge tone={proto === 'GRPC' ? 'purple' : proto === 'RAW' ? 'neutral' : 'blue'}>
                        {proto}
                      </Badge>
                    )}

                    {l.fields.method && (
                      <Badge
                        tone={
                          l.fields.method === 'DELETE'
                            ? 'red'
                            : l.fields.method === 'POST'
                              ? 'green'
                              : 'blue'
                        }
                      >
                        {l.fields.method}
                      </Badge>
                    )}

                    {showStatusCode && (
                      <Badge tone={statusCodeTone(statusCodeRaw, proto)}>
                        {statusCodeRaw}
                      </Badge>
                    )}

                    {reason && (!showStatusCode || reason !== 'ok') && (
                      <Badge
                        tone={
                          l.severity === 'error' ? 'red' : l.severity === 'warn' ? 'amber' : 'emerald'
                        }
                      >
                        {reason}
                      </Badge>
                    )}

                    {isStructuredVelda ? (
                      <div className="flex-1 min-w-0 flex items-center gap-2 overflow-hidden">
                        <span
                          className="flex-1 min-w-0 font-medium text-[#24292E] dark:text-[#F0F2F5] truncate"
                          title={urlVal || undefined}
                        >
                          {urlVal ? renderHighlighted(urlVal, highlightMatcher) : '—'}
                        </span>
                        {routeVal && (
                          <span className="hidden 2xl:inline text-[10.5px] text-slate-400 dark:text-[#6E7687] shrink-0">
                            route={routeVal}
                          </span>
                        )}
                        {pipe && (
                          <span className="hidden 2xl:inline rounded bg-slate-200/70 dark:bg-[#22252B] px-1.5 py-0.5 text-[10px] text-slate-600 dark:text-[#9DA5B4] shrink-0">
                            {pipe}
                          </span>
                        )}
                        {durLabel && (
                          <span className="text-[11px] text-[#3871DC] dark:text-[#73A7FF] shrink-0 tabular-nums">
                            {durLabel}
                          </span>
                        )}
                        {(rx || tx) && (
                          <span className={`${showFacets ? 'hidden 2xl:inline' : 'hidden xl:inline'} text-[10.5px] text-slate-400 dark:text-[#7D8596] shrink-0 tabular-nums`}>
                            ↑{rx ?? '0B'} ↓{tx ?? '0B'}
                          </span>
                        )}
                        {clientIp && (
                          <span className={`${showFacets ? 'hidden xl:inline' : 'hidden lg:inline'} text-[10.5px] text-slate-500 dark:text-[#8E95A5] shrink-0 tabular-nums`}>
                            {clientIp}
                          </span>
                        )}
                        {ua && (
                          <span className={`${showFacets ? 'hidden 2xl:inline' : 'hidden xl:inline'} rounded border border-slate-200 dark:border-[#2C3235] bg-white dark:bg-[#16191F] px-1.5 py-0.5 text-[10.5px] text-slate-600 dark:text-[#B8C0CC] shrink-0`}>
                            {ua}
                            {clientOs && clientOs !== 'Unknown' ? ` · ${clientOs}` : ''}
                          </span>
                        )}
                        {endpoint && !ua && (
                          <span className="hidden xl:inline text-[10.5px] text-slate-400 dark:text-[#6E7687] shrink-0">
                            → {endpoint}
                          </span>
                        )}
                        {showLabels && (
                          <span className="text-[10px] text-slate-400 dark:text-[#6E7687] truncate max-w-[240px]">
                            {JSON.stringify(l.stream)}
                          </span>
                        )}
                      </div>
                    ) : (
                      <div className={`flex-1 min-w-0 text-[#24292E] dark:text-[#E6E9EF] ${wrapLines ? 'break-all whitespace-pre-wrap' : 'truncate'}`}>
                        {renderHighlighted(l.raw, highlightMatcher)}
                        {showLabels && (
                          <span className="ml-2 text-[10.5px] text-slate-400 dark:text-[#6E7687]">
                            {JSON.stringify(l.stream)}
                          </span>
                        )}
                      </div>
                    )}

                    {l.traceId && (
                      <button
                        type="button"
                        onClick={(e) => {
                          e.stopPropagation();
                          navigate(`/obs/tracing?traceId=${encodeURIComponent(l.traceId!)}`);
                        }}
                        title="Open correlated trace waterfall in Tempo"
                        className="inline-flex items-center gap-1 rounded bg-[var(--velda-accent-soft)] px-1.5 py-0.5 text-[10.5px] font-medium text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)] shrink-0 cursor-pointer"
                      >
                        <GitBranch className="w-3 h-3" /> {l.traceId.slice(0, 8)}
                      </button>
                    )}
                  </div>

                  {isOpen && (
                    <div className="bg-white dark:bg-[#141619] border-t border-slate-200/80 dark:border-[#242830] px-8 py-3 space-y-3">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <span className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                          Timestamp: <strong className="text-[#24292E] dark:text-[#F0F2F5]">{l.iso}</strong>
                          {durLabel && (
                            <span className="ml-3">
                              Latency: <strong className="text-[#3871DC] dark:text-[#73A7FF]">{durLabel}</strong>
                            </span>
                          )}
                        </span>
                        <div className="flex items-center gap-1.5">
                          <Button
                            size="sm"
                            variant="ghost"
                            onClick={async () => {
                              if (await copyToClipboard(l.raw)) toast.success('Log line copied');
                            }}
                          >
                            <Copy className="w-3 h-3" /> Copy Raw
                          </Button>
                          {l.traceId && (
                            <Button
                              size="sm"
                              variant="primary"
                              onClick={() => navigate(`/obs/tracing?traceId=${encodeURIComponent(l.traceId!)}`)}
                            >
                              <GitBranch className="w-3 h-3" /> View Trace in Tempo
                            </Button>
                          )}
                        </div>
                      </div>

                      <div className="grid grid-cols-1 lg:grid-cols-3 gap-3">
                        <div className="lg:col-span-2 rounded border border-[#DCE1E7] dark:border-[#2C3235] p-2.5 space-y-1.5">
                          <div className="text-[10.5px] font-semibold uppercase tracking-wider text-slate-400 dark:text-[#6E7687]">
                            Velda Telemetry Fields
                          </div>
                          <div className="grid grid-cols-1 sm:grid-cols-2 gap-x-5 gap-y-1">
                            {Object.entries(l.fields).map(([k, v]) => (
                              <div key={k} className="flex items-center justify-between gap-2 text-[11px] py-0.5 border-b border-slate-100 dark:border-[#1E222A]/80 last:border-b-0">
                                <span className="text-slate-500 dark:text-[#8E95A5] shrink-0">{k}</span>
                                <div className="flex items-center gap-1.5 min-w-0">
                                  <span className="text-[#24292E] dark:text-[#F0F2F5] truncate" title={v}>
                                    {v}
                                  </span>
                                  <button
                                    type="button"
                                    title={`Include ${k}=${v}`}
                                    onClick={() => appendFilter(k, v, 'include')}
                                    className="p-0.5 rounded hover:bg-emerald-500/15 text-slate-400 hover:text-emerald-600 dark:hover:text-[#73BF69] cursor-pointer shrink-0"
                                  >
                                    <PlusCircle className="w-3 h-3" />
                                  </button>
                                  <button
                                    type="button"
                                    title={`Exclude ${k}=${v}`}
                                    onClick={() => appendFilter(k, v, 'exclude')}
                                    className="p-0.5 rounded hover:bg-rose-500/15 text-slate-400 hover:text-rose-500 dark:hover:text-[#F2495C] cursor-pointer shrink-0"
                                  >
                                    <MinusCircle className="w-3 h-3" />
                                  </button>
                                </div>
                              </div>
                            ))}
                          </div>
                        </div>

                        <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] p-2.5 space-y-1.5">
                          <div className="text-[10.5px] font-semibold uppercase tracking-wider text-slate-400 dark:text-[#6E7687]">
                            Stream Labels
                          </div>
                          <div className="space-y-1">
                            {Object.entries(l.stream).map(([k, v]) => (
                              <div key={k} className="flex items-center justify-between gap-2 text-[11px] py-0.5 border-b border-slate-100 dark:border-[#1E222A]/80 last:border-b-0">
                                <span className="text-slate-500 dark:text-[#8E95A5] shrink-0">{k}</span>
                                <div className="flex items-center gap-1.5 min-w-0">
                                  <span className="text-[#24292E] dark:text-[#F0F2F5] truncate">{v}</span>
                                  <button
                                    type="button"
                                    title={`Include ${k}=${v}`}
                                    onClick={() => appendFilter(k, v, 'include')}
                                    className="p-0.5 rounded hover:bg-emerald-500/15 text-slate-400 hover:text-emerald-600 dark:hover:text-[#73BF69] cursor-pointer shrink-0"
                                  >
                                    <PlusCircle className="w-3 h-3" />
                                  </button>
                                  <button
                                    type="button"
                                    title={`Exclude ${k}=${v}`}
                                    onClick={() => appendFilter(k, v, 'exclude')}
                                    className="p-0.5 rounded hover:bg-rose-500/15 text-slate-400 hover:text-rose-500 dark:hover:text-[#F2495C] cursor-pointer shrink-0"
                                  >
                                    <MinusCircle className="w-3 h-3" />
                                  </button>
                                </div>
                              </div>
                            ))}
                          </div>
                        </div>
                      </div>
                    </div>
                  )}
                </div>
              );
            })}
            </div>
          </div>
        )}
      </Panel>
    </div>
  );
}
