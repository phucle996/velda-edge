import { useCallback, useEffect, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import { ChevronLeft, ChevronRight, RefreshCw } from 'lucide-react';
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

type AuditRange = '24h' | '7d' | '30d';

interface AuditListResponse extends ListResponse<AuditEntry> {
  retention_days?: number;
}

const PAGE_SIZE = 50;

function entryDurationUs(e: AuditEntry): number {
  if (typeof e.duration_us === 'number' && e.duration_us > 0) return e.duration_us;
  if (typeof e.duration_ms === 'number' && e.duration_ms > 0) return Math.round(e.duration_ms * 1000);
  return 0;
}

function formatAuditDuration(e: AuditEntry): string {
  const us = entryDurationUs(e);
  if (us === 0) return '<1ms';
  if (us >= 1_000_000) return `${(us / 1_000_000).toFixed(2)}s`;
  if (us >= 1_000) return `${(us / 1_000).toFixed(us >= 10_000 ? 1 : 2)}ms`;
  return `${us}µs`;
}

export function AuditLogsPage() {
  const { t } = useTranslation();
  const [items, setItems] = useState<AuditEntry[]>([]);
  const [total, setTotal] = useState(0);
  const [retentionDays, setRetentionDays] = useState(30);
  const [sort, setSort] = useState<SortState | null>(null);
  const [actor, setActor] = useState('');
  const [method, setMethod] = useState('');
  const [range, setRange] = useState<AuditRange>('30d');
  const [appliedActor, setAppliedActor] = useState('');
  const [offset, setOffset] = useState(0);
  const [loading, setLoading] = useState(false);

  const load = useCallback(
    async (nextOffset: number, nextRange: AuditRange, nextActor: string, nextMethod: string) => {
      setLoading(true);
      try {
        const params = new URLSearchParams({
          limit: String(PAGE_SIZE),
          offset: String(nextOffset),
          range: nextRange,
        });
        if (nextActor.trim()) params.set('actor', nextActor.trim());
        if (nextMethod) params.set('method', nextMethod);
        const res = await apiRequest<AuditListResponse>(`/api/v1/audit-logs?${params.toString()}`);
        setItems(res.items ?? []);
        setTotal(res.total ?? 0);
        if (res.retention_days) setRetentionDays(res.retention_days);
      } catch (err) {
        toast.error(err instanceof Error ? err.message : 'Failed to load audit logs');
      } finally {
        setLoading(false);
      }
    },
    [],
  );

  useEffect(() => {
    void load(offset, range, appliedActor, method);
  }, [offset, range, appliedActor, method, load]);

  const handleApply = () => {
    const trimmed = actor.trim();
    if (trimmed !== appliedActor || offset !== 0) {
      setAppliedActor(trimmed);
      setOffset(0);
    } else {
      void load(0, range, trimmed, method);
    }
  };

  const handleRangeChange = (next: AuditRange) => {
    setRange(next);
    setOffset(0);
  };

  const sorted = useMemo(
    () =>
      sortRows(items, sort, {
        time: (e) => Date.parse(e.created_at),
        actor: (e) => e.actor_name,
        method: (e) => e.method,
        path: (e) => e.path,
        status: (e) => e.status_code,
        duration: entryDurationUs,
        ip: (e) => e.remote_ip,
      }),
    [items, sort],
  );

  const pageStart = total === 0 ? 0 : offset + 1;
  const pageEnd = Math.min(offset + items.length, total);
  const hasPrev = offset > 0;
  const hasNext = offset + PAGE_SIZE < total;

  return (
    <div className="space-y-4">
      <PageHeader
        title={t('pages.audit.title')}
        subtitle={t('pages.audit.subtitle', { days: retentionDays })}
        actions={
          <Button onClick={handleApply} disabled={loading}>
            <RefreshCw className={`w-3.5 h-3.5 ${loading ? 'animate-spin' : ''}`} /> {t('common.refresh')}
          </Button>
        }
      />

      <div className="flex flex-wrap items-center justify-between gap-3 rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] px-3.5 py-2.5">
        <div className="inline-flex items-center rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#111217] p-0.5">
          {(['24h', '7d', '30d'] as const).map((r) => (
            <button
              key={r}
              type="button"
              onClick={() => handleRangeChange(r)}
              className={`px-2.5 py-1 rounded text-xs font-medium transition-colors cursor-pointer ${
                range === r
                  ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white shadow-xs'
                  : 'text-slate-600 hover:text-slate-900 dark:text-[#8E95A5] dark:hover:text-[#F0F2F5]'
              }`}
            >
              Last {r}
            </button>
          ))}
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <Input
            className="w-48"
            placeholder="Filter actor…"
            value={actor}
            onChange={(e) => setActor(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter') handleApply();
            }}
          />
          <Select
            className="w-36"
            value={method}
            onChange={(e) => {
              setMethod(e.target.value);
              setOffset(0);
            }}
          >
            <option value="">All methods</option>
            <option value="POST">POST</option>
            <option value="PUT">PUT</option>
            <option value="PATCH">PATCH</option>
            <option value="DELETE">DELETE</option>
          </Select>
          <Button variant="primary" onClick={handleApply} disabled={loading}>
            Apply
          </Button>
        </div>
      </div>

      <Panel>
        {items.length === 0 ? (
          <EmptyState title="No audit events recorded in selected window" />
        ) : (
          <>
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
                        e.method === 'DELETE'
                          ? 'red'
                          : e.method === 'POST'
                            ? 'green'
                            : e.method === 'PATCH'
                              ? 'amber'
                              : 'blue'
                      }
                    >
                      {e.method}
                    </Badge>
                  </td>
                  <td className="py-2 px-3 mono text-[12px]">{e.path}</td>
                  <td className="py-2 px-3">
                    <Badge tone={e.status_code < 400 ? 'green' : 'red'}>{e.status_code}</Badge>
                  </td>
                  <td className="py-2 px-3 mono text-[12px] whitespace-nowrap">{formatAuditDuration(e)}</td>
                  <td className="py-2 px-3 mono text-[12px] text-slate-500">{e.remote_ip}</td>
                </tr>
              ))}
            </Table>

            <div className="flex flex-wrap items-center justify-between gap-2 pt-3 mt-2 border-t border-[#DCE1E7] dark:border-[#2C3235] text-xs text-slate-500 dark:text-[#8E95A5]">
              <span className="mono">
                Showing {pageStart}–{pageEnd} of {total} events · window={range} · retention={retentionDays}d
              </span>
              <div className="flex items-center gap-1.5">
                <Button
                  size="sm"
                  onClick={() => setOffset(Math.max(0, offset - PAGE_SIZE))}
                  disabled={!hasPrev || loading}
                >
                  <ChevronLeft className="w-3.5 h-3.5" /> Prev
                </Button>
                <Button
                  size="sm"
                  onClick={() => setOffset(offset + PAGE_SIZE)}
                  disabled={!hasNext || loading}
                >
                  Next <ChevronRight className="w-3.5 h-3.5" />
                </Button>
              </div>
            </div>
          </>
        )}
      </Panel>
    </div>
  );
}
