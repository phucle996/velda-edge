import { useEffect, useMemo, useState } from 'react';
import { useNavigate } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import {
  ArrowRight,
  Box,
  Clock,
  Copy,
  CornerDownRight,
  Layers,
  List,
  Pencil,
  Plus,
  Puzzle,
  Radio,
  Route as RouteIcon,
  Search,
  Server,
  Trash2,
} from 'lucide-react';
import { apiRequest, formatRelativeTime } from '../../api/client';
import type { Listener, ListResponse, Route, Upstream } from '../../api/types';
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
import { listenerProtoLabel, listenerProtoTone } from '../listeners/schema';
import {
  formatDurationMs,
  getAttachedPlugins,
  getIdleTimeoutMs,
  protocolLabel,
  protocolTone,
  resolveRouteProtocol,
  type RouteProtocol,
} from './schema';

type ProtocolFilter = 'all' | RouteProtocol | 'disabled';
type ViewMode = 'table' | 'grouped';

function MatchRuleBadges({ route, proto }: { route: Route; proto: RouteProtocol }) {
  if (proto === 'tcp' || proto === 'udp' || proto === 'etp') {
    const affType =
      typeof (route.session_affinity as { type?: unknown } | null)?.type === 'string'
        ? String((route.session_affinity as { type?: string }).type)
        : null;
    return (
      <div className="flex flex-wrap items-center gap-1.5">
        <Badge tone={protocolTone(proto)} className="mono">
          DIRECT {proto.toUpperCase()}
        </Badge>
        {proto === 'udp' && affType && (
          <span className="text-[11px] mono text-slate-500 dark:text-[#8E95A5]">
            affinity:{affType}
          </span>
        )}
      </div>
    );
  }

  const parts: { tag: string; value: string; cls: string }[] = [];
  if (route.match?.host) {
    parts.push({
      tag: proto === 'grpc' ? 'AUTH' : 'HOST',
      value: route.match.host,
      cls: 'bg-purple-50 text-purple-700 border-purple-200 dark:bg-[#B877D9]/12 dark:text-[#CA95E5] dark:border-[#B877D9]/30',
    });
  }
  if (route.match?.path) {
    parts.push({
      tag: proto === 'grpc' ? 'METHOD' : 'EXACT',
      value: route.match.path,
      cls: 'bg-emerald-50 text-emerald-700 border-emerald-200 dark:bg-[#73BF69]/12 dark:text-[#73BF69] dark:border-[#73BF69]/30',
    });
  }
  if (route.match?.path_prefix) {
    parts.push({
      tag: proto === 'grpc' ? 'SERVICE' : 'PREFIX',
      value: route.match.path_prefix,
      cls:
        proto === 'grpc'
          ? 'bg-emerald-50 text-emerald-700 border-emerald-200 dark:bg-[#73BF69]/12 dark:text-[#73BF69] dark:border-[#73BF69]/30'
          : 'bg-blue-50 text-blue-700 border-blue-200 dark:bg-[#5794F2]/12 dark:text-[#73A7FF] dark:border-[#5794F2]/30',
    });
  }

  if (parts.length === 0) {
    return <span className="text-xs text-slate-400">—</span>;
  }

  return (
    <div className="flex flex-wrap items-center gap-1.5">
      {parts.map((p) => (
        <span
          key={`${p.tag}:${p.value}`}
          className="inline-flex items-center rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#14171D] overflow-hidden max-w-full"
        >
          <span
            className={`px-1.5 py-0.5 text-[9.5px] font-semibold tracking-wider border-r ${p.cls}`}
          >
            {p.tag}
          </span>
          <span className="px-2 py-0.5 mono text-[11.5px] text-[#24292E] dark:text-[#E6E9F0] truncate max-w-[260px]">
            {p.value}
          </span>
        </span>
      ))}
    </div>
  );
}

