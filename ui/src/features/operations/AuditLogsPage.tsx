import { useEffect, useMemo, useState } from 'react';
import { toast } from 'sonner';
import { RefreshCw } from 'lucide-react';
import { apiRequest, formatRelativeTime } from '../../api/client';
import type { AuditEntry, ListResponse } from '../../api/types';
import {
  Badge,
  Button,
  EmptyState,
  Input,
  PageHeader,
  Panel,
  Select,
  Table,
  sortRows,
  type SortState,
} from '../../components/ui';

export function AuditLogsPage() {
  const [items, setItems] = useState<AuditEntry[]>([]);
  const [sort, setSort] = useState<SortState | null>(null);
  const [actor, setActor] = useState('');
  const [method, setMethod] = useState('');

  const load = async () => {
    try {
      const params = new URLSearchParams({ limit: '100' });
      if (actor.trim()) params.set('actor', actor.trim());
      if (method) params.set('method', method);
      const res = await apiRequest<ListResponse<AuditEntry>>(`/api/v1/audit-logs?${params.toString()}`);
      setItems(res.items);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load audit logs');
    }
  };

  useEffect(() => {
    void load();
  }, []);

  const sorted = useMemo(
    () =>
      sortRows(items, sort, {
        time: (e) => Date.parse(e.created_at),
        actor: (e) => e.actor_name,
        method: (e) => e.method,
        path: (e) => e.path,
        status: (e) => e.status_code,
        duration: (e) => e.duration_ms,
        ip: (e) => e.remote_ip,
      }),
    [items, sort],
  );

  return (
    <div className="space-y-4">
      <PageHeader
        title="Audit Logs"
        subtitle="Immutable record of every Control Plane write, PR approval, merge, and release rollback"
        actions={
          <div className="flex items-center gap-2">
            <Input
              className="w-40"
              placeholder="Filter actor…"
              value={actor}
              onChange={(e) => setActor(e.target.value)}
            />
            <Select className="w-28" value={method} onChange={(e) => setMethod(e.target.value)}>
              <option value="">All methods</option>
              <option value="POST">POST</option>
              <option value="PUT">PUT</option>
              <option value="DELETE">DELETE</option>
            </Select>
            <Button onClick={() => void load()}>
              <RefreshCw className="w-3.5 h-3.5" /> Apply
            </Button>
          </div>
        }
      />

      <Panel>
        {items.length === 0 ? (
          <EmptyState title="No audit events recorded" />
        ) : (
          <Table
            sort={sort}
            onSort={setSort}
            headers={[
              { label: 'Time', sortKey: 'time' },
              { label: 'Actor', sortKey: 'actor' },
              { label: 'Method', sortKey: 'method' },
              { label: 'Path', sortKey: 'path' },
              { label: 'Status', sortKey: 'status' },
              { label: 'Duration', sortKey: 'duration' },
              { label: 'Remote IP', sortKey: 'ip' },
            ]}
          >
            {sorted.map((e) => (
              <tr key={e.id} className="hover:bg-slate-50 dark:hover:bg-gf-elevated/60">
                <td className="py-2 px-3 text-slate-500 dark:text-[#8e95a5] whitespace-nowrap">
                  {formatRelativeTime(e.created_at)}
                </td>
                <td className="py-2 px-3 mono">{e.actor_name || '—'}</td>
                <td className="py-2 px-3">
                  <Badge
                    tone={
                      e.method === 'DELETE' ? 'red' : e.method === 'POST' ? 'green' : 'blue'
                    }
                  >
                    {e.method}
                  </Badge>
                </td>
                <td className="py-2 px-3 mono text-[12px]">{e.path}</td>
                <td className="py-2 px-3">
                  <Badge tone={e.status_code < 400 ? 'green' : 'red'}>{e.status_code}</Badge>
                </td>
                <td className="py-2 px-3 mono text-[12px]">{e.duration_ms}ms</td>
                <td className="py-2 px-3 mono text-[12px] text-slate-500">{e.remote_ip}</td>
              </tr>
            ))}
          </Table>
        )}
      </Panel>
    </div>
  );
}
