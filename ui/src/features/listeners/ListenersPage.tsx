import { useEffect, useMemo, useState } from 'react';
import { useNavigate } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import {
  Activity,
  Copy,
  Pencil,
  Plus,
  Radio,
  Route as RouteIcon,
  Search,
  ShieldCheck,
  Trash2,
} from 'lucide-react';
import { apiRequest, formatRelativeTime } from '../../api/client';
import type { Listener, ListResponse, Route } from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import {
  Badge,
  Button,
  ConfirmDialog,
  EmptyState,
  Input,
  PageHeader,
  Panel,
  Table,
  sortRows,
  type SortState,
} from '../../components/ui';
import { isL4OrAiProtocol, listenerProtoLabel, listenerProtoTone } from './schema';

type ProtoFilter = 'all' | 'http' | 'grpc' | 'l4' | 'etp' | 'ai' | 'disabled';

export function ListenersPage() {
  const { can } = useAuth();
  const { t } = useTranslation();
  const navigate = useNavigate();
  const canWrite = can('listeners:write');

  const [items, setItems] = useState<Listener[]>([]);
  const [routes, setRoutes] = useState<Route[]>([]);
  const [protoFilter, setProtoFilter] = useState<ProtoFilter>('all');
  const [search, setSearch] = useState('');
  const [sort, setSort] = useState<SortState | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<Listener | null>(null);

  const load = async () => {
    try {
      const [lRes, rRes] = await Promise.all([
        apiRequest<ListResponse<Listener>>('/api/v1/listeners?limit=500'),
        can('routes:read')
          ? apiRequest<ListResponse<Route>>('/api/v1/routes?limit=500').catch(() => ({
              items: [] as Route[],
            }))
          : Promise.resolve({ items: [] as Route[] }),
      ]);
      setItems(lRes.items ?? []);
      setRoutes(rRes.items ?? []);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load listeners');
    }
  };

  useEffect(() => {
    void load();
  }, []);

  const routesByListener = useMemo(() => {
    const map = new Map<string, string[]>();
    for (const r of routes) {
      const list = map.get(r.listener_id);
      if (list) list.push(r.id);
      else map.set(r.listener_id, [r.id]);
    }
    return map;
  }, [routes]);

  const counts = useMemo(() => {
    const c = { total: items.length, http: 0, grpc: 0, l4: 0, etp: 0, ai: 0, disabled: 0 };
    for (const l of items) {
      if (l.protocol === 'grpc' || l.protocol === 'grpc_h3') c.grpc += 1;
      else if (l.protocol === 'tcp' || l.protocol === 'udp') c.l4 += 1;
      else if (l.protocol === 'etp') c.etp += 1;
      else if (l.protocol === 'ai' || l.protocol === 'ai_h3') c.ai += 1;
      else c.http += 1;
      if (!l.enabled) c.disabled += 1;
    }
    return c;
  }, [items]);

  const confirmRemove = async () => {
    if (!deleteTarget) return;
    try {
      await apiRequest(`/api/v1/listeners/${encodeURIComponent(deleteTarget.id)}`, {
        method: 'DELETE',
      });
      toast.success(`Deleted ${deleteTarget.id}`);
      setDeleteTarget(null);
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete listener');
    }
  };

  const rows = useMemo(() => {
    const q = search.trim().toLowerCase();
    const filtered = items.filter((i) => {
      if (protoFilter === 'disabled' && i.enabled) return false;
      if (protoFilter === 'http' && i.protocol !== 'http' && i.protocol !== 'http3') return false;
      if (protoFilter === 'grpc' && i.protocol !== 'grpc' && i.protocol !== 'grpc_h3') return false;
      if (protoFilter === 'l4' && i.protocol !== 'tcp' && i.protocol !== 'udp') return false;
      if (protoFilter === 'etp' && i.protocol !== 'etp') return false;
      if (protoFilter === 'ai' && i.protocol !== 'ai' && i.protocol !== 'ai_h3') return false;
      if (!q) return true;
      return (
        i.id.toLowerCase().includes(q) ||
        i.address.toLowerCase().includes(q) ||
        i.protocol.toLowerCase().includes(q)
      );
    });

    return sortRows(filtered, sort, {
      id: (i) => i.id,
      address: (i) => i.address,
      pipeline: (i) => (isL4OrAiProtocol(i.protocol) ? -1 : (i.telemetry_sampling?.rate ?? -1)),
      usage: (i) => routesByListener.get(i.id)?.length ?? 0,
    });
  }, [items, protoFilter, search, sort, routesByListener]);

  const hasActiveFilters = protoFilter !== 'all' || search.trim().length > 0;

  return (
    <div className="space-y-4">
      <PageHeader
        title={t('pages.listeners.title')}
        subtitle={t('pages.listeners.subtitle')}
        badge={<Badge tone="neutral">{t('common.total', { count: items.length })}</Badge>}
        actions={
          canWrite && (
            <Button variant="primary" onClick={() => navigate('/listeners/new')}>
              <Plus className="w-3.5 h-3.5" /> {t('pages.listeners.newBtn')}
            </Button>
          )
        }
      />

      <div className="flex flex-wrap items-center justify-between gap-2.5 rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] px-3.5 py-2.5">
        <div className="flex flex-wrap items-center gap-1.5">
          {(
            [
              { key: 'all', label: 'All', count: counts.total },
              { key: 'http', label: 'HTTP', count: counts.http },
              { key: 'grpc', label: 'gRPC', count: counts.grpc },
              { key: 'l4', label: 'TCP / UDP', count: counts.l4 },
              { key: 'etp', label: 'ETP', count: counts.etp },
              { key: 'ai', label: 'AI', count: counts.ai },
              ...(counts.disabled > 0
                ? [{ key: 'disabled' as const, label: 'Disabled', count: counts.disabled }]
                : []),
            ] as const
          ).map((pill) => {
            const active = protoFilter === pill.key;
            return (
              <button
                key={pill.key}
                type="button"
                onClick={() => setProtoFilter(pill.key)}
                className={`px-2.5 py-1 rounded text-xs font-medium transition-colors cursor-pointer ${
                  active
                    ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white shadow-xs'
                    : 'bg-slate-100 dark:bg-[#141619] text-slate-600 dark:text-[#8E95A5] hover:text-slate-900 dark:hover:text-[#F0F2F5]'
                }`}
              >
                {pill.label} ({pill.count})
              </button>
            );
          })}
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <div className="relative">
            <Search className="w-3.5 h-3.5 text-slate-400 absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
            <Input
              className="w-56 pl-8"
              placeholder="Search ID, address, protocol…"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
            />
          </div>
        </div>
      </div>

      <Panel
        title="Ingress Listeners"
        subtitle="Click any listener to configure bind address, TLS termination, telemetry sampling, and protocol limits."
      >
        {rows.length === 0 ? (
          <EmptyState
            icon={<Radio className="w-5 h-5" />}
            title={items.length === 0 ? 'No listeners configured' : 'No matching listeners'}
            description={
              items.length === 0
                ? 'Create a listener to bind edge ingress ports with explicit protocol settings.'
                : 'Try adjusting your search or filter criteria.'
            }
            action={
              hasActiveFilters ? (
                <Button
                  size="sm"
                  onClick={() => {
                    setProtoFilter('all');
                    setSearch('');
                  }}
                >
                  Reset filters
                </Button>
              ) : (
                canWrite && (
                  <Button variant="primary" size="sm" onClick={() => navigate('/listeners/new')}>
                    <Plus className="w-3.5 h-3.5" /> {t('pages.listeners.newBtn')}
                  </Button>
                )
              )
            }
          />
        ) : (
          <Table
            sort={sort}
            onSort={setSort}
            headers={[
              { label: 'Listener', sortKey: 'id' },
              { label: 'Bind Address', sortKey: 'address' },
              { label: 'Pipeline', sortKey: 'pipeline' },
              { label: 'Routes', sortKey: 'usage' },
              'Actions',
            ]}
          >
            {rows.map((item) => {
              const attached = routesByListener.get(item.id) ?? [];
              const streamList = item.streaming ?? [];
              return (
                <tr
                  key={item.id}
                  onClick={() => navigate(`/listeners/${encodeURIComponent(item.id)}`)}
                  className={`hover:bg-slate-50 dark:hover:bg-[#22252B]/70 transition-colors cursor-pointer ${
                    !item.enabled ? 'opacity-60' : ''
                  }`}
                >
                  <td className="py-2.5 px-3 align-middle">
                    <div className="flex items-center gap-2 whitespace-nowrap">
                      <span
                        title={item.enabled ? 'Enabled' : 'Disabled'}
                        className={`w-2 h-2 rounded-full shrink-0 ${
                          item.enabled ? 'bg-emerald-500' : 'bg-rose-500'
                        }`}
                      />
                      <span className="mono font-medium text-[#24292E] dark:text-[#F0F2F5]">
                        {item.id}
                      </span>
                    </div>
                    <div className="flex items-center gap-1.5 mt-1 pl-4 whitespace-nowrap">
                      <Badge tone={listenerProtoTone(item.protocol)} className="text-[10px]">
                        {listenerProtoLabel(item.protocol)}
                      </Badge>
                      {item.xdp ? (
                        <Badge tone="purple" className="text-[10px] mono">
                          XDP · {item.xdp.engine === 'af_xdp' ? 'AF_XDP' : 'PassFilter'}
                        </Badge>
                      ) : (
                        <Badge tone="neutral" className="text-[10px] mono">
                          Socket
                        </Badge>
                      )}
                      {item.tls_enabled && (
                        <Badge tone="green" className="text-[10px]">
                          <ShieldCheck className="w-2.5 h-2.5" /> TLS
                        </Badge>
                      )}
                    </div>
                  </td>

                  <td className="py-2.5 px-3 align-middle whitespace-nowrap">
                    <div className="mono text-[12.5px] text-[#24292E] dark:text-[#E6E9F0]">
                      {item.address}
                    </div>
                    <div className="text-[10.5px] text-slate-400 dark:text-[#7D8596] mt-0.5">
                      Updated {formatRelativeTime(item.updated_at)}
                    </div>
                  </td>

                  <td className="py-2.5 px-3 align-middle whitespace-nowrap">
                    {item.protocol === 'tcp' || item.protocol === 'udp' || item.protocol === 'etp' ? (
                      <span className="text-xs text-slate-400 dark:text-[#7D8596] mono">
                        L4 direct tunnel
                      </span>
                    ) : (
                      <div className="space-y-1">
                        <div className="flex items-center gap-1">
                          {streamList.length > 0 ? (
                            streamList.map((s) => (
                              <Badge key={s} tone="purple" className="text-[10px]">
                                {s}
                              </Badge>
                            ))
                          ) : (
                            <span className="text-[11.5px] text-slate-500 dark:text-[#8E95A5]">
                              buffered
                            </span>
                          )}
                        </div>
                        <div className="inline-flex items-center gap-1 text-[10.5px] mono text-slate-400 dark:text-[#7D8596]">
                          <Activity className="w-2.5 h-2.5" />
                          sampling{' '}
                          {item.telemetry_sampling
                            ? `${Math.round(item.telemetry_sampling.rate * 100)}%`
                            : 'unset'}
                        </div>
                      </div>
                    )}
                  </td>

                  <td className="py-2.5 px-3 align-middle whitespace-nowrap">
                    {attached.length > 0 ? (
                      <Badge tone="emerald" className="mono">
                        <RouteIcon className="w-3 h-3" /> {attached.length}{' '}
                        {attached.length === 1 ? 'route' : 'routes'}
                      </Badge>
                    ) : (
                      <Badge tone="neutral">No routes</Badge>
                    )}
                  </td>

                  <td
                    className="py-2.5 px-2.5 align-middle whitespace-nowrap"
                    onClick={(e) => e.stopPropagation()}
                  >
                    {canWrite && (
                      <div className="flex items-center gap-1">
                        <Button
                          size="sm"
                          title="Edit listener"
                          aria-label={`Edit ${item.id}`}
                          onClick={() => navigate(`/listeners/${encodeURIComponent(item.id)}`)}
                        >
                          <Pencil className="w-3 h-3" />
                        </Button>
                        <Button
                          size="sm"
                          title="Duplicate listener"
                          aria-label={`Duplicate ${item.id}`}
                          onClick={() =>
                            navigate(`/listeners/new?duplicate=${encodeURIComponent(item.id)}`)
                          }
                        >
                          <Copy className="w-3 h-3" />
                        </Button>
                        <Button
                          size="sm"
                          variant="danger"
                          title="Delete listener"
                          aria-label={`Delete ${item.id}`}
                          onClick={() => setDeleteTarget(item)}
                        >
                          <Trash2 className="w-3 h-3" />
                        </Button>
                      </div>
                    )}
                  </td>
                </tr>
              );
            })}
          </Table>
        )}
      </Panel>

      <ConfirmDialog
        open={Boolean(deleteTarget)}
        title="Delete Draft Listener?"
        message={`Delete listener "${deleteTarget?.id}" (${deleteTarget?.address}) from the Working Draft?`}
        confirmLabel="Delete Listener"
        onCancel={() => setDeleteTarget(null)}
        onConfirm={() => void confirmRemove()}
      />
    </div>
  );
}