function PluginSummaryCell({ route, proto }: { route: Route; proto: RouteProtocol }) {
  if (proto === 'tcp' || proto === 'udp' || proto === 'etp') {
    return <span className="text-xs text-slate-400 dark:text-[#6E7687]">—</span>;
  }
  const { preRoute, preUpstream, postResponse, all } = getAttachedPlugins(route);
  if (all.length === 0) {
    return <span className="text-xs text-slate-400 dark:text-[#6E7687]">None</span>;
  }

  const tooltip = [
    preRoute.length ? `pre_route: ${preRoute.join(', ')}` : '',
    preUpstream.length ? `pre_upstream: ${preUpstream.join(', ')}` : '',
    postResponse.length ? `post_response: ${postResponse.join(', ')}` : '',
  ]
    .filter(Boolean)
    .join('\n');

  return (
    <div className="flex items-center gap-1 flex-wrap" title={tooltip}>
      <Badge tone="amber" className="mono max-w-[180px]">
        <Puzzle className="w-3 h-3 shrink-0" />
        <span className="truncate">{all[0]}</span>
      </Badge>
      {all.length > 1 && (
        <Badge tone="neutral" className="mono shrink-0">
          +{all.length - 1}
        </Badge>
      )}
    </div>
  );
}

function routePrecedenceKey(r: Route): string {
  if (r.kind === 'l4') return `2:${r.match?.protocol ?? ''}:${r.id}`;
  if (r.match?.path) return `0:${r.match.host ?? ''}:${r.match.path}`;
  const pref = r.match?.path_prefix ?? '';
  const invLen = String(9999 - pref.length).padStart(4, '0');
  return `1:${r.match?.host ?? ''}:${invLen}:${pref}`;
}

