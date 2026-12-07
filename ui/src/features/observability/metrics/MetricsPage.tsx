import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import {
  Activity,
  BarChart3,
  Clock,
  Eye,
  EyeOff,
  Play,
  RefreshCw,
  Sparkles,
  Table as TableIcon,
} from 'lucide-react';
import { apiRequest } from '../../../api/client';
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

interface PromSeries {
  metric: Record<string, string>;
  values: [number, string][];
}

interface ParsedSeries {
  key: string;
  label: string;
  sublabel: string;
  color: string;
  points: { t: number; v: number }[];
  min: number;
  max: number;
  avg: number;
  last: number;
}

const PALETTE = [
  '#5794F2',
  '#73BF69',
  '#FF9830',
  '#B877D9',
  '#F2495C',
  '#56D4E8',
  '#FADE2A',
  '#FF780A',
];

const RANGES = [
  { mins: 5, label: '5m' },
  { mins: 15, label: '15m' },
  { mins: 30, label: '30m' },
  { mins: 60, label: '1h' },
  { mins: 360, label: '6h' },
  { mins: 1440, label: '24h' },
] as const;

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

function formatNum(v: number): string {
  if (!Number.isFinite(v)) return '—';
  const abs = Math.abs(v);
  if (abs === 0) return '0';
  if (abs >= 1_000_000) return `${(v / 1_000_000).toFixed(2)}M`;
  if (abs >= 1_000) return `${(v / 1_000).toFixed(2)}k`;
  if (abs >= 10) return v.toFixed(1);
  if (abs >= 1) return v.toFixed(2);
  return v.toFixed(3);
}

function formatTimeAxis(tsSec: number): string {
  const d = new Date(tsSec * 1000);
  return d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false });
}

function computeNiceYAxis(minVal: number, maxVal: number, tickCount = 4): { minV: number; maxV: number; ticks: number[] } {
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
  const ticks = Array.from({ length: steps + 1 }, (_, i) => Number((minV + i * step).toPrecision(12)));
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

  const infraKeys = new Set(['__name__', 'cluster', 'service', 'job', 'instance', 'exported_instance']);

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
  'sum by ()',
];

function extractTokenAtCursor(text: string, cursor: number): { token: string; start: number; end: number } {
  const safeCursor = Math.max(0, Math.min(cursor, text.length));
  const left = text.slice(0, safeCursor);
  const m = left.match(/[a-zA-Z_:][a-zA-Z0-9_:]*$/);
  const start = m ? safeCursor - m[0].length : safeCursor;
  return { token: m ? m[0] : '', start, end: safeCursor };
}

