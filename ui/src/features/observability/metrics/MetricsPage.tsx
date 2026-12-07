import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import {
  Activity,
  BarChart3,
  Clock,
  Copy,
  Download,
  Eye,
  EyeOff,
  Layers,
  Play,
  Plus,
  RefreshCw,
  Sparkles,
  Table as TableIcon,
  Trash2,
} from 'lucide-react';
import { apiRequest, copyToClipboard } from '../../../api/client';
import type { ListResponse, ObsConnection } from '../../../api/types';
import {
  Badge,
  Button,
  EmptyState,
  PageHeader,
  Panel,
  Select,
  StatCard,
  Table,
} from '../../../components/ui';
import {
  TimeRangePicker,
  resolveTimeBoundsMs,
  type TimeWindow,
} from '../shared/TimeRangePicker';
import { QueryHistoryPopover, useQueryHistory } from '../shared/QueryHistoryPopover';
import { csvEscape, downloadTextFile } from '../shared/export';

interface PromSeries {
  metric: Record<string, string>;
  values: [number, string][];
}

interface TaggedSeries {
  refId: string;
  series: PromSeries;
}

interface MetricQueryRow {
  refId: string;
  expr: string;
  enabled: boolean;
}

interface ParsedSeries {
  key: string;
  refId: string;
  label: string;
  sublabel: string;
  color: string;
  points: { t: number; v: number }[];
  min: number;
  max: number;
  avg: number;
  p95: number;
  last: number;
}

type UnitMode = 'auto' | 'rps' | 'ms' | 's' | 'bytes' | 'pct';
type ChartStyle = 'area' | 'line' | 'bars';
type ScaleMode = 'linear' | 'log';

const PALETTE = [
  '#5794F2',
  '#73BF69',
  '#FF9830',
  '#B877D9',
  '#F2495C',
  '#56D4E8',
  '#FADE2A',
  '#FF780A',
  '#8AB8FF',
  '#96D98D',
];

const REF_LETTERS = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ';

const PRESETS = [
  { label: 'RPS by Pipeline', expr: 'rate(velda_requests_total[5m])' },
  { label: 'P95 Latency', expr: 'histogram_quantile(0.95, sum by (le) (rate(velda_request_duration_seconds_bucket[5m])))' },
  { label: 'P95 TTFB', expr: 'histogram_quantile(0.95, sum by (le) (rate(velda_request_ttfb_seconds_bucket[5m])))' },
  { label: 'Error Rate (4xx/5xx)', expr: 'rate(velda_http_requests_total{status=~"4..|5.."}[5m])' },
  { label: 'Active Streams', expr: 'velda_active_streams' },
  { label: 'Pool Lease Hits', expr: 'rate(velda_pool_lease_hits_total[5m])' },
  { label: 'TLS Handshakes', expr: 'rate(velda_tls_handshakes_total[5m])' },
  { label: 'Bandwidth TX', expr: 'rate(velda_bytes_tx_total[5m])' },
];

const STEP_OPTIONS = [
  { value: 'auto', label: 'Step: Auto' },
  { value: '5s', label: 'Step: 5s' },
  { value: '15s', label: 'Step: 15s' },
  { value: '30s', label: 'Step: 30s' },
  { value: '60s', label: 'Step: 1m' },
  { value: '300s', label: 'Step: 5m' },
] as const;

const PROMQL_FUNCTIONS = [
  'rate',
  'irate',
  'increase',
  'histogram_quantile',
  'sum',
  'avg',
  'max',
  'min',
  'count',
  'topk',
  'bottomk',
  'quantile',
  'deriv',
  'delta',
  'sum by ()',
  'avg by ()',
];

function formatNum(v: number, unit: UnitMode = 'auto'): string {
  if (!Number.isFinite(v)) return '—';
  const abs = Math.abs(v);
  if (unit === 'bytes') {
    if (abs >= 1_073_741_824) return `${(v / 1_073_741_824).toFixed(2)} GiB`;
    if (abs >= 1_048_576) return `${(v / 1_048_576).toFixed(2)} MiB`;
    if (abs >= 1_024) return `${(v / 1_024).toFixed(1)} KiB`;
    return `${v.toFixed(0)} B`;
  }
  if (unit === 's') {
    if (abs === 0) return '0s';
    if (abs < 0.001) return `${(v * 1_000_000).toFixed(0)}µs`;
    if (abs < 1) return `${(v * 1000).toFixed(2)}ms`;
    return `${v.toFixed(2)}s`;
  }
  if (unit === 'ms') {
    if (abs === 0) return '0ms';
    if (abs >= 1000) return `${(v / 1000).toFixed(2)}s`;
    return `${v.toFixed(2)}ms`;
  }
  if (unit === 'pct') {
    return `${v.toFixed(2)}%`;
  }
  const suffix = unit === 'rps' ? '/s' : '';
  if (abs === 0) return `0${suffix}`;
  if (abs >= 1_000_000) return `${(v / 1_000_000).toFixed(2)}M${suffix}`;
  if (abs >= 1_000) return `${(v / 1_000).toFixed(2)}k${suffix}`;
  if (abs >= 10) return `${v.toFixed(1)}${suffix}`;
  if (abs >= 1) return `${v.toFixed(2)}${suffix}`;
  return `${v.toFixed(3)}${suffix}`;
}

function formatTimeAxis(tsSec: number): string {
  const d = new Date(tsSec * 1000);
  return d.toLocaleTimeString([], {
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
    hour12: false,
  });
}

function computeNiceYAxis(
  minVal: number,
  maxVal: number,
  tickCount = 4,
): { minV: number; maxV: number; ticks: number[] } {
  const minV = Math.min(0, minVal);
  const rawSpan = maxVal - minV;
  if (rawSpan <= 0) {
    const step = 1;
    const ticks = Array.from({ length: tickCount + 1 }, (_, i) => minV + i * step);
    return { minV, maxV: minV + tickCount * step, ticks };
  }
  const roughStep = rawSpan / tickCount;
  const pow10 = Math.pow(10, Math.floor(Math.log10(roughStep)));
  const frac = roughStep / pow10;
  const niceFrac = frac <= 1 ? 1 : frac <= 2 ? 2 : frac <= 2.5 ? 2.5 : frac <= 5 ? 5 : 10;
  const step = niceFrac * pow10;
  const niceMax = Math.ceil((maxVal * 1.04) / step) * step;
  const steps = Math.max(2, Math.round((niceMax - minV) / step));
  const ticks = Array.from({ length: steps + 1 }, (_, i) =>
    Number((minV + i * step).toPrecision(12)),
  );
  return { minV, maxV: minV + steps * step, ticks };
}