export function RoutesPage() {
  const { can } = useAuth();
  const { t } = useTranslation();
  const navigate = useNavigate();
  const canWrite = can('routes:write');

  const [items, setItems] = useState<Route[]>([]);
  const [listeners, setListeners] = useState<Listener[]>([]);
  const [upstreams, setUpstreams] = useState<Upstream[]>([]);

  const [protocolFilter, setProtocolFilter] = useState<ProtocolFilter>('all');
  const [listenerFilter, setListenerFilter] = useState('all');
  const [upstreamFilter, setUpstreamFilter] = useState('all');
  const [search, setSearch] = useState('');
  const [viewMode, setViewMode] = useState<ViewMode>('table');
  const [sort, setSort] = useState<SortState | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<Route | null>(null);

  const load = async () => {
    try {
      const [rRes, lRes, uRes] = await Promise.all([
        apiRequest<ListResponse<Route>>('/api/v1/routes?limit=500'),
        apiRequest<ListResponse<Listener>>('/api/v1/listeners?limit=500').catch(() => ({
          items: [] as Listener[],
          total: 0,
        })),
        apiRequest<ListResponse<Upstream>>('/api/v1/upstreams?limit=500').catch(() => ({
          items: [] as Upstream[],
          total: 0,
        })),
      ]);
      setItems(rRes.items ?? []);
      setListeners(lRes.items ?? []);
      setUpstreams(uRes.items ?? []);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load routes');
    }
  };

  useEffect(() => {
    void load();
  }, []);

  const listenerMap = useMemo(() => {
    const map = new Map<string, Listener>();
    for (const l of listeners) map.set(l.id, l);
    return map;
  }, [listeners]);

  const upstreamMap = useMemo(() => {
    const map = new Map<string, Upstream>();
    for (const u of upstreams) map.set(u.id, u);
    return map;
  }, [upstreams]);

  const counts = useMemo(() => {
    const c = { total: items.length, http: 0, grpc: 0, tcp: 0, udp: 0, etp: 0, disabled: 0 };
    for (const r of items) {
      const p = resolveRouteProtocol(r, listenerMap.get(r.listener_id));
      c[p] += 1;
      if (!r.enabled) c.disabled += 1;
    }
    return c;
  }, [items, listenerMap]);

  const openCreate = (presetListenerId?: string) => {
    if (presetListenerId) {
      navigate(`/routes/new?listener=${encodeURIComponent(presetListenerId)}`);
    } else {
      navigate('/routes/new');
    }
  };

  const openEdit = (item: Route) => {
    navigate(`/routes/${encodeURIComponent(item.id)}`);
  };

  const openDuplicate = (item: Route) => {
    navigate(`/routes/new?duplicate=${encodeURIComponent(item.id)}`);
  };

  const confirmRemove = async () => {
    if (!deleteTarget) return;
    try {
      await apiRequest(`/api/v1/routes/${encodeURIComponent(deleteTarget.id)}`, {
        method: 'DELETE',
      });
      toast.success(`Deleted ${deleteTarget.id}`);
      setDeleteTarget(null);
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete route');
    }
  };

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    const list = items.filter((i) => {
      const proto = resolveRouteProtocol(i, listenerMap.get(i.listener_id));
      if (protocolFilter === 'disabled' && i.enabled) return false;
      if (
        protocolFilter !== 'all' &&
        protocolFilter !== 'disabled' &&
        proto !== protocolFilter
      ) {
        return false;
      }
      if (listenerFilter !== 'all' && i.listener_id !== listenerFilter) return false;
      if (upstreamFilter !== 'all' && (i.upstream_id ?? '') !== upstreamFilter) return false;
      if (!q) return true;

      const attached = getAttachedPlugins(i).all;
      return (
        i.id.toLowerCase().includes(q) ||
        proto.includes(q) ||
        i.listener_id.toLowerCase().includes(q) ||
        (i.upstream_id ?? '').toLowerCase().includes(q) ||
        (i.container_id ?? '').toLowerCase().includes(q) ||
        (i.etp_id ?? '').toLowerCase().includes(q) ||
        (i.match?.host?.toLowerCase().includes(q) ?? false) ||
        (i.match?.path?.toLowerCase().includes(q) ?? false) ||
        (i.match?.path_prefix?.toLowerCase().includes(q) ?? false) ||
        (i.match?.protocol?.toLowerCase().includes(q) ?? false) ||
        attached.some((pid) => pid.toLowerCase().includes(q))
      );
    });

    return sortRows(list, sort, {
      id: (i) => i.id,
      match: (i) =>
        i.kind === 'l4'
          ? (i.match?.protocol ?? '')
          : [i.match?.host, i.match?.path, i.match?.path_prefix].filter(Boolean).join(' '),
      binding: (i) => `${i.listener_id}->${i.etp_id || i.container_id || i.upstream_id || ''}`,
      plugins: (i) => getAttachedPlugins(i).all.length,
    });
  }, [items, listenerMap, protocolFilter, listenerFilter, upstreamFilter, search, sort]);

  const groupedByListener = useMemo(() => {
    const groups = new Map<string, Route[]>();
    for (const r of filtered) {
      const list = groups.get(r.listener_id);
      if (list) list.push(r);
      else groups.set(r.listener_id, [r]);
    }
    return Array.from(groups.entries())
      .sort(([a], [b]) => a.localeCompare(b))
      .map(([listenerId, routes]) => ({
        listenerId,
        listener: listenerMap.get(listenerId),
        routes: [...routes].sort((a, b) =>
          routePrecedenceKey(a).localeCompare(routePrecedenceKey(b)),
        ),
      }));
  }, [filtered, listenerMap]);

  const hasActiveFilters =
    protocolFilter !== 'all' ||
    listenerFilter !== 'all' ||
    upstreamFilter !== 'all' ||
    search.trim().length > 0;

  return (
    <div className="space-y-4">
      <PageHeader
        title={t('pages.routes.title')}
        subtitle={t('pages.routes.subtitle')}
        badge={<Badge tone="neutral">{t('common.total', { count: items.length })}</Badge>}
        actions={
          canWrite && (
            <Button variant="primary" onClick={() => openCreate()}>
              <Plus className="w-3.5 h-3.5" /> {t('pages.routes.newBtn')}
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
              { key: 'tcp', label: 'TCP', count: counts.tcp },
              { key: 'udp', label: 'UDP', count: counts.udp },
              { key: 'etp', label: 'ETP', count: counts.etp },
              ...(counts.disabled > 0
                ? [{ key: 'disabled' as const, label: 'Disabled', count: counts.disabled }]
                : []),
            ] as const
          ).map((pill) => {
            const active = protocolFilter === pill.key;
            return (
              <button
                key={pill.key}
                type="button"
                onClick={() => setProtocolFilter(pill.key)}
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
            className="w-40 text-xs"
            value={listenerFilter}
            onChange={(e) => setListenerFilter(e.target.value)}
            aria-label="Filter by listener"
          >
            <option value="all">All listeners</option>
            {listeners.map((l) => (
              <option key={l.id} value={l.id}>
                {l.id}
              </option>
            ))}
          </Select>

          <Select
            className="w-40 text-xs"
            value={upstreamFilter}
            onChange={(e) => setUpstreamFilter(e.target.value)}
            aria-label="Filter by upstream"
          >
            <option value="all">All upstreams</option>
            {upstreams.map((u) => (
              <option key={u.id} value={u.id}>
                {u.id}
              </option>
            ))}
          </Select>

          <div className="relative">
            <Search className="w-3.5 h-3.5 text-slate-400 absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
            <Input
              className="w-52 pl-8"
              placeholder="Search route, path, plugin…"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
            />
          </div>

          <div className="inline-flex items-center rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] p-0.5">
            <button
              type="button"
              onClick={() => setViewMode('table')}
              title="Flat routing table"
              className={`inline-flex items-center gap-1 px-2 py-1 rounded text-[11.5px] font-medium transition-colors cursor-pointer ${
                viewMode === 'table'
                  ? 'bg-white dark:bg-[#22252B] text-[#24292E] dark:text-[#F0F2F5] shadow-xs'
                  : 'text-slate-500 dark:text-[#8E95A5] hover:text-slate-800 dark:hover:text-[#CCCCDC]'
              }`}
            >
              <List className="w-3.5 h-3.5" />
              <span className="hidden sm:inline">Table</span>
            </button>
            <button
              type="button"
              onClick={() => setViewMode('grouped')}
              title="Group routes by listener"
              className={`inline-flex items-center gap-1 px-2 py-1 rounded text-[11.5px] font-medium transition-colors cursor-pointer ${
                viewMode === 'grouped'
                  ? 'bg-white dark:bg-[#22252B] text-[#24292E] dark:text-[#F0F2F5] shadow-xs'
                  : 'text-slate-500 dark:text-[#8E95A5] hover:text-slate-800 dark:hover:text-[#CCCCDC]'
              }`}
            >
              <Layers className="w-3.5 h-3.5" />
              <span className="hidden sm:inline">By Listener</span>
            </button>
          </div>
        </div>
      </div>

      {filtered.length === 0 ? (
        <Panel>
          <EmptyState
            icon={<RouteIcon className="w-5 h-5" />}
            title={items.length === 0 ? 'No routes configured' : 'No matching routes'}
            description={
              items.length === 0
                ? 'Connect a Listener to an Upstream with explicit match rules and phased plugins.'
                : 'Try adjusting your search or filter criteria.'
            }
            action={
              hasActiveFilters ? (
                <Button
                  size="sm"
                  onClick={() => {
                    setProtocolFilter('all');
                    setListenerFilter('all');
                    setUpstreamFilter('all');
                    setSearch('');
                  }}
                >
                  Reset filters
                </Button>
              ) : (
                canWrite && (
                  <Button variant="primary" size="sm" onClick={() => openCreate()}>
                    <Plus className="w-3.5 h-3.5" /> {t('pages.routes.newBtn')}
                  </Button>
                )
              )
            }
          />
        </Panel>
      ) : viewMode === 'table' ? (
        <Panel
          title="Routing Table"
          subtitle="Click any route to inspect or edit match rules, timeouts, and ordered plugin chains."
        >
          <Table
            sort={sort}
            onSort={setSort}
            headers={[
              { label: 'Route', sortKey: 'id' },
              { label: 'Match Rule', sortKey: 'match' },
              { label: 'Binding', sortKey: 'binding' },
              { label: 'Plugins', sortKey: 'plugins' },
              'Actions',
            ]}
          >
            {filtered.map((item) => {
              const listener = listenerMap.get(item.listener_id);
              const upstream = item.upstream_id ? upstreamMap.get(item.upstream_id) : undefined;
              const proto = resolveRouteProtocol(item, listener);
              const idleMs = getIdleTimeoutMs(item);
              return (
                <tr
                  key={item.id}
                  onClick={() => openEdit(item)}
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
                      <Badge tone={protocolTone(proto)} className="text-[10px]">
                        {protocolLabel(proto)}
                      </Badge>
                      <span
                        className="inline-flex items-center gap-0.5 text-[10.5px] mono text-slate-400 dark:text-[#7D8596]"
                        title={`Downstream idle timeout: ${idleMs ?? 'unset'} ms · Updated ${formatRelativeTime(item.updated_at)}`}
                      >
                        <Clock className="w-2.5 h-2.5" /> {formatDurationMs(idleMs)}
                      </span>
                    </div>
                  </td>

                  <td className="py-2.5 px-3 align-middle">
                    <MatchRuleBadges route={item} proto={proto} />
                  </td>

                  <td className="py-2.5 px-3 align-middle">
                    <div className="space-y-0.5 whitespace-nowrap">
                      <div className="flex items-center gap-1.5 text-[12px] mono text-slate-600 dark:text-[#B8BFCC]">
                        <Radio className="w-3 h-3 text-blue-500 shrink-0" />
                        <span>{item.listener_id}</span>
                        {listener?.address && (
                          <span className="text-[10.5px] text-slate-400 dark:text-[#6E7687]">
                            {listener.address.includes(':')
                              ? `:${listener.address.split(':').pop()}`
                              : listener.address}
                          </span>
                        )}
                      </div>
                      <div className="flex items-center gap-1.5 text-[12px] mono text-[#24292E] dark:text-[#F0F2F5] pl-1">
                        {item.etp_id ? (
                          <>
                            <CornerDownRight className="w-3 h-3 text-amber-500 shrink-0" />
                            <span>{item.etp_id}</span>
                            <Badge tone="amber" className="text-[9.5px]">
                              etp
                            </Badge>
                          </>
                        ) : item.container_id ? (
                          <>
                            <Box className="w-3 h-3 text-purple-500 shrink-0" />
                            <span>{item.container_id}</span>
                            <Badge tone="purple" className="text-[9.5px]">
                              container
                            </Badge>
                          </>
                        ) : (
                          <>
                            <CornerDownRight className="w-3 h-3 text-emerald-500 shrink-0" />
                            <span>{item.upstream_id}</span>
                            {upstream && (
                              <span className="text-[10.5px] text-slate-400 dark:text-[#6E7687]">
                                {upstream.application_protocol}
                              </span>
                            )}
                          </>
                        )}
                      </div>
                    </div>
                  </td>

                  <td className="py-2.5 px-3 align-middle">
                    <PluginSummaryCell route={item} proto={proto} />
                  </td>

                  <td
                    className="py-2.5 px-2.5 align-middle whitespace-nowrap"
                    onClick={(e) => e.stopPropagation()}
                  >
                    {canWrite && (
                      <div className="flex items-center gap-1">
                        <Button
                          size="sm"
                          title="Edit route"
                          aria-label={`Edit ${item.id}`}
                          onClick={() => openEdit(item)}
                        >
                          <Pencil className="w-3 h-3" />
                        </Button>
                        <Button
                          size="sm"
                          title="Duplicate route"
                          aria-label={`Duplicate ${item.id}`}
                          onClick={() => openDuplicate(item)}
                        >
                          <Copy className="w-3 h-3" />
                        </Button>
                        <Button
                          size="sm"
                          variant="danger"
                          title="Delete route"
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
        </Panel>
      ) : (
        <div className="space-y-3">
          {groupedByListener.map(({ listenerId, listener, routes }) => (
            <div
              key={listenerId}
              className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] overflow-hidden"
            >
              <div className="flex flex-wrap items-center justify-between gap-2 px-4 py-2.5 border-b border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/70 dark:bg-[#14171D]">
                <div className="flex flex-wrap items-center gap-2 min-w-0">
                  <Radio className="w-4 h-4 text-blue-500 shrink-0" />
                  <span className="mono text-[13px] font-semibold text-[#24292E] dark:text-[#F0F2F5]">
                    {listenerId}
                  </span>
                  {listener && (
                    <>
                      <span className="mono text-xs text-slate-500 dark:text-[#8E95A5]">
                        {listener.address}
                      </span>
                      <Badge tone={listenerProtoTone(listener.protocol)}>
                        {listenerProtoLabel(listener.protocol)}
                      </Badge>
                      {listener.tls_enabled && <Badge tone="green">TLS</Badge>}
                    </>
                  )}
                  <Badge tone="neutral">
                    {routes.length} {routes.length === 1 ? 'route' : 'routes'}
                  </Badge>
                </div>

                {canWrite && (
                  <Button size="sm" onClick={() => openCreate(listenerId)}>
                    <Plus className="w-3 h-3" /> Add Route
                  </Button>
                )}
              </div>

              <div className="divide-y divide-slate-100 dark:divide-[#23272e]">
                {routes.map((item) => {
                  const upstream = item.upstream_id ? upstreamMap.get(item.upstream_id) : undefined;
                  const proto = resolveRouteProtocol(item, listener);
                  const idleMs = getIdleTimeoutMs(item);
                  return (
                    <div
                      key={item.id}
                      onClick={() => openEdit(item)}
                      className={`flex flex-wrap items-center justify-between gap-3 px-4 py-2.5 hover:bg-slate-50 dark:hover:bg-[#22252B]/70 transition-colors cursor-pointer ${
                        !item.enabled ? 'opacity-60' : ''
                      }`}
                    >
                      <div className="flex flex-wrap items-center gap-2.5 min-w-0 flex-1">
                        <div className="flex items-center gap-2 min-w-[130px]">
                          <span
                            className={`w-2 h-2 rounded-full shrink-0 ${
                              item.enabled ? 'bg-emerald-500' : 'bg-rose-500'
                            }`}
                          />
                          <span className="mono text-[12.5px] font-medium text-[#24292E] dark:text-[#F0F2F5] whitespace-nowrap">
                            {item.id}
                          </span>
                        </div>

                        <MatchRuleBadges route={item} proto={proto} />

                        <ArrowRight className="w-3.5 h-3.5 text-slate-400 shrink-0" />

                        <span className="inline-flex items-center gap-1.5 rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#14171D] px-2 py-0.5 mono text-[12px] text-[#24292E] dark:text-[#F0F2F5] whitespace-nowrap">
                          {item.etp_id ? (
                            <>
                              <Server className="w-3 h-3 text-amber-500" />
                              {item.etp_id}
                              <span className="text-[10.5px] text-amber-500">· etp</span>
                            </>
                          ) : item.container_id ? (
                            <>
                              <Box className="w-3 h-3 text-purple-500" />
                              {item.container_id}
                              <span className="text-[10.5px] text-purple-500">· container</span>
                            </>
                          ) : (
                            <>
                              <Server className="w-3 h-3 text-emerald-500" />
                              {item.upstream_id}
                              {upstream && (
                                <span className="text-[10.5px] text-slate-400 dark:text-[#6E7687]">
                                  · {upstream.application_protocol}
                                </span>
                              )}
                            </>
                          )}
                        </span>
                      </div>

                      <div className="flex items-center gap-2.5 shrink-0">
                        <PluginSummaryCell route={item} proto={proto} />
                        <span className="text-[11px] mono text-slate-400 dark:text-[#7D8596] whitespace-nowrap">
                          {formatDurationMs(idleMs)}
                        </span>
                        {canWrite && (
                          <div
                            className="flex items-center gap-1"
                            onClick={(e) => e.stopPropagation()}
                          >
                            <Button size="sm" title="Edit route" onClick={() => openEdit(item)}>
                              <Pencil className="w-3 h-3" />
                            </Button>
                            <Button
                              size="sm"
                              title="Duplicate route"
                              onClick={() => openDuplicate(item)}
                            >
                              <Copy className="w-3 h-3" />
                            </Button>
                            <Button
                              size="sm"
                              variant="danger"
                              title="Delete route"
                              onClick={() => setDeleteTarget(item)}
                            >
                              <Trash2 className="w-3 h-3" />
                            </Button>
                          </div>
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
            </div>
          ))}
        </div>
      )}

      <ConfirmDialog
        open={Boolean(deleteTarget)}
        title="Delete Draft Route?"
        message={`Delete route "${deleteTarget?.id}" (${deleteTarget?.listener_id} → ${deleteTarget?.etp_id || deleteTarget?.container_id || deleteTarget?.upstream_id}) from the Working Draft?`}
        confirmLabel="Delete Route"
        onCancel={() => setDeleteTarget(null)}
        onConfirm={() => void confirmRemove()}
      />
    </div>
  );
}
