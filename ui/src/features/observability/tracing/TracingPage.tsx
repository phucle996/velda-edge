import { useEffect, useState } from 'react';
import { toast } from 'sonner';
import { Search } from 'lucide-react';
import { apiRequest } from '../../../api/client';
import type { ListResponse, ObsConnection } from '../../../api/types';
import { Button, EmptyState, Input, PageHeader, Panel, Select, Table } from '../../../components/ui';

interface TempoTrace {
  traceID: string;
  rootServiceName?: string;
  rootTraceName?: string;
  durationMs?: number;
  startTimeUnixNano?: string;
}

export function TracingPage() {
  const [conns, setConns] = useState<ObsConnection[]>([]);
  const [connId, setConnId] = useState('');
  const [query, setQuery] = useState('{ resource.service.name="velda-edge" }');
  const [traces, setTraces] = useState<TempoTrace[]>([]);
  const [loading, setLoading] = useState(false);

  useEffect(() => {
    apiRequest<ListResponse<ObsConnection>>('/api/v1/obs/connections?signal=traces')
      .then((res) => {
        setConns(res.items);
        if (res.items.length > 0) setConnId(res.items[0].id);
      })
      .catch(() => {});
  }, []);

  const run = async () => {
    if (!connId) {
      toast.error('Configure a Tempo data source first');
      return;
    }
    setLoading(true);
    try {
      const res = await apiRequest<{ traces?: TempoTrace[] }>('/api/v1/obs/traces/search', {
        method: 'POST',
        body: { connection_id: connId, q: query, limit: 50 },
      });
      setTraces(res.traces ?? []);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Tempo trace search failed');
    } finally {
      setLoading(false);
    }
  };

  return (
    <div className="space-y-4">
      <PageHeader title="Tracing Explorer (Tempo)" subtitle="Search distributed OpenTelemetry traces exported by Velda Edge" />
      <Panel>
        <div className="flex flex-wrap items-center gap-2 mb-4">
          <Select className="w-52" value={connId} onChange={(e) => setConnId(e.target.value)}>
            <option value="">Select Tempo…</option>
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
            placeholder="TraceQL query…"
          />
          <Button variant="primary" onClick={() => void run()} disabled={loading}>
            <Search className="w-3.5 h-3.5" /> {loading ? 'Searching…' : 'Search Traces'}
          </Button>
        </div>

        {traces.length === 0 ? (
          <EmptyState title="No traces found" description="Run a TraceQL search against a configured Tempo data source." />
        ) : (
          <Table headers={['Trace ID', 'Service', 'Operation', 'Duration']}>
            {traces.map((t) => (
              <tr key={t.traceID} className="hover:bg-slate-50 dark:hover:bg-gf-elevated/60">
                <td className="py-2 px-3 mono text-velda-400">{t.traceID}</td>
                <td className="py-2 px-3 mono">{t.rootServiceName ?? '—'}</td>
                <td className="py-2 px-3">{t.rootTraceName ?? '—'}</td>
                <td className="py-2 px-3 mono">{t.durationMs !== undefined ? `${t.durationMs}ms` : '—'}</td>
              </tr>
            ))}
          </Table>
        )}
      </Panel>
    </div>
  );
}