function buildSeriesLabels(series: PromSeries[]): { label: string; sublabel: string }[] {
  const keyValues = new Map<string, Set<string>>();
  for (const s of series) {
    for (const [k, v] of Object.entries(s.metric)) {
      if (k === '__name__') continue;
      let set = keyValues.get(k);
      if (!set) {
        set = new Set();
        keyValues.set(k, set);
      }
      set.add(v);
    }
  }

  const varyingKeys = new Set<string>();
  for (const [k, set] of keyValues.entries()) {
    if (set.size > 1) varyingKeys.add(k);
  }

  const infraKeys = new Set([
    '__name__',
    'cluster',
    'service',
    'job',
    'instance',
    'exported_instance',
  ]);

  return series.map((s) => {
    const m = s.metric;
    const name = m.__name__ || '';
    const method = m.method;
    const route = m.route || m.path;
    const status = m.status;
    if (method && route) {
      return {
        label: `${method} ${route}${status ? ` [${status}]` : ''}`,
        sublabel: m.exported_instance || m.instance || m.job || '',
      };
    }

    const diffPairs = Object.entries(m)
      .filter(([k]) => varyingKeys.has(k))
      .sort(([a], [b]) => a.localeCompare(b))
      .map(([k, v]) => `${k}="${v}"`);

    if (diffPairs.length > 0) {
      return {
        label: diffPairs.join(', '),
        sublabel: [name, m.exported_instance || m.service || m.job].filter(Boolean).join(' · '),
      };
    }

    const domainPairs = Object.entries(m)
      .filter(([k]) => !infraKeys.has(k))
      .sort(([a], [b]) => a.localeCompare(b))
      .map(([k, v]) => `${k}="${v}"`);

    if (domainPairs.length > 0) {
      return {
        label: name ? `${name}{${domainPairs.join(', ')}}` : domainPairs.join(', '),
        sublabel: m.exported_instance || m.instance || m.job || '',
      };
    }

    const fallback = Object.entries(m)
      .filter(([k]) => k !== '__name__')
      .map(([k, v]) => `${k}="${v}"`);
    return {
      label: name || (fallback.length ? fallback.join(', ') : 'value'),
      sublabel: m.exported_instance || m.instance || m.job || '',
    };
  });
}

function inferMetricKind(name: string): { label: string; color: string } {
  if (name.endsWith('_bucket') || name.endsWith('_count') || name.endsWith('_sum')) {
    return { label: 'histogram', color: 'text-purple-600 dark:text-[#CA95E5]' };
  }
  if (name.endsWith('_total')) {
    return { label: 'counter', color: 'text-amber-600 dark:text-[#FF9830]' };
  }
  return { label: 'gauge', color: 'text-emerald-600 dark:text-[#73BF69]' };
}

function extractTokenAtCursor(
  text: string,
  cursor: number,
): { token: string; start: number; end: number } {
  const safeCursor = Math.max(0, Math.min(cursor, text.length));
  const left = text.slice(0, safeCursor);
  const m = left.match(/[a-zA-Z_:][a-zA-Z0-9_:]*$/);
  const start = m ? safeCursor - m[0].length : safeCursor;
  return { token: m ? m[0] : '', start, end: safeCursor };
}

function percentile(vals: number[], p: number): number {
  if (vals.length === 0) return 0;
  const sorted = [...vals].sort((a, b) => a - b);
  return sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * p))];
}

