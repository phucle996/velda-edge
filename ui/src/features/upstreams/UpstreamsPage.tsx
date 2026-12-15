import { useEffect, useMemo, useState } from 'react';
import { useNavigate } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import {
  Clock,
  Copy,
  Globe,
  HeartPulse,
  Pencil,
  Plus,
  Route as RouteIcon,
  Search,
  Server,
  ShieldCheck,
  Trash2,
} from 'lucide-react';
import { apiRequest, formatRelativeTime } from '../../api/client';
import type { ListResponse, Route, Upstream } from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import {
  Badge,
  Button,
  ConfirmDialog,
  EmptyState,
  Input,
  PageHeader,
  Panel,
  Select,
  Table,
  sortRows,
  type SortState,
} from '../../components/ui';
import { appProtoLabel, appProtoTone, formatDurationMs } from './schema';

type ProtoGroupFilter = 'all' | 'http' | 'grpc' | 'l4' | 'disabled';
type ModeFilter = 'all' | 'endpoints' | 'dns';

function protoGroup(u: Upstream): 'http' | 'grpc' | 'l4' {
  if (u.application_protocol === 'grpc_h2' || u.application_protocol === 'grpc_h3') return 'grpc';
  if (u.application_protocol === 'tcp' || u.application_protocol === 'udp') return 'l4';
  return 'http';
}

