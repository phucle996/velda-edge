import { useEffect, useState } from 'react';
import { toast } from 'sonner';
import { Play } from 'lucide-react';
import { apiRequest } from '../../../api/client';
import type { ListResponse, ObsConnection } from '../../../api/types';
import { Button, EmptyState, Input, PageHeader, Panel, Select } from '../../../components/ui';

interface PromSeries {
  metric: Record<string, string>;
  values: [number, string][];
}

const PALETTE = ['#5794f2', '#73bf69', '#ff9830', '#b877d9', '#f2495c', '#56a64b'];

export function MetricsPage() {
  const [conns, setConns] = useState<ObsConnection[]>([]);
  const [connId, setConnId] = useState('');
  const [query, setQuery] = useState('rate(velda_http_requests_total[5m])');
  const [rangeMins, setRangeMins] = useState(30);
  const [series, setSeries] = useState<PromSeries[]>([]);
  const [loading, setLoading] = useState(false);

  useEffect(() => {
    apiRequest<ListResponse<ObsConnection>>('/api/v1/obs/connections?signal=metrics')
      .then((res) => {
        setConns(res.items);
        if (res.items.length > 0) setConnId(res.items[0].id);
      })
      .catch(() => {});
  }, []);

  const run = async () => {
    if (!connId) {
      toast.error('Configure a Prometheus data source first');
      return;
    }
    setLoading(true);
    try {
      const end = Math.floor(Date.now() / 1000);
      const start = end - rangeMins * 60;
      const step = Math.max(15, Math.floor((rangeMins * 60) / 80));
      const res = await apiRequest<{ data?: { result?: PromSeries[] } }>('/api/v1/obs/metrics/query', {
        method: 'POST',
        body: {
          connection_id: connId,
          query,
          start: String(start),
          end: String(end),
          step: `${step}s`,
        },
      });
      setSeries(res.data?.result ?? []);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'PromQL query failed');
    } finally {
      setLoading(false);
    }
  };

  const renderChart = () => {
    const allPts = series.flatMap((s) => s.values.map(([t, v]) => ({ t, v: Number(v) }))).filter((p) => Number.isFinite(p.v));
    if (allPts.length === 0) return <EmptyState title="No data points returned" />;

    const minT = Math.min(...allPts.map((p) => p.t));
    const maxT = Math.max(...allPts.map((p) => p.t)) || minT + 1;
    const minV = Math.min(0, ...allPts.map((p) => p.v));
    const maxV = Math.max(...allPts.map((p) => p.v)) || 1;
    const w = 900;
    const h = 260;
    const pad = 28;

    return (
      <div className="space-y-3">
        <svg viewBox={`0 0 ${w} ${h}`} className="w-full h-64 bg-slate-50 dark:bg-[#111217] rounded border border-slate-200 dark:border-gf-border">
          {[0, 0.25, 0.5, 0.75, 1].map((f) => {
            const y = pad + (h - 2 * pad) * f;
            return (
              <line
                key={f}
                x1={pad}
                x2={w - pad}
                y1={y}
                y2={y}
                stroke="currentColor"
                strokeOpacity={0.1}
                strokeWidth={1}
              />
            );
          })}
          {series.map((s, idx) => {
            const pts = s.values
              .map(([t, raw]) => {
                const v = Number(raw);
                const x = pad + ((t - minT) / Math.max(1, maxT - minT)) * (w - 2 * pad);
                const y = h - pad - ((v - minV) / Math.max(1e-9, maxV - minV)) * (h - 2 * pad);
                return `${x.toFixed(1)},${y.toFixed(1)}`;
              })
              .join(' ');
            return (
              <polyline
                key={idx}
                fill="none"
                stroke={PALETTE[idx % PALETTE.length]}
                strokeWidth={2}
                points={pts}
              />
            );
          })}
        </svg>

        <div className="flex flex-wrap gap-3 text-[11.5px] mono">
          {series.map((s, idx) => (
            <div key={idx} className="flex items-center gap-1.5">
              <span
                className="w-2.5 h-2.5 rounded-xs inline-block"
                style={{ backgroundColor: PALETTE[idx % PALETTE.length] }}
              />
              <span className="text-slate-600 dark:text-[#a6adc8]">
                {JSON.stringify(s.metric)}
              </span>
            </div>
          ))}
        </div>
      </div>
    );
  };

  return (
    <div className="space-y-4">
      <PageHeader title="Metrics Explorer (PromQL)" subtitle="Query Prometheus data sources directly from the Control Plane" />

      <Panel>
        <div className="flex flex-wrap items-center gap-2 mb-4">
          <Select className="w-52" value={connId} onChange={(e) => setConnId(e.target.value)}>
            <option value="">Select Prometheus…</option>
            {conns.map((c) => (
              <option key={c.id} value={c.id}>
                {c.name}
              </option>
            ))}
          </Select>
          <Input
            className="flex-1 min-w-64 mono"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="PromQL expression…"
          />
          <Select className="w-32" value={rangeMins} onChange={(e) => setRangeMins(Number(e.target.value))}>
            <option value={15}>Last 15m</option>
            <option value={30}>Last 30m</option>
            <option value={60}>Last 1h</option>
            <option value={360}>Last 6h</option>
          </Select>
          <Button variant="primary" onClick={() => void run()} disabled={loading}>
            <Play className="w-3.5 h-3.5" /> {loading ? 'Running…' : 'Run Query'}
          </Button>
        </div>

        {renderChart()}
      </Panel>
    </div>
  );
}