export function MetricsPage() {
  const { t } = useTranslation();
  const [conns, setConns] = useState<ObsConnection[]>([]);
  const [connId, setConnId] = useState('');
  const [queries, setQueries] = useState<MetricQueryRow[]>([
    { refId: 'A', expr: PRESETS[0].expr, enabled: true },
  ]);
  const [activeRefId, setActiveRefId] = useState('A');
  const activeConn = useMemo(() => conns.find((c) => c.id === connId), [conns, connId]);
  const queryLangBadge = activeConn?.provider === 'victoriametrics' ? 'MetricsQL' : 'PromQL';

  const [timeWindow, setTimeWindow] = useState<TimeWindow>({ mode: 'relative', rangeMins: 15 });
  const [stepOverride, setStepOverride] = useState('auto');
  const [refreshSec, setRefreshSec] = useState(0);
  const [chartStyle, setChartStyle] = useState<ChartStyle>('area');
  const [stacked, setStacked] = useState(false);
  const [scaleMode, setScaleMode] = useState<ScaleMode>('linear');
  const [unitMode, setUnitMode] = useState<UnitMode>('auto');
  const [viewMode, setViewMode] = useState<'graph' | 'table'>('graph');
  const [rawSeries, setRawSeries] = useState<TaggedSeries[]>([]);
  const [hiddenKeys, setHiddenKeys] = useState<Record<string, boolean>>({});
  const [metricNames, setMetricNames] = useState<string[]>([]);

  const [acRefId, setAcRefId] = useState<string | null>(null);
  const [acIdx, setAcIdx] = useState(0);
  const [cursorPos, setCursorPos] = useState(0);
  const queryListRef = useRef<HTMLDivElement>(null);
  const inputRefs = useRef<Record<string, HTMLInputElement | null>>({});

  const [loading, setLoading] = useState(false);
  const [lastExecMs, setLastExecMs] = useState<number | null>(null);
  const [hoverXRatio, setHoverXRatio] = useState<number | null>(null);
  const [brushStart, setBrushStart] = useState<number | null>(null);
  const [brushEnd, setBrushEnd] = useState<number | null>(null);
  const [chartWidth, setChartWidth] = useState(960);
  const chartBoxRef = useRef<HTMLDivElement>(null);
  const svgRef = useRef<SVGSVGElement>(null);

  const history = useQueryHistory('velda_obs_metrics_history_v1');

  useEffect(() => {
    const onDocDown = (e: MouseEvent) => {
      if (queryListRef.current && !queryListRef.current.contains(e.target as Node)) {
        setAcRefId(null);
      }
    };
    window.addEventListener('mousedown', onDocDown);
    return () => window.removeEventListener('mousedown', onDocDown);
  }, []);

  const activeAcQuery = useMemo(
    () => queries.find((q) => q.refId === acRefId)?.expr ?? '',
    [queries, acRefId],
  );
  const tokenSpan = useMemo(
    () => extractTokenAtCursor(activeAcQuery, cursorPos),
    [activeAcQuery, cursorPos],
  );

  const suggestions = useMemo(() => {
    if (!acRefId) return [];
    const needle = tokenSpan.token.toLowerCase();
    const matchedMetrics = (
      needle ? metricNames.filter((n) => n.toLowerCase().includes(needle)) : metricNames
    )
      .slice(0, 12)
      .map((name) => {
        const meta = inferMetricKind(name);
        return { value: name, badge: meta.label, badgeClass: meta.color };
      });
    const matchedFuncs = needle
      ? PROMQL_FUNCTIONS.filter((f) => f.startsWith(needle) && f !== needle).map((fn) => ({
          value: fn.endsWith('()') ? fn : `${fn}(`,
          badge: 'func',
          badgeClass: 'text-[#3871DC] dark:text-[#73A7FF]',
        }))
      : [];
    return [...matchedMetrics, ...matchedFuncs].slice(0, 12);
  }, [acRefId, metricNames, tokenSpan.token]);

  const applySuggestion = (refId: string, suggestionValue: string) => {
    const row = queries.find((q) => q.refId === refId);
    if (!row) return;
    const span = extractTokenAtCursor(row.expr, cursorPos);
    const before = row.expr.slice(0, span.start);
    const after = row.expr.slice(span.end);
    const nextExpr = `${before}${suggestionValue}${after}`;
    const nextCursor = before.length + suggestionValue.length;
    setQueries((prev) => prev.map((q) => (q.refId === refId ? { ...q, expr: nextExpr } : q)));
    setCursorPos(nextCursor);
    setAcRefId(null);
    setAcIdx(0);
    requestAnimationFrame(() => {
      const inp = inputRefs.current[refId];
      if (inp) {
        inp.focus();
        inp.setSelectionRange(nextCursor, nextCursor);
      }
    });
  };

  useEffect(() => {
    const el = chartBoxRef.current;
    if (!el) return;
    const sync = () => {
      const next = Math.max(360, Math.floor(el.clientWidth));
      setChartWidth((prev) => (prev === next ? prev : next));
    };
    sync();
    const ro = new ResizeObserver(sync);
    ro.observe(el);
    return () => ro.disconnect();
  }, [viewMode, rawSeries.length]);

  useEffect(() => {
    apiRequest<ListResponse<ObsConnection>>('/api/v1/obs/connections?signal=metrics')
      .then((res) => {
        const list = res.items ?? [];
        setConns(list);
        if (list.length > 0) {
          const def = list.find((c) => c.is_default) ?? list[0];
          setConnId(def.id);
        }
      })
      .catch(() => {});
  }, []);

  useEffect(() => {
    if (!connId) return;
    apiRequest<{ data?: string[] }>(
      `/api/v1/obs/metrics/names?connection_id=${encodeURIComponent(connId)}`,
    )
      .then((res) => {
        const all = (res.data ?? []).sort((a, b) => {
          const aV = a.startsWith('velda_') ? 0 : 1;
          const bV = b.startsWith('velda_') ? 0 : 1;
          return aV !== bV ? aV - bV : a.localeCompare(b);
        });
        setMetricNames(all);
      })
      .catch(() => setMetricNames([]));
  }, [connId]);

  const runQueries = useCallback(
    async (overrideQueries?: MetricQueryRow[], overrideWindow?: TimeWindow) => {
      if (!connId) return;
      const list = (overrideQueries ?? queries).filter((q) => q.enabled && q.expr.trim() !== '');
      if (list.length === 0) {
        setRawSeries([]);
        return;
      }
      const win = overrideWindow ?? timeWindow;
      const { startMs, endMs } = resolveTimeBoundsMs(win);
      const start = Math.floor(startMs / 1000);
      const end = Math.floor(endMs / 1000);
      const spanSec = Math.max(10, end - start);
      const step = stepOverride === 'auto' ? `${Math.max(5, Math.floor(spanSec / 120))}s` : stepOverride;

      setLoading(true);
      const t0 = performance.now();
      try {
        const results = await Promise.all(
          list.map(async (q) => {
            const res = await apiRequest<{ data?: { result?: PromSeries[] } }>(
              '/api/v1/obs/metrics/query',
              {
                method: 'POST',
                body: {
                  connection_id: connId,
                  query: q.expr.trim(),
                  start: String(start),
                  end: String(end),
                  step,
                },
              },
            );
            history.record(q.expr.trim());
            return (res.data?.result ?? []).map((series) => ({ refId: q.refId, series }));
          }),
        );
        setRawSeries(results.flat());
        setLastExecMs(Math.round(performance.now() - t0));
      } catch (err) {
        toast.error(err instanceof Error ? err.message : 'PromQL query failed');
      } finally {
        setLoading(false);
      }
    },
    [connId, queries, timeWindow, stepOverride],
  );

  useEffect(() => {
    if (connId) void runQueries();
  }, [connId, timeWindow, stepOverride]);

  useEffect(() => {
    if (!connId || refreshSec <= 0) return;
    const id = setInterval(() => void runQueries(), refreshSec * 1000);
    return () => clearInterval(id);
  }, [connId, refreshSec, runQueries]);

  const parsed: ParsedSeries[] = useMemo(() => {
    const labels = buildSeriesLabels(rawSeries.map((r) => r.series));
    const multiQuery = queries.filter((q) => q.enabled && q.expr.trim()).length > 1;
    return rawSeries.map((item, idx) => {
      const points = item.series.values
        .map(([t, v]) => ({ t, v: Number(v) }))
        .filter((p) => Number.isFinite(p.v));
      const vals = points.map((p) => p.v);
      const min = vals.length ? Math.min(...vals) : 0;
      const max = vals.length ? Math.max(...vals) : 0;
      const avg = vals.length ? vals.reduce((a, b) => a + b, 0) / vals.length : 0;
      const p95 = percentile(vals, 0.95);
      const last = vals.length ? vals[vals.length - 1] : 0;
      const { label, sublabel } = labels[idx];
      return {
        key: `${item.refId}:${JSON.stringify(item.series.metric) || idx}`,
        refId: item.refId,
        label: multiQuery ? `[${item.refId}] ${label}` : label,
        sublabel,
        color: PALETTE[idx % PALETTE.length],
        points,
        min,
        max,
        avg,
        p95,
        last,
      };
    });
  }, [rawSeries, queries]);

  const visibleSeries = useMemo(
    () => parsed.filter((s) => !hiddenKeys[s.key] && s.points.length > 0),
    [parsed, hiddenKeys],
  );

  const stackedData = useMemo(() => {
    if (!stacked || scaleMode === 'log' || visibleSeries.length <= 1) return null;
    const timeSet = new Set<number>();
    for (const s of visibleSeries) {
      for (const p of s.points) timeSet.add(p.t);
    }
    const times = Array.from(timeSet).sort((a, b) => a - b);
    const valMaps = visibleSeries.map((s) => new Map(s.points.map((p) => [p.t, Math.max(0, p.v)])));
    const layers = visibleSeries.map(() => [] as { t: number; y0: number; y1: number; v: number }[]);
    let maxTotal = 0;
    for (const t of times) {
      let acc = 0;
      for (let i = 0; i < visibleSeries.length; i++) {
        const v = valMaps[i].get(t) ?? 0;
        layers[i].push({ t, y0: acc, y1: acc + v, v });
        acc += v;
      }
      if (acc > maxTotal) maxTotal = acc;
    }
    return { times, layers, maxTotal };
  }, [stacked, scaleMode, visibleSeries]);

  const summary = useMemo(() => {
    if (visibleSeries.length === 0) return { totalLast: 0, peak: 0, avg: 0 };
    const totalLast = visibleSeries.reduce((acc, s) => acc + s.last, 0);
    const peak = stackedData
      ? stackedData.maxTotal
      : Math.max(...visibleSeries.map((s) => s.max));
    const avg = visibleSeries.reduce((acc, s) => acc + s.avg, 0) / visibleSeries.length;
    return { totalLast, peak, avg };
  }, [visibleSeries, stackedData]);

  const toggleSeries = (key: string) => {
    setHiddenKeys((prev) => ({ ...prev, [key]: !prev[key] }));
  };

  const soloSeries = (key: string) => {
    const othersHidden = parsed.every((s) => s.key === key || hiddenKeys[s.key]);
    if (othersHidden) {
      setHiddenKeys({});
    } else {
      const next: Record<string, boolean> = {};
      for (const s of parsed) {
        if (s.key !== key) next[s.key] = true;
      }
      setHiddenKeys(next);
    }
  };

  const chartBounds = useMemo(() => {
    const allPts = visibleSeries.flatMap((s) => s.points);
    if (allPts.length === 0) return null;
    const minT = Math.min(...allPts.map((p) => p.t));
    const maxT = Math.max(...allPts.map((p) => p.t));
    if (scaleMode === 'log') {
      const positives = allPts.map((p) => p.v).filter((v) => v > 0);
      const rawMin = positives.length ? Math.min(...positives) : 0.001;
      const rawMax = positives.length ? Math.max(...positives) : 1;
      const minExp = Math.floor(Math.log10(rawMin));
      const maxExp = Math.max(minExp + 1, Math.ceil(Math.log10(rawMax)));
      const ticks: number[] = [];
      for (let e = minExp; e <= maxExp; e++) ticks.push(Math.pow(10, e));
      return {
        minT,
        maxT: maxT > minT ? maxT : minT + 1,
        minV: Math.pow(10, minExp),
        maxV: Math.pow(10, maxExp),
        minExp,
        maxExp,
        yTicks: ticks,
      };
    }
    const rawMin = stackedData ? 0 : Math.min(...allPts.map((p) => p.v));
    const rawMax = stackedData ? stackedData.maxTotal : Math.max(...allPts.map((p) => p.v));
    const yAxis = computeNiceYAxis(rawMin, rawMax, 4);
    return {
      minT,
      maxT: maxT > minT ? maxT : minT + 1,
      minV: yAxis.minV,
      maxV: yAxis.maxV,
      minExp: 0,
      maxExp: 1,
      yTicks: yAxis.ticks,
    };
  }, [visibleSeries, stackedData, scaleMode]);

  const hoverSnapshot = useMemo(() => {
    if (hoverXRatio === null || !chartBounds || visibleSeries.length === 0) return null;
    const targetT = chartBounds.minT + hoverXRatio * (chartBounds.maxT - chartBounds.minT);
    const rows = visibleSeries
      .map((s) => {
        let best = s.points[0];
        let bestDist = Math.abs(best.t - targetT);
        for (const p of s.points) {
          const d = Math.abs(p.t - targetT);
          if (d < bestDist) {
            best = p;
            bestDist = d;
          }
        }
        return { key: s.key, label: s.label, color: s.color, t: best.t, v: best.v };
      })
      .sort((a, b) => b.v - a.v);
    return { t: rows[0]?.t ?? targetT, rows };
  }, [hoverXRatio, chartBounds, visibleSeries]);

  const W = chartWidth;
  const H = 296;
  const PAD_L = 62;
  const PAD_R = 20;
  const PAD_T = 18;
  const PAD_B = 30;
  const plotW = Math.max(100, W - PAD_L - PAD_R);
  const plotH = H - PAD_T - PAD_B;
  const xTickFractions = useMemo(() => {
    const count = W >= 1100 ? 6 : W >= 720 ? 5 : 4;
    return Array.from({ length: count + 1 }, (_, i) => i / count);
  }, [W]);

  const mapX = (t: number) =>
    chartBounds
      ? PAD_L + ((t - chartBounds.minT) / (chartBounds.maxT - chartBounds.minT)) * plotW
      : PAD_L;

  const mapY = (v: number) => {
    if (!chartBounds) return PAD_T;
    if (scaleMode === 'log') {
      const clamped = Math.max(chartBounds.minV, v);
      const frac =
        (Math.log10(clamped) - chartBounds.minExp) /
        Math.max(1e-6, chartBounds.maxExp - chartBounds.minExp);
      return PAD_T + plotH - Math.max(0, Math.min(1, frac)) * plotH;
    }
    return (
      PAD_T +
      plotH -
      ((v - chartBounds.minV) / Math.max(1e-9, chartBounds.maxV - chartBounds.minV)) * plotH
    );
  };

  const addQueryRow = () => {
    const used = new Set(queries.map((q) => q.refId));
    const nextRef =
      REF_LETTERS.split('').find((ch) => !used.has(ch)) ?? `Q${queries.length + 1}`;
    setQueries((prev) => [...prev, { refId: nextRef, expr: '', enabled: true }]);
    setActiveRefId(nextRef);
    requestAnimationFrame(() => inputRefs.current[nextRef]?.focus());
  };

  const duplicateQueryRow = (row: MetricQueryRow) => {
    const used = new Set(queries.map((q) => q.refId));
    const nextRef =
      REF_LETTERS.split('').find((ch) => !used.has(ch)) ?? `Q${queries.length + 1}`;
    setQueries((prev) => [...prev, { refId: nextRef, expr: row.expr, enabled: true }]);
    setActiveRefId(nextRef);
  };

  const removeQueryRow = (refId: string) => {
    if (queries.length <= 1) return;
    const next = queries.filter((q) => q.refId !== refId);
    setQueries(next);
    if (activeRefId === refId) setActiveRefId(next[0].refId);
    void runQueries(next);
  };

  const applyPreset = (expr: string) => {
    const targetRef = queries.some((q) => q.refId === activeRefId)
      ? activeRefId
      : queries[0].refId;
    const next = queries.map((q) =>
      q.refId === targetRef ? { ...q, expr, enabled: true } : q,
    );
    setQueries(next);
    setHiddenKeys({});
    setAcRefId(null);
    void runQueries(next);
  };

  const exportCsv = () => {
    if (visibleSeries.length === 0) return;
    const rows = ['query_ref,series,timestamp_iso,value'];
    for (const s of visibleSeries) {
      for (const p of s.points) {
        rows.push(
          [s.refId, s.label, new Date(p.t * 1000).toISOString(), p.v].map(csvEscape).join(','),
        );
      }
    }
    downloadTextFile(`velda-metrics-${Date.now()}.csv`, rows.join('\n'), 'text/csv;charset=utf-8');
    toast.success('Exported CSV');
  };

  const exportJson = () => {
    if (visibleSeries.length === 0) return;
    downloadTextFile(
      `velda-metrics-${Date.now()}.json`,
      JSON.stringify(
        {
          queries: queries.filter((q) => q.enabled),
          series: visibleSeries.map((s) => ({
            refId: s.refId,
            label: s.label,
            stats: { min: s.min, avg: s.avg, p95: s.p95, max: s.max, last: s.last },
            points: s.points,
          })),
        },
        null,
        2,
      ),
      'application/json;charset=utf-8',
    );
    toast.success('Exported JSON');
  };

  const activeQueryExpr =
    queries.find((q) => q.refId === activeRefId)?.expr ?? queries[0]?.expr ?? '';

  return (
    <div className="space-y-4">
      <PageHeader
        title={t('pages.metrics.title')}
        subtitle={t('pages.metrics.subtitle')}
        actions={
          <div className="flex flex-wrap items-center gap-2">
            <Select className="w-44" value={connId} onChange={(e) => setConnId(e.target.value)}>
              <option value="">Select Metrics Source…</option>
              {conns.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
            </Select>
            <Select
              className="w-28"
              value={stepOverride}
              onChange={(e) => setStepOverride(e.target.value)}
            >
              {STEP_OPTIONS.map((opt) => (
                <option key={opt.value} value={opt.value}>
                  {opt.label}
                </option>
              ))}
            </Select>
            <Select
              className="w-28"
              value={String(refreshSec)}
              onChange={(e) => setRefreshSec(Number(e.target.value))}
            >
              <option value="0">Auto: Off</option>
              <option value="5">Every 5s</option>
              <option value="10">Every 10s</option>
              <option value="30">Every 30s</option>
            </Select>
            <QueryHistoryPopover
              entries={history.entries}
              onSelect={applyPreset}
              onToggleStar={history.toggleStar}
              onRemove={history.remove}
              onClear={history.clearUnstarred}
            />
            <Button variant="primary" onClick={() => void runQueries()} disabled={loading}>
              <Play className="w-3.5 h-3.5" /> {loading ? 'Running…' : 'Run Queries'}
            </Button>
          </div>
        }
      />

      {/* Multi-Query Bar + Time Range + Presets */}
      <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] p-3.5 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <span className="rounded bg-[#FF780A]/15 text-[#FF780A] dark:text-[#FF9830] px-2 py-1 text-[11px] font-semibold mono">
              {queryLangBadge}
            </span>
            <Button type="button" size="sm" variant="secondary" onClick={addQueryRow}>
              <Plus className="w-3.5 h-3.5" /> Add Query
            </Button>
          </div>

          <TimeRangePicker
            value={timeWindow}
            onChange={(next) => {
              setTimeWindow(next);
            }}
          />
        </div>

        <div ref={queryListRef} className="space-y-2">
          {queries.map((row) => {
            const isActiveRow = activeRefId === row.refId;
            return (
              <div
                key={row.refId}
                className={`flex items-center gap-2 rounded border p-1.5 transition-colors ${
                  isActiveRow
                    ? 'border-[var(--velda-accent)]/50 dark:border-[var(--velda-accent-dark)]/50 bg-slate-50/70 dark:bg-[#141619]'
                    : 'border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#16191F]'
                } ${!row.enabled ? 'opacity-55' : ''}`}
              >
                <span className="w-6 h-6 rounded bg-[var(--velda-accent-soft)] text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)] flex items-center justify-center mono text-xs font-bold shrink-0">
                  {row.refId}
                </span>

                <div className="relative flex-1 min-w-0">
                  <input
                    ref={(el) => {
                      inputRefs.current[row.refId] = el;
                    }}
                    type="text"
                    className="w-full rounded border border-[#DCE1E7] bg-white px-2.5 py-1.5 text-[13px] mono text-[#24292E] placeholder:text-slate-400 focus:border-[var(--velda-accent)] focus:outline-none focus:ring-2 focus:ring-[var(--velda-accent-ring)] dark:border-[#2C3235] dark:bg-[#111217] dark:text-[#CCCCDC] dark:placeholder:text-[#6E7687] dark:focus:border-[var(--velda-accent-dark)]"
                    value={row.expr}
                    onFocus={(e) => {
                      setActiveRefId(row.refId);
                      setCursorPos(e.currentTarget.selectionStart ?? row.expr.length);
                    }}
                    onChange={(e) => {
                      const val = e.target.value;
                      const pos = e.target.selectionStart ?? val.length;
                      setQueries((prev) =>
                        prev.map((q) => (q.refId === row.refId ? { ...q, expr: val } : q)),
                      );
                      setActiveRefId(row.refId);
                      setCursorPos(pos);
                      setAcIdx(0);
                      setAcRefId(row.refId);
                    }}
                    onClick={(e) => {
                      const pos = e.currentTarget.selectionStart ?? row.expr.length;
                      setActiveRefId(row.refId);
                      setCursorPos(pos);
                      if (
                        row.expr.trim() === '' ||
                        extractTokenAtCursor(row.expr, pos).token.length > 0
                      ) {
                        setAcRefId(row.refId);
                      }
                    }}
                    onKeyDown={(e) => {
                      if (acRefId === row.refId && suggestions.length > 0) {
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
                          applySuggestion(
                            row.refId,
                            suggestions[Math.min(acIdx, suggestions.length - 1)].value,
                          );
                          return;
                        }
                        if (e.key === 'Escape') {
                          e.preventDefault();
                          setAcRefId(null);
                          return;
                        }
                      }
                      if (e.key === ' ' && e.ctrlKey) {
                        e.preventDefault();
                        setCursorPos(e.currentTarget.selectionStart ?? row.expr.length);
                        setAcIdx(0);
                        setAcRefId(row.refId);
                        return;
                      }
                      if (e.key === 'Enter') {
                        setAcRefId(null);
                        void runQueries();
                      }
                    }}
                    placeholder="Type a Velda metric or PromQL (Ctrl+Space for suggestions)…"
                  />

                  {acRefId === row.refId && suggestions.length > 0 && (
                    <div className="absolute left-0 right-0 top-full mt-1 z-40 max-h-64 overflow-y-auto rounded-lg border border-[#DCE1E7] dark:border-[#30363D] bg-white dark:bg-[#181B1F] p-1 shadow-xl shadow-black/15 dark:shadow-black/60">
                      {suggestions.map((s, idx) => (
                        <button
                          key={`${s.value}-${idx}`}
                          type="button"
                          onMouseEnter={() => setAcIdx(idx)}
                          onMouseDown={(e) => {
                            e.preventDefault();
                            applySuggestion(row.refId, s.value);
                          }}
                          className={`w-full flex items-center justify-between gap-3 rounded-md px-2.5 py-1.5 text-left text-[12px] mono transition-colors cursor-pointer ${
                            idx === acIdx
                              ? 'bg-[var(--velda-accent-soft)] text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]'
                              : 'text-[#24292E] dark:text-[#D8DEE9] hover:bg-slate-100 dark:hover:bg-[#22252B]'
                          }`}
                        >
                          <span className="truncate">{s.value}</span>
                          <span className={`text-[10.5px] shrink-0 ${s.badgeClass}`}>
                            {s.badge}
                          </span>
                        </button>
                      ))}
                    </div>
                  )}
                </div>

                <div className="flex items-center gap-1 shrink-0">
                  <button
                    type="button"
                    title={row.enabled ? 'Disable query' : 'Enable query'}
                    onClick={() => {
                      const next = queries.map((q) =>
                        q.refId === row.refId ? { ...q, enabled: !q.enabled } : q,
                      );
                      setQueries(next);
                      void runQueries(next);
                    }}
                    className="p-1.5 rounded text-slate-400 hover:bg-slate-200/70 dark:hover:bg-[#22252B] hover:text-slate-700 dark:hover:text-[#F0F2F5] cursor-pointer"
                  >
                    {row.enabled ? <Eye className="w-3.5 h-3.5" /> : <EyeOff className="w-3.5 h-3.5" />}
                  </button>
                  <button
                    type="button"
                    title="Duplicate query"
                    onClick={() => duplicateQueryRow(row)}
                    className="p-1.5 rounded text-slate-400 hover:bg-slate-200/70 dark:hover:bg-[#22252B] hover:text-slate-700 dark:hover:text-[#F0F2F5] cursor-pointer"
                  >
                    <Copy className="w-3.5 h-3.5" />
                  </button>
                  {queries.length > 1 && (
                    <button
                      type="button"
                      title="Remove query"
                      onClick={() => removeQueryRow(row.refId)}
                      className="p-1.5 rounded text-slate-400 hover:bg-rose-500/15 hover:text-rose-500 cursor-pointer"
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                    </button>
                  )}
                </div>
              </div>
            );
          })}
        </div>

        <div className="flex flex-wrap items-center justify-between gap-2 pt-1 border-t border-slate-100 dark:border-[#242830]">
          <div className="flex flex-wrap items-center gap-1.5">
            <span className="text-[11px] text-slate-400 dark:text-[#6E7687] mr-0.5 flex items-center gap-1">
              <Sparkles className="w-3 h-3" /> Presets (→ {activeRefId}):
            </span>
            {PRESETS.map((p) => (
              <button
                key={p.label}
                type="button"
                onClick={() => applyPreset(p.expr)}
                className={`px-2 py-0.5 rounded text-[11px] font-medium border transition-colors cursor-pointer ${
                  activeQueryExpr.trim() === p.expr
                    ? 'border-[var(--velda-accent)] dark:border-[var(--velda-accent-dark)] bg-[var(--velda-accent-soft)] text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]'
                    : 'border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] text-slate-600 dark:text-[#A5AEBE] hover:border-[var(--velda-accent)] dark:hover:border-[var(--velda-accent-dark)]'
                }`}
              >
                {p.label}
              </button>
            ))}
          </div>

          <button
            type="button"
            onClick={async () => {
              if (await copyToClipboard(activeQueryExpr)) toast.success('Copied query');
            }}
            className="text-[11px] text-slate-400 hover:text-[var(--velda-accent)] dark:hover:text-[var(--velda-accent-dark)] inline-flex items-center gap-1 cursor-pointer"
          >
            <Copy className="w-3 h-3" /> Copy {activeRefId}
          </button>
        </div>
      </div>

      {/* KPI Strip */}
      <div className="grid grid-cols-2 lg:grid-cols-4 gap-3">
        <StatCard
          label="Active Series"
          value={`${visibleSeries.length} / ${parsed.length}`}
          sub={lastExecMs !== null ? `query time ${lastExecMs}ms` : 'ready'}
          tone="blue"
        />
        <StatCard
          label="Total Latest"
          value={formatNum(summary.totalLast, unitMode)}
          sub="sum of latest values"
          tone="green"
        />
        <StatCard
          label="Peak Value"
          value={formatNum(summary.peak, unitMode)}
          sub={stacked ? 'stacked peak' : `last ${timeWindow.rangeMins}m`}
          tone="amber"
        />
        <StatCard
          label="Series Average"
          value={formatNum(summary.avg, unitMode)}
          sub={refreshSec > 0 ? `auto-refresh ${refreshSec}s` : 'manual refresh'}
          tone="neutral"
        />
      </div>

      {/* Main Chart / Table Panel */}
      <Panel
        title="Time Series Visualization"
        subtitle={queries
          .filter((q) => q.enabled && q.expr.trim())
          .map((q) => `${q.refId}: ${q.expr}`)
          .join('  |  ')}
        actions={
          <div className="flex flex-wrap items-center gap-1.5">
            {timeWindow.mode === 'absolute' && (
              <Button
                size="sm"
                variant="primary"
                onClick={() => setTimeWindow({ mode: 'relative', rangeMins: 15 })}
              >
                Reset Zoom
              </Button>
            )}

            <Select
              className="w-24 py-1 text-[11px]"
              value={unitMode}
              onChange={(e) => setUnitMode(e.target.value as UnitMode)}
            >
              <option value="auto">Unit: Auto</option>
              <option value="rps">Unit: req/s</option>
              <option value="s">Unit: sec</option>
              <option value="ms">Unit: ms</option>
              <option value="bytes">Unit: Bytes</option>
              <option value="pct">Unit: %</option>
            </Select>

            {viewMode === 'graph' && (
              <>
                <div className="inline-flex rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#111217] p-0.5 text-[11px]">
                  {(['area', 'line', 'bars'] as const).map((style) => (
                    <button
                      key={style}
                      type="button"
                      onClick={() => setChartStyle(style)}
                      className={`px-2 py-0.5 rounded capitalize cursor-pointer ${
                        chartStyle === style
                          ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white'
                          : 'text-slate-500 dark:text-[#8E95A5]'
                      }`}
                    >
                      {style}
                    </button>
                  ))}
                </div>

                <Button
                  size="sm"
                  variant={stacked ? 'primary' : 'ghost'}
                  onClick={() => {
                    if (!stacked) setScaleMode('linear');
                    setStacked((v) => !v);
                  }}
                  title="Stack series"
                >
                  <Layers className="w-3 h-3" /> Stack
                </Button>

                <Button
                  size="sm"
                  variant={scaleMode === 'log' ? 'primary' : 'ghost'}
                  onClick={() => {
                    const next = scaleMode === 'log' ? 'linear' : 'log';
                    if (next === 'log') setStacked(false);
                    setScaleMode(next);
                  }}
                  title="Toggle logarithmic Y-axis"
                >
                  Log
                </Button>
              </>
            )}

            <div className="inline-flex rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#111217] p-0.5">
              <button
                type="button"
                onClick={() => setViewMode('graph')}
                className={`inline-flex items-center gap-1 px-2 py-0.5 rounded text-[11px] cursor-pointer ${
                  viewMode === 'graph'
                    ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white'
                    : 'text-slate-500 dark:text-[#8E95A5]'
                }`}
              >
                <BarChart3 className="w-3 h-3" /> Graph
              </button>
              <button
                type="button"
                onClick={() => setViewMode('table')}
                className={`inline-flex items-center gap-1 px-2 py-0.5 rounded text-[11px] cursor-pointer ${
                  viewMode === 'table'
                    ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white'
                    : 'text-slate-500 dark:text-[#8E95A5]'
                }`}
              >
                <TableIcon className="w-3 h-3" /> Table
              </button>
            </div>

            <Button size="sm" variant="ghost" onClick={exportCsv} disabled={visibleSeries.length === 0} title="Export CSV">
              <Download className="w-3 h-3" /> CSV
            </Button>
            <Button size="sm" variant="ghost" onClick={exportJson} disabled={visibleSeries.length === 0} title="Export JSON">
              JSON
            </Button>
            <Button size="sm" variant="ghost" onClick={() => void runQueries()} disabled={loading}>
              <RefreshCw className={`w-3.5 h-3.5 ${loading ? 'animate-spin' : ''}`} />
            </Button>
          </div>
        }
      >
        {!chartBounds || visibleSeries.length === 0 ? (
          <EmptyState
            icon={<Activity className="w-5 h-5" />}
            title="No data points returned"
            description="Adjust your PromQL expression, expand the time range, or verify the Prometheus data source."
          />
        ) : viewMode === 'graph' ? (
          <div className="space-y-4">
            <div
              ref={chartBoxRef}
              className="relative w-full overflow-hidden rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/70 dark:bg-[#111217]"
            >
              <svg
                ref={svgRef}
                width={W}
                height={H}
                viewBox={`0 0 ${W} ${H}`}
                className="block w-full h-74 select-none cursor-crosshair"
                onMouseDown={(e) => {
                  const rect = svgRef.current?.getBoundingClientRect();
                  if (!rect || rect.width <= 0) return;
                  const ratio = Math.max(0, Math.min(1, (e.clientX - rect.left - PAD_L) / plotW));
                  setBrushStart(ratio);
                  setBrushEnd(ratio);
                }}
                onMouseMove={(e) => {
                  const rect = svgRef.current?.getBoundingClientRect();
                  if (!rect || rect.width <= 0) return;
                  const svgX = e.clientX - rect.left;
                  const ratio = (svgX - PAD_L) / plotW;
                  if (brushStart !== null) {
                    setBrushEnd(Math.max(0, Math.min(1, ratio)));
                  }
                  if (ratio >= 0 && ratio <= 1) setHoverXRatio(ratio);
                  else setHoverXRatio(null);
                }}
                onMouseUp={() => {
                  if (brushStart !== null && brushEnd !== null && chartBounds) {
                    const lo = Math.min(brushStart, brushEnd);
                    const hi = Math.max(brushStart, brushEnd);
                    if (hi - lo > 0.03) {
                      const span = chartBounds.maxT - chartBounds.minT;
                      const fromMs = Math.round((chartBounds.minT + lo * span) * 1000);
                      const toMs = Math.round((chartBounds.minT + hi * span) * 1000);
                      const nextWin: TimeWindow = {
                        mode: 'absolute',
                        rangeMins: Math.max(1, Math.round((toMs - fromMs) / 60_000)),
                        fromMs,
                        toMs,
                      };
                      setTimeWindow(nextWin);
                      void runQueries(undefined, nextWin);
                    }
                  }
                  setBrushStart(null);
                  setBrushEnd(null);
                }}
                onMouseLeave={() => {
                  setHoverXRatio(null);
                  setBrushStart(null);
                  setBrushEnd(null);
                }}
              >
                <defs>
                  {visibleSeries.map((s, idx) => (
                    <linearGradient
                      key={s.key}
                      id={`velda-area-${idx}`}
                      x1="0"
                      y1="0"
                      x2="0"
                      y2="1"
                    >
                      <stop offset="0%" stopColor={s.color} stopOpacity={stacked ? '0.52' : '0.24'} />
                      <stop offset="100%" stopColor={s.color} stopOpacity={stacked ? '0.18' : '0.01'} />
                    </linearGradient>
                  ))}
                </defs>

                {chartBounds.yTicks.map((val, idx) => {
                  const y = mapY(val);
                  return (
                    <g key={val}>
                      <line
                        x1={PAD_L}
                        x2={W - PAD_R}
                        y1={y}
                        y2={y}
                        stroke="currentColor"
                        strokeOpacity={idx === 0 ? 0.16 : 0.09}
                        strokeDasharray={idx === 0 ? undefined : '3 3'}
                      />
                      <text
                        x={PAD_L - 10}
                        y={y + 3.5}
                        textAnchor="end"
                        className="fill-slate-400 dark:fill-[#6E7687] text-[10.5px] mono"
                      >
                        {formatNum(val, unitMode)}
                      </text>
                    </g>
                  );
                })}

                {xTickFractions.map((f) => {
                  const x = PAD_L + plotW * f;
                  const ts = chartBounds.minT + (chartBounds.maxT - chartBounds.minT) * f;
                  return (
                    <g key={f}>
                      <line
                        x1={x}
                        x2={x}
                        y1={PAD_T}
                        y2={PAD_T + plotH}
                        stroke="currentColor"
                        strokeOpacity={0.05}
                      />
                      <text
                        x={x}
                        y={H - 8}
                        textAnchor={f === 0 ? 'start' : f === 1 ? 'end' : 'middle'}
                        className="fill-slate-400 dark:fill-[#6E7687] text-[10.5px] mono"
                      >
                        {formatTimeAxis(ts)}
                      </text>
                    </g>
                  );
                })}

                {stackedData
                  ? visibleSeries.map((s, idx) => {
                      const layer = stackedData.layers[idx];
                      if (layer.length === 0) return null;
                      if (chartStyle === 'bars') {
                        const barW = Math.max(2, Math.min(18, (plotW / Math.max(1, layer.length)) * 0.72));
                        return (
                          <g key={s.key}>
                            {layer.map((pt, pi) => {
                              const yTop = mapY(pt.y1);
                              const yBot = mapY(pt.y0);
                              const h = Math.max(0, yBot - yTop);
                              return h > 0 ? (
                                <rect
                                  key={pi}
                                  x={mapX(pt.t) - barW / 2}
                                  y={yTop}
                                  width={barW}
                                  height={h}
                                  fill={s.color}
                                  fillOpacity={0.82}
                                />
                              ) : null;
                            })}
                          </g>
                        );
                      }
                      const topPts = layer.map((pt) => `${mapX(pt.t).toFixed(1)},${mapY(pt.y1).toFixed(1)}`);
                      const botPts = [...layer]
                        .reverse()
                        .map((pt) => `${mapX(pt.t).toFixed(1)},${mapY(pt.y0).toFixed(1)}`);
                      const polyPath = `M ${topPts[0]} ${topPts.slice(1).map((p) => `L ${p}`).join(' ')} ${botPts.map((p) => `L ${p}`).join(' ')} Z`;
                      return (
                        <g key={s.key}>
                          <path d={polyPath} fill={`url(#velda-area-${idx})`} />
                          <polyline
                            fill="none"
                            stroke={s.color}
                            strokeWidth={1.6}
                            points={topPts.join(' ')}
                          />
                        </g>
                      );
                    })
                  : visibleSeries.map((s, idx) => {
                      const coords = s.points.map((p) => ({ x: mapX(p.t), y: mapY(p.v) }));
                      const baseY = PAD_T + plotH;
                      if (chartStyle === 'bars') {
                        const slotW = plotW / Math.max(1, s.points.length);
                        const groupW = Math.max(2, Math.min(18, slotW * 0.78));
                        const barW = Math.max(1.5, groupW / Math.max(1, visibleSeries.length));
                        const offset = (idx - (visibleSeries.length - 1) / 2) * barW;
                        return (
                          <g key={s.key}>
                            {coords.map((c, ci) => (
                              <rect
                                key={ci}
                                x={c.x + offset - barW / 2}
                                y={Math.min(c.y, baseY)}
                                width={barW}
                                height={Math.max(1, Math.abs(baseY - c.y))}
                                fill={s.color}
                                fillOpacity={0.82}
                                rx={1}
                              />
                            ))}
                          </g>
                        );
                      }
                      const linePts = coords
                        .map((c) => `${c.x.toFixed(1)},${c.y.toFixed(1)}`)
                        .join(' ');
                      const areaPath =
                        coords.length > 1
                          ? `M ${coords[0].x.toFixed(1)} ${baseY} ` +
                            coords.map((c) => `L ${c.x.toFixed(1)} ${c.y.toFixed(1)}`).join(' ') +
                            ` L ${coords[coords.length - 1].x.toFixed(1)} ${baseY} Z`
                          : '';
                      return (
                        <g key={s.key}>
                          {chartStyle === 'area' && areaPath && (
                            <path d={areaPath} fill={`url(#velda-area-${idx})`} />
                          )}
                          <polyline
                            fill="none"
                            stroke={s.color}
                            strokeWidth={2}
                            strokeLinejoin="round"
                            strokeLinecap="round"
                            points={linePts}
                          />
                        </g>
                      );
                    })}

                {brushStart !== null &&
                  brushEnd !== null &&
                  Math.abs(brushEnd - brushStart) > 0.01 && (
                    <rect
                      x={PAD_L + Math.min(brushStart, brushEnd) * plotW}
                      y={PAD_T}
                      width={Math.abs(brushEnd - brushStart) * plotW}
                      height={plotH}
                      fill="#3871DC"
                      fillOpacity={0.18}
                      stroke="#5794F2"
                      strokeWidth={1}
                    />
                  )}

                {hoverSnapshot && hoverXRatio !== null && (
                  <g>
                    <line
                      x1={PAD_L + hoverXRatio * plotW}
                      x2={PAD_L + hoverXRatio * plotW}
                      y1={PAD_T}
                      y2={PAD_T + plotH}
                      stroke="#5794F2"
                      strokeOpacity={0.7}
                      strokeDasharray="3 3"
                    />
                    {!stackedData &&
                      hoverSnapshot.rows.map((r) => (
                        <circle
                          key={r.key}
                          cx={mapX(r.t)}
                          cy={mapY(r.v)}
                          r={3.5}
                          fill={r.color}
                          stroke="#111217"
                          strokeWidth={1.5}
                        />
                      ))}
                  </g>
                )}
              </svg>

              {hoverSnapshot &&
                hoverXRatio !== null &&
                (() => {
                  const crosshairX = PAD_L + hoverXRatio * plotW;
                  const flipLeft = crosshairX > W * 0.62;
                  return (
                    <div
                      style={
                        flipLeft
                          ? { right: `${Math.max(12, W - crosshairX + 14)}px` }
                          : { left: `${Math.min(W - 260, crosshairX + 14)}px` }
                      }
                      className="pointer-events-none absolute top-3 z-20 min-w-[240px] max-w-[380px] rounded-md border border-[#30363D] bg-[#141619]/95 p-2.5 text-[11px] text-[#E6E9F0] shadow-xl backdrop-blur-xs"
                    >
                      <div className="flex items-center justify-between gap-2 pb-1.5 mb-1.5 border-b border-[#2C3235] mono text-[#8E95A5]">
                        <span className="inline-flex items-center gap-1.5">
                          <Clock className="w-3 h-3" />
                          {formatTimeAxis(hoverSnapshot.t)}
                        </span>
                        {stacked && (
                          <span className="text-[#E6E9F0]">
                            Σ{' '}
                            {formatNum(
                              hoverSnapshot.rows.reduce((a, r) => a + r.v, 0),
                              unitMode,
                            )}
                          </span>
                        )}
                      </div>
                      <div className="space-y-1.5 max-h-48 overflow-y-auto">
                        {hoverSnapshot.rows.map((r) => (
                          <div key={r.key} className="flex items-center justify-between gap-4">
                            <span className="flex items-center gap-1.5 min-w-0">
                              <span
                                className="w-2.5 h-2 rounded-xs shrink-0"
                                style={{ backgroundColor: r.color }}
                              />
                              <span className="truncate mono text-[#D8DEE9]">{r.label}</span>
                            </span>
                            <span className="mono font-semibold text-[#F0F2F5] shrink-0">
                              {formatNum(r.v, unitMode)}
                            </span>
                          </div>
                        ))}
                      </div>
                    </div>
                  );
                })()}
            </div>

            <div className="space-y-1.5">
              <div className="flex items-center justify-between text-[11px] text-slate-500 dark:text-[#8E95A5]">
                <span>Click row to toggle · Drag on chart to zoom · Click Solo to isolate</span>
                {Object.values(hiddenKeys).some(Boolean) && (
                  <button
                    type="button"
                    onClick={() => setHiddenKeys({})}
                    className="text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)] hover:underline cursor-pointer"
                  >
                    Show all series
                  </button>
                )}
              </div>
              <Table headers={['Series', 'Min', 'Avg', 'P95', 'Max', 'Last', '']}>
                {parsed.map((s) => {
                  const hidden = Boolean(hiddenKeys[s.key]);
                  return (
                    <tr
                      key={s.key}
                      onClick={() => toggleSeries(s.key)}
                      className={`cursor-pointer transition-colors hover:bg-slate-50 dark:hover:bg-[#22252B]/60 ${
                        hidden ? 'opacity-40' : ''
                      }`}
                    >
                      <td className="py-2 px-3">
                        <div className="flex items-center gap-2">
                          <span
                            className="w-3 h-1.5 rounded-full shrink-0"
                            style={{ backgroundColor: s.color }}
                          />
                          {hidden ? (
                            <EyeOff className="w-3 h-3 text-slate-400 shrink-0" />
                          ) : (
                            <Eye className="w-3 h-3 text-slate-400 shrink-0" />
                          )}
                          <span className="mono text-[12px] font-medium text-[#24292E] dark:text-[#F0F2F5]">
                            {s.label}
                          </span>
                          {s.sublabel && <Badge tone="neutral">{s.sublabel}</Badge>}
                        </div>
                      </td>
                      <td className="py-2 px-3 mono text-[12px] text-slate-500 dark:text-[#8E95A5]">
                        {formatNum(s.min, unitMode)}
                      </td>
                      <td className="py-2 px-3 mono text-[12px] text-slate-500 dark:text-[#8E95A5]">
                        {formatNum(s.avg, unitMode)}
                      </td>
                      <td className="py-2 px-3 mono text-[12px] text-slate-500 dark:text-[#8E95A5]">
                        {formatNum(s.p95, unitMode)}
                      </td>
                      <td className="py-2 px-3 mono text-[12px] text-slate-500 dark:text-[#8E95A5]">
                        {formatNum(s.max, unitMode)}
                      </td>
                      <td className="py-2 px-3 mono text-[12px] font-semibold text-[#24292E] dark:text-[#F0F2F5]">
                        {formatNum(s.last, unitMode)}
                      </td>
                      <td
                        className="py-2 px-2 text-right"
                        onClick={(e) => {
                          e.stopPropagation();
                          soloSeries(s.key);
                        }}
                      >
                        <button
                          type="button"
                          className="px-1.5 py-0.5 rounded text-[10.5px] border border-[#DCE1E7] dark:border-[#30363D] text-slate-500 dark:text-[#8E95A5] hover:border-[var(--velda-accent)] hover:text-[var(--velda-accent)] cursor-pointer"
                        >
                          Solo
                        </button>
                      </td>
                    </tr>
                  );
                })}
              </Table>
            </div>
          </div>
        ) : (
          <Table headers={['Ref', 'Series', 'Instance', 'Samples', 'Min', 'Avg', 'P95', 'Max', 'Latest']}>
            {parsed.map((s) => (
              <tr key={s.key} className="hover:bg-slate-50 dark:hover:bg-[#22252B]/60">
                <td className="py-2 px-3 mono text-xs font-bold text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]">
                  {s.refId}
                </td>
                <td className="py-2 px-3 mono text-[12px] font-medium text-[#24292E] dark:text-[#F0F2F5]">
                  <span className="inline-flex items-center gap-2">
                    <span
                      className="w-2.5 h-2.5 rounded-xs"
                      style={{ backgroundColor: s.color }}
                    />
                    {s.label}
                  </span>
                </td>
                <td className="py-2 px-3 mono text-[11.5px] text-slate-500 dark:text-[#8E95A5]">
                  {s.sublabel || '—'}
                </td>
                <td className="py-2 px-3 mono text-[12px]">{s.points.length}</td>
                <td className="py-2 px-3 mono text-[12px]">{formatNum(s.min, unitMode)}</td>
                <td className="py-2 px-3 mono text-[12px]">{formatNum(s.avg, unitMode)}</td>
                <td className="py-2 px-3 mono text-[12px]">{formatNum(s.p95, unitMode)}</td>
                <td className="py-2 px-3 mono text-[12px]">{formatNum(s.max, unitMode)}</td>
                <td className="py-2 px-3 mono text-[12px] font-semibold">
                  {formatNum(s.last, unitMode)}
                </td>
              </tr>
            ))}
          </Table>
        )}
      </Panel>
    </div>
  );
}