export function UpstreamsPage() {
  const { can } = useAuth();
  const { t } = useTranslation();
  const navigate = useNavigate();
  const canWrite = can('upstreams:write');

  const [items, setItems] = useState<Upstream[]>([]);
  const [routes, setRoutes] = useState<Route[]>([]);
  const [protoFilter, setProtoFilter] = useState<ProtoGroupFilter>('all');
  const [modeFilter, setModeFilter] = useState<ModeFilter>('all');
  const [search, setSearch] = useState('');
  const [sort, setSort] = useState<SortState | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<Upstream | null>(null);

  const load = async () => {
    try {
      const [uRes, rRes] = await Promise.all([
        apiRequest<ListResponse<Upstream>>('/api/v1/upstreams?limit=500'),
        can('routes:read')
          ? apiRequest<ListResponse<Route>>('/api/v1/routes?limit=500').catch(() => ({
              items: [] as Route[],
            }))
          : Promise.resolve({ items: [] as Route[] }),
      ]);
      setItems(uRes.items ?? []);
      setRoutes(rRes.items ?? []);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load upstreams');
    }
  };

  useEffect(() => {
    void load();
  }, []);

  const routesByUpstream = useMemo(() => {
    const map = new Map<string, string[]>();
    for (const r of routes) {
      if (!r.upstream_id) continue;
      const list = map.get(r.upstream_id);
      if (list) list.push(r.id);
      else map.set(r.upstream_id, [r.id]);
    }
    return map;
  }, [routes]);

  const counts = useMemo(() => {
    const c = { total: items.length, http: 0, grpc: 0, l4: 0, disabled: 0 };
    for (const u of items) {
      c[protoGroup(u)] += 1;
      if (!u.enabled) c.disabled += 1;
    }
    return c;
  }, [items]);

  const confirmRemove = async () => {
    if (!deleteTarget) return;
    try {
      await apiRequest(`/api/v1/upstreams/${encodeURIComponent(deleteTarget.id)}`, {
        method: 'DELETE',
      });
      toast.success(`Deleted ${deleteTarget.id}`);
      setDeleteTarget(null);
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete upstream');
    }
  };

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    const list = items.filter((i) => {
      if (protoFilter === 'disabled' && i.enabled) return false;
      if (protoFilter !== 'all' && protoFilter !== 'disabled' && protoGroup(i) !== protoFilter) {
        return false;
      }
      if (modeFilter !== 'all' && i.mode !== modeFilter) return false;
      if (!q) return true;

      const lbAlgo = String((i.load_balancer as { algorithm?: string })?.algorithm ?? '');
      const dnsHost = String((i.target as { host?: string } | null)?.host ?? '');
      return (
        i.id.toLowerCase().includes(q) ||
        i.application_protocol.toLowerCase().includes(q) ||
        i.transport_protocol.toLowerCase().includes(q) ||
        lbAlgo.toLowerCase().includes(q) ||
        dnsHost.toLowerCase().includes(q) ||
        (i.endpoints ?? []).some((e) => e.address.toLowerCase().includes(q))
      );
    });

    return sortRows(list, sort, {
      id: (i) => i.id,
      targets: (i) =>
        i.mode === 'endpoints'
          ? (i.endpoints?.length ?? 0)
          : String((i.target as { host?: string } | null)?.host ?? ''),
      policy: (i) => String((i.load_balancer as { algorithm?: string })?.algorithm ?? ''),
      usage: (i) => routesByUpstream.get(i.id)?.length ?? 0,
    });
  }, [items, protoFilter, modeFilter, search, sort, routesByUpstream]);

  const hasActiveFilters =
    protoFilter !== 'all' || modeFilter !== 'all' || search.trim().length > 0;

  return (
    <div className="space-y-4">
      <PageHeader
        title={t('pages.upstreams.title')}
        subtitle={t('pages.upstreams.subtitle')}
        badge={<Badge tone="neutral">{t('common.total', { count: items.length })}</Badge>}
        actions={
          canWrite && (
            <Button variant="primary" onClick={() => navigate('/upstreams/new')}>
              <Plus className="w-3.5 h-3.5" /> {t('pages.upstreams.newBtn')}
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
          <Select
            className="w-36 text-xs"
            value={modeFilter}
            onChange={(e) => setModeFilter(e.target.value as ModeFilter)}
            aria-label="Filter by discovery mode"
          >
            <option value="all">All modes</option>
            <option value="endpoints">Static endpoints</option>
            <option value="dns">Dynamic DNS</option>
          </Select>

          <div className="relative">
            <Search className="w-3.5 h-3.5 text-slate-400 absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
            <Input
              className="w-56 pl-8"
              placeholder="Search ID, endpoint, protocol…"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
            />
          </div>
        </div>
      </div>

      <Panel
        title="Backend Upstreams"
        subtitle="Click any upstream to configure physical endpoints, timeouts, connection pool, health checks, or TLS."
      >
        {filtered.length === 0 ? (
          <EmptyState
            icon={<Server className="w-5 h-5" />}
            title={items.length === 0 ? 'No upstreams configured' : 'No matching upstreams'}
            description={
              items.length === 0
                ? 'Add backend endpoint pools or DNS targets with explicit operational policies.'
                : 'Try adjusting your search or filter criteria.'
            }
            action={
              hasActiveFilters ? (
                <Button
                  size="sm"
                  onClick={() => {
                    setProtoFilter('all');
                    setModeFilter('all');
                    setSearch('');
                  }}
                >
                  Reset filters
                </Button>
              ) : (
                canWrite && (
                  <Button variant="primary" size="sm" onClick={() => navigate('/upstreams/new')}>
                    <Plus className="w-3.5 h-3.5" /> {t('pages.upstreams.newBtn')}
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
              { label: 'Upstream', sortKey: 'id' },
              { label: 'Targets', sortKey: 'targets' },
              { label: 'Policy', sortKey: 'policy' },
              { label: 'Routes', sortKey: 'usage' },
              'Actions',
            ]}
          >
            {filtered.map((item) => {
              const lbAlgo = String(
                (item.load_balancer as { algorithm?: string })?.algorithm ?? 'round_robin',
              );
              const attached = routesByUpstream.get(item.id) ?? [];
              const endpoints = item.endpoints ?? [];
              const hc = (item.health_check ?? {}) as {
                passive?: { enabled?: boolean };
                active?: { enabled?: boolean; check_type?: string };
              };
              const to = (item.timeouts ?? {}) as {
                connect_ms?: number;
                request_ms?: number;
              };
              const hasMtls = Boolean(
                (item.tls as { client_cert_pem?: string } | null)?.client_cert_pem,
              );
              const endpointsTooltip = endpoints
                .map((e) => `${e.address} (weight=${e.weight})`)
                .join('\n');

              return (
                <tr
                  key={item.id}
                  onClick={() => navigate(`/upstreams/${encodeURIComponent(item.id)}`)}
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
                      <Badge tone={appProtoTone(item.application_protocol)} className="text-[10px]">
                        {appProtoLabel(item.application_protocol)}
                      </Badge>
                      {item.transport_protocol !== 'tcp' && (
                        <Badge tone="neutral" className="text-[10px] mono">
                          {item.transport_protocol.toUpperCase()}
                        </Badge>
                      )}
                      {item.tls && (
                        <Badge tone="green" className="text-[10px]">
                          <ShieldCheck className="w-2.5 h-2.5" /> {hasMtls ? 'mTLS' : 'TLS'}
                        </Badge>
                      )}
                    </div>
                  </td>

                  <td className="py-2.5 px-3 align-middle">
                    {item.mode === 'dns' ? (
                      <div className="flex items-center gap-1.5 whitespace-nowrap">
                        <Badge tone="purple" className="text-[10px]">
                          <Globe className="w-2.5 h-2.5" /> DNS
                        </Badge>
                        <span className="mono text-[12px] text-[#24292E] dark:text-[#E6E9F0]">
                          {String((item.target as { host?: string } | null)?.host ?? '')}:
                          {String((item.target as { port?: number } | null)?.port ?? '')}
                        </span>
                      </div>
                    ) : endpoints.length > 0 ? (
                      <div
                        className="flex items-center gap-1.5 whitespace-nowrap"
                        title={endpointsTooltip}
                      >
                        <span className="mono text-[12px] text-[#24292E] dark:text-[#E6E9F0] truncate max-w-[200px]">
                          {endpoints[0].address}
                        </span>
                        {endpoints.length > 1 && (
                          <Badge tone="neutral" className="mono text-[10px]">
                            +{endpoints.length - 1}
                          </Badge>
                        )}
                      </div>
                    ) : (
                      <span className="text-xs text-slate-400">No endpoints</span>
                    )}
                    <div className="text-[10.5px] text-slate-400 dark:text-[#7D8596] mt-0.5 whitespace-nowrap">
                      Updated {formatRelativeTime(item.updated_at)}
                    </div>
                  </td>

                  <td className="py-2.5 px-3 align-middle whitespace-nowrap">
                    <div className="mono text-[12px] text-[#24292E] dark:text-[#E6E9F0]">
                      {lbAlgo}
                    </div>
                    <div className="flex items-center gap-2 mt-0.5 text-[10.5px] text-slate-400 dark:text-[#7D8596] mono">
                      <span className="inline-flex items-center gap-0.5">
                        <Clock className="w-2.5 h-2.5" />
                        {formatDurationMs(to.connect_ms)}/{formatDurationMs(to.request_ms)}
                      </span>
                      {(hc.passive?.enabled || hc.active?.enabled) && (
                        <span className="inline-flex items-center gap-0.5 text-emerald-600 dark:text-emerald-400">
                          <HeartPulse className="w-2.5 h-2.5" />
                          {[hc.passive?.enabled && 'passive', hc.active?.enabled && 'active']
                            .filter(Boolean)
                            .join('+')}
                        </span>
                      )}
                    </div>
                  </td>

                  <td className="py-2.5 px-3 align-middle whitespace-nowrap">
                    {attached.length > 0 ? (
                      <Badge
                        tone="emerald"
                        className="mono"
                      >
                        <RouteIcon className="w-3 h-3" /> {attached.length}{' '}
                        {attached.length === 1 ? 'route' : 'routes'}
                      </Badge>
                    ) : (
                      <Badge tone="neutral">Unused</Badge>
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
                          title="Edit upstream"
                          aria-label={`Edit ${item.id}`}
                          onClick={() => navigate(`/upstreams/${encodeURIComponent(item.id)}`)}
                        >
                          <Pencil className="w-3 h-3" />
                        </Button>
                        <Button
                          size="sm"
                          title="Duplicate upstream"
                          aria-label={`Duplicate ${item.id}`}
                          onClick={() =>
                            navigate(`/upstreams/new?duplicate=${encodeURIComponent(item.id)}`)
                          }
                        >
                          <Copy className="w-3 h-3" />
                        </Button>
                        <Button
                          size="sm"
                          variant="danger"
                          title="Delete upstream"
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
        title="Delete Draft Upstream?"
        message={`Delete upstream "${deleteTarget?.id}" from the Working Draft?`}
        confirmLabel="Delete Upstream"
        onCancel={() => setDeleteTarget(null)}
        onConfirm={() => void confirmRemove()}
      />
    </div>
  );
}