export function MetricsPage() {
  const { t } = useTranslation();
  const [conns, setConns] = useState<ObsConnection[]>([]);
  const [connId, setConnId] = useState('');
  const [query, setQuery] = useState(PRESETS[0].expr);
  const activeConn = useMemo(() => conns.find((c) => c.id === connId), [conns, connId]);
  const queryLangBadge = activeConn?.provider === 'victoriametrics' ? 'MetricsQL' : 'PromQL';
  const [rangeMins, setRangeMins] = useState(15);
  const [refreshSec, setRefreshSec] = useState(0);
  const [chartStyle, setChartStyle] = useState<'area' | 'line'>('area');
  const [viewMode, setViewMode] = useState<'graph' | 'table'>('graph');
  const [rawSeries, setRawSeries] = useState<PromSeries[]>([]);
  const [hiddenKeys, setHiddenKeys] = useState<Record<string, boolean>>({});
  const [metricNames, setMetricNames] = useState<string[]>([]);
  const [acOpen, setAcOpen] = useState(false);
  const [acIdx, setAcIdx] = useState(0);
  const [cursorPos, setCursorPos] = useState(0);
  const queryBoxRef = useRef<HTMLDivElement>(null);
  const queryInputRef = useRef<HTMLInputElement>(null);
  const [loading, setLoading] = useState(false);
  const [lastExecMs, setLastExecMs] = useState<number | null>(null);
  const [hoverXRatio, setHoverXRatio] = useState<number | null>(null);
  const [customRange, setCustomRange] = useState<{ start: number; end: number } | null>(null);
  const [brushStart, setBrushStart] = useState<number | null>(null);
  const [brushEnd, setBrushEnd] = useState<number | null>(null);
  const [chartWidth, setChartWidth] = useState(960);
  const chartBoxRef = useRef<HTMLDivElement>(null);
  const svgRef = useRef<SVGSVGElement>(null);

  useEffect(() => {
    const onDocDown = (e: MouseEvent) => {
      if (queryBoxRef.current && !queryBoxRef.current.contains(e.target as Node)) {
        setAcOpen(false);
      }
    };
    window.addEventListener('mousedown', onDocDown);
    return () => window.removeEventListener('mousedown', onDocDown);
  }, []);

  const tokenSpan = useMemo(() => extractTokenAtCursor(query, cursorPos), [query, cursorPos]);

  const suggestions = useMemo(() => {
    const needle = tokenSpan.token.toLowerCase();
    const matchedMetrics = (needle
      ? metricNames.filter((n) => n.toLowerCase().includes(needle))
      : metricNames
    )
      .slice(0, 12)
      .map((name) => {
        const meta = inferMetricKind(name);
        return { value: name, badge: meta.label, badgeClass: meta.color, isFunc: false };
      });
    const matchedFuncs = needle
      ? PROMQL_FUNCTIONS.filter((f) => f.startsWith(needle) && f !== needle).map((fn) => ({
          value: fn.endsWith('()') ? fn : `${fn}(`,
          badge: 'func',
          badgeClass: 'text-[#3871DC] dark:text-[#73A7FF]',
          isFunc: true,
        }))
      : [];
    return [...matchedMetrics, ...matchedFuncs].slice(0, 12);
  }, [metricNames, tokenSpan.token]);

  const applySuggestion = (suggestionValue: string) => {
    const before = query.slice(0, tokenSpan.start);
    const after = query.slice(tokenSpan.end);
    const nextQuery = `${before}${suggestionValue}${after}`;
    const nextCursor = before.length + suggestionValue.length;
    setQuery(nextQuery);
    setCursorPos(nextCursor);
    setAcOpen(false);
    setAcIdx(0);
    requestAnimationFrame(() => {
      const inp = queryInputRef.current;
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
    apiRequest<{ data?: string[] }>(`/api/v1/obs/metrics/names?connection_id=${encodeURIComponent(connId)}`)
      .then((res) => {
        const names = (res.data ?? [])
          .filter((n) => n.startsWith('velda_'))
          .sort((a, b) => a.localeCompare(b));
        setMetricNames(names);
      })
      .catch(() => setMetricNames([]));
  }, [connId]);

  const runQuery = useCallback(
    async (overrideExpr?: string, overrideMins?: number, overrideWindow?: { start: number; end: number } | null) => {
      if (!connId) return;
      const expr = (overrideExpr ?? query).trim();
      const mins = overrideMins ?? rangeMins;
      const win = overrideWindow !== undefined ? overrideWindow : customRange;
      if (!expr) return;
      setLoading(true);
      const t0 = performance.now();
      try {
        const end = win ? Math.floor(win.end) : Math.floor(Date.now() / 1000);
        const start = win ? Math.floor(win.start) : end - mins * 60;
        const spanSec = Math.max(10, end - start);
        const step = Math.max(5, Math.floor(spanSec / 120));
        const res = await apiRequest<{ data?: { result?: PromSeries[] } }>('/api/v1/obs/metrics/query', {
          method: 'POST',
          body: {
            connection_id: connId,
            query: expr,
            start: String(start),
            end: String(end),
            step: `${step}s`,
          },
        });
        setRawSeries(res.data?.result ?? []);
        setLastExecMs(Math.round(performance.now() - t0));
      } catch (err) {
        toast.error(err instanceof Error ? err.message : 'PromQL query failed');
      } finally {
        setLoading(false);
      }
    },
    [connId, query, rangeMins, customRange],
  );

  // Auto-run when data source or time range changes
  useEffect(() => {
    if (connId) void runQuery();
  }, [connId, rangeMins]);

  // Auto-refresh timer
  useEffect(() => {
    if (!connId || refreshSec <= 0) return;
    const id = setInterval(() => void runQuery(), refreshSec * 1000);
    return () => clearInterval(id);
  }, [connId, refreshSec, runQuery]);

  const parsed: ParsedSeries[] = useMemo(() => {
    const labels = buildSeriesLabels(rawSeries);
    return rawSeries.map((s, idx) => {
      const points = s.values
        .map(([t, v]) => ({ t, v: Number(v) }))
        .filter((p) => Number.isFinite(p.v));
      const vals = points.map((p) => p.v);
      const min = vals.length ? Math.min(...vals) : 0;
      const max = vals.length ? Math.max(...vals) : 0;
      const avg = vals.length ? vals.reduce((a, b) => a + b, 0) / vals.length : 0;
      const last = vals.length ? vals[vals.length - 1] : 0;
      const { label, sublabel } = labels[idx];
      return {
        key: JSON.stringify(s.metric) || String(idx),
        label,
        sublabel,
        color: PALETTE[idx % PALETTE.length],
        points,
        min,
        max,
        avg,
        last,
      };
    });
  }, [rawSeries]);

  const visibleSeries = useMemo(
    () => parsed.filter((s) => !hiddenKeys[s.key] && s.points.length > 0),
    [parsed, hiddenKeys],
  );

  const summary = useMemo(() => {
    if (visibleSeries.length === 0) return { totalLast: 0, peak: 0, avg: 0 };
    const totalLast = visibleSeries.reduce((acc, s) => acc + s.last, 0);
    const peak = Math.max(...visibleSeries.map((s) => s.max));
    const avg = visibleSeries.reduce((acc, s) => acc + s.avg, 0) / visibleSeries.length;
    return { totalLast, peak, avg };
  }, [visibleSeries]);

  const toggleSeries = (key: string) => {
    setHiddenKeys((prev) => ({ ...prev, [key]: !prev[key] }));
  };

  const chartBounds = useMemo(() => {
    const allPts = visibleSeries.flatMap((s) => s.points);
    if (allPts.length === 0) return null;
    const minT = Math.min(...allPts.map((p) => p.t));
    const maxT = Math.max(...allPts.map((p) => p.t));
    const rawMin = Math.min(...allPts.map((p) => p.v));
    const rawMax = Math.max(...allPts.map((p) => p.v));
    const yAxis = computeNiceYAxis(rawMin, rawMax, 4);
    return { minT, maxT: maxT > minT ? maxT : minT + 1, minV: yAxis.minV, maxV: yAxis.maxV, yTicks: yAxis.ticks };
  }, [visibleSeries]);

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
  const H = 288;
  const PAD_L = 56;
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
    chartBounds ? PAD_L + ((t - chartBounds.minT) / (chartBounds.maxT - chartBounds.minT)) * plotW : PAD_L;
  const mapY = (v: number) =>
    chartBounds ? PAD_T + plotH - ((v - chartBounds.minV) / (chartBounds.maxV - chartBounds.minV)) * plotH : PAD_T;

  return (
    <div className="space-y-4">
      <PageHeader
        title={t('pages.metrics.title')}
        subtitle={t('pages.metrics.subtitle')}
        actions={
          <div className="flex flex-wrap items-center gap-2">
            <Select className="w-48" value={connId} onChange={(e) => setConnId(e.target.value)}>
              <option value="">Select Metrics Source…</option>
              {conns.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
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
            <Button variant="primary" onClick={() => void runQuery()} disabled={loading}>
              <Play className="w-3.5 h-3.5" /> {loading ? 'Running…' : 'Run Query'}
            </Button>
          </div>
        }
      />

      {/* Query Bar + Time Range + Presets */}
      <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] p-3.5 space-y-3">
        <div className="flex flex-wrap items-center gap-2">
          <div ref={queryBoxRef} className="relative flex-1 min-w-[260px] flex items-center gap-2">
            <span className="rounded bg-[#FF780A]/15 text-[#FF780A] dark:text-[#FF9830] px-2 py-1.5 text-[11px] font-semibold mono shrink-0">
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
                  if (query.trim() === '' || extractTokenAtCursor(query, pos).token.length > 0) {
                    setAcOpen(true);
                  }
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
                placeholder="Type a Velda metric or PromQL (e.g. rate(velda_requests_total[5m]))"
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
                onClick={() => {
                  setCustomRange(null);
                  setRangeMins(r.mins);
                }}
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
          {PRESETS.map((p) => (
            <button
              key={p.label}
              type="button"
              onClick={() => {
                setQuery(p.expr);
                setHiddenKeys({});
                setAcOpen(false);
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
          value={formatNum(summary.totalLast)}
          sub="sum of latest values"
          tone="green"
        />
        <StatCard
          label="Peak Value"
          value={formatNum(summary.peak)}
          sub={`window last ${rangeMins}m`}
          tone="amber"
        />
        <StatCard
          label="Series Average"
          value={formatNum(summary.avg)}
          sub={refreshSec > 0 ? `auto-refresh ${refreshSec}s` : 'manual refresh'}
          tone="neutral"
        />
      </div>

      {/* Main Chart / Table Panel */}
      <Panel
        title="Time Series Visualization"
        subtitle={query}
        actions={
          <div className="flex items-center gap-2">
            {customRange && (
              <Button
                size="sm"
                variant="primary"
                onClick={() => {
                  setCustomRange(null);
                  void runQuery(undefined, undefined, null);
                }}
              >
                Reset Zoom
              </Button>
            )}
            {viewMode === 'graph' && (
              <div className="inline-flex rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#111217] p-0.5 text-[11px]">
                <button
                  type="button"
                  onClick={() => setChartStyle('area')}
                  className={`px-2 py-0.5 rounded cursor-pointer ${
                    chartStyle === 'area' ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white' : 'text-slate-500 dark:text-[#8E95A5]'
                  }`}
                >
                  Area
                </button>
                <button
                  type="button"
                  onClick={() => setChartStyle('line')}
                  className={`px-2 py-0.5 rounded cursor-pointer ${
                    chartStyle === 'line' ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white' : 'text-slate-500 dark:text-[#8E95A5]'
                  }`}
                >
                  Line
                </button>
              </div>
            )}
            <div className="inline-flex rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#111217] p-0.5">
              <button
                type="button"
                onClick={() => setViewMode('graph')}
                className={`inline-flex items-center gap-1 px-2 py-0.5 rounded text-[11px] cursor-pointer ${
                  viewMode === 'graph' ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white' : 'text-slate-500 dark:text-[#8E95A5]'
                }`}
              >
                <BarChart3 className="w-3 h-3" /> Graph
              </button>
              <button
                type="button"
                onClick={() => setViewMode('table')}
                className={`inline-flex items-center gap-1 px-2 py-0.5 rounded text-[11px] cursor-pointer ${
                  viewMode === 'table' ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white' : 'text-slate-500 dark:text-[#8E95A5]'
                }`}
              >
                <TableIcon className="w-3 h-3" /> Table
              </button>
            </div>
            <Button size="sm" variant="ghost" onClick={() => void runQuery()} disabled={loading}>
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
                className="block w-full h-72 select-none cursor-crosshair"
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
                      const win = {
                        start: chartBounds.minT + lo * span,
                        end: chartBounds.minT + hi * span,
                      };
                      setCustomRange(win);
                      void runQuery(undefined, undefined, win);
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
                    <linearGradient key={s.key} id={`velda-area-${idx}`} x1="0" y1="0" x2="0" y2="1">
                      <stop offset="0%" stopColor={s.color} stopOpacity="0.24" />
                      <stop offset="100%" stopColor={s.color} stopOpacity="0.01" />
                    </linearGradient>
                  ))}
                </defs>

                {/* Horizontal Grid + Y Axis Labels */}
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
                        {formatNum(val)}
                      </text>
                    </g>
                  );
                })}

                {/* X Axis Timestamps */}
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

                {/* Area Fills + Polylines */}
                {visibleSeries.map((s, idx) => {
                  const coords = s.points.map((p) => ({ x: mapX(p.t), y: mapY(p.v) }));
                  const linePts = coords.map((c) => `${c.x.toFixed(1)},${c.y.toFixed(1)}`).join(' ');
                  const baseY = PAD_T + plotH;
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

                {/* Brush Zoom Selection Overlay */}
                {brushStart !== null && brushEnd !== null && Math.abs(brushEnd - brushStart) > 0.01 && (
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

                {/* Hover Crosshair + Active Dots */}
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
                    {hoverSnapshot.rows.map((r) => (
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

              {/* Floating Grafana Tooltip */}
              {hoverSnapshot && hoverXRatio !== null && (() => {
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
                    <div className="flex items-center gap-1.5 pb-1.5 mb-1.5 border-b border-[#2C3235] mono text-[#8E95A5]">
                      <Clock className="w-3 h-3" />
                      {formatTimeAxis(hoverSnapshot.t)}
                    </div>
                    <div className="space-y-1.5 max-h-48 overflow-y-auto">
                      {hoverSnapshot.rows.map((r) => (
                        <div key={r.key} className="flex items-center justify-between gap-4">
                          <span className="flex items-center gap-1.5 min-w-0">
                            <span className="w-2.5 h-2 rounded-xs shrink-0" style={{ backgroundColor: r.color }} />
                            <span className="truncate mono text-[#D8DEE9]">{r.label}</span>
                          </span>
                          <span className="mono font-semibold text-[#F0F2F5] shrink-0">{formatNum(r.v)}</span>
                        </div>
                      ))}
                    </div>
                  </div>
                );
              })()}
            </div>

            {/* Interactive Grafana Table Legend */}
            <div className="space-y-1.5">
              <div className="flex items-center justify-between text-[11px] text-slate-500 dark:text-[#8E95A5]">
                <span>Click any series row to toggle visibility</span>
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
              <Table headers={['Series', 'Min', 'Max', 'Avg', 'Last']}>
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
                        {formatNum(s.min)}
                      </td>
                      <td className="py-2 px-3 mono text-[12px] text-slate-500 dark:text-[#8E95A5]">
                        {formatNum(s.max)}
                      </td>
                      <td className="py-2 px-3 mono text-[12px] text-slate-500 dark:text-[#8E95A5]">
                        {formatNum(s.avg)}
                      </td>
                      <td className="py-2 px-3 mono text-[12px] font-semibold text-[#24292E] dark:text-[#F0F2F5]">
                        {formatNum(s.last)}
                      </td>
                    </tr>
                  );
                })}
              </Table>
            </div>
          </div>
        ) : (
          <Table headers={['Series', 'Instance', 'Samples', 'Min', 'Avg', 'Max', 'Latest']}>
            {parsed.map((s) => (
              <tr key={s.key} className="hover:bg-slate-50 dark:hover:bg-[#22252B]/60">
                <td className="py-2 px-3 mono text-[12px] font-medium text-[#24292E] dark:text-[#F0F2F5]">
                  <span className="inline-flex items-center gap-2">
                    <span className="w-2.5 h-2.5 rounded-xs" style={{ backgroundColor: s.color }} />
                    {s.label}
                  </span>
                </td>
                <td className="py-2 px-3 mono text-[11.5px] text-slate-500 dark:text-[#8E95A5]">
                  {s.sublabel || '—'}
                </td>
                <td className="py-2 px-3 mono text-[12px]">{s.points.length}</td>
                <td className="py-2 px-3 mono text-[12px]">{formatNum(s.min)}</td>
                <td className="py-2 px-3 mono text-[12px]">{formatNum(s.avg)}</td>
                <td className="py-2 px-3 mono text-[12px]">{formatNum(s.max)}</td>
                <td className="py-2 px-3 mono text-[12px] font-semibold">{formatNum(s.last)}</td>
              </tr>
            ))}
          </Table>
        )}
      </Panel>
    </div>
  );
}
