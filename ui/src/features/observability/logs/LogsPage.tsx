import { useEffect, useState } from 'react';
import { toast } from 'sonner';
import { Play } from 'lucide-react';
import { apiRequest } from '../../../api/client';
import type { ListResponse, ObsConnection } from '../../../api/types';
import { Button, EmptyState, Input, PageHeader, Panel, Select } from '../../../components/ui';

interface LokiStream {
  stream: Record<string, string>;
  values: [string, string][];
}

export function LogsPage() {
  const [conns, setConns] = useState<ObsConnection[]>([]);
  const [connId, setConnId] = useState('');
  const [query, setQuery] = useState('{service="velda-edge"}');
  const [lines, setLines] = useState<{ ts: string; line: string; labels: string }[]>([]);
  const [loading, setLoading] = useState(false);

  useEffect(() => {
    apiRequest<ListResponse<ObsConnection>>('/api/v1/obs/connections?signal=logs')
      .then((res) => {
        setConns(res.items);
        if (res.items.length > 0) setConnId(res.items[0].id);
      })
      .catch(() => {});
  }, []);

  const run = async () => {
    if (!connId) {
      toast.error('Configure a Loki data source first');
      return;
    }
    setLoading(true);
    try {
      const endNs = BigInt(Date.now()) * 1_000_000n;
      const startNs = endNs - 30n * 60n * 1_000_000_000n;
      const res = await apiRequest<{ data?: { result?: LokiStream[] } }>('/api/v1/obs/logs/query', {
        method: 'POST',
        body: {
          connection_id: connId,
          query,
          start: startNs.toString(),
          end: endNs.toString(),
          limit: 200,
        },
      });
      const flat = (res.data?.result ?? []).flatMap((st) =>
        st.values.map(([ts, line]) => ({
          ts: new Date(Number(BigInt(ts) / 1_000_000n)).toISOString(),
          line,
          labels: JSON.stringify(st.stream),
        }))
      );
      setLines(flat);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Loki query failed');
    } finally {
      setLoading(false);
    }
  };

  return (
    <div className="space-y-4">
      <PageHeader title="Logs Explorer (LogQL)" subtitle="Query Loki access and system logs" />
      <Panel>
        <div className="flex flex-wrap items-center gap-2 mb-4">
          <Select className="w-52" value={connId} onChange={(e) => setConnId(e.target.value)}>
            <option value="">Select Loki…</option>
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
            placeholder='{service="velda-edge"}'
          />
          <Button variant="primary" onClick={() => void run()} disabled={loading}>
            <Play className="w-3.5 h-3.5" /> {loading ? 'Running…' : 'Query Logs'}
          </Button>
        </div>

        {lines.length === 0 ? (
          <EmptyState title="No log lines" description="Run a LogQL query against a configured Loki data source." />
        ) : (
          <div className="rounded border border-slate-200 dark:border-gf-border bg-slate-50 dark:bg-[#0d0e12] divide-y divide-slate-200 dark:divide-[#1f232a] max-h-[60vh] overflow-y-auto mono text-[11.5px]">
            {lines.map((l, idx) => (
              <div key={idx} className="px-3 py-1.5 flex gap-3">
                <span className="text-slate-400 shrink-0">{l.ts}</span>
                <span className="text-slate-900 dark:text-[#e6e9ef] break-all">{l.line}</span>
              </div>
            ))}
          </div>
        )}
      </Panel>
    </div>
  );
}
