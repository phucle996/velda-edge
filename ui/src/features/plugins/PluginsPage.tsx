import { useEffect, useMemo, useState } from 'react';
import { useNavigate } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import {
  ArrowRight,
  Cable,
  Globe,
  Layers,
  Plus,
  Puzzle,
  Route as RouteIcon,
  Search,
  Trash2,
} from 'lucide-react';
import { apiRequest, formatRelativeTime } from '../../api/client';
import type { ListResponse, Plugin, Route } from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import {
  Badge,
  Button,
  ConfirmDialog,
  EmptyState,
  Input,
  PageHeader,
  Panel,
  TabBar,
  Table,
  sortRows,
  type SortState,
} from '../../components/ui';
import {
  PLUGIN_CATALOG,
  PLUGIN_CATEGORIES,
  PLUGIN_PHASES,
  categoryIcon,
  findPluginSpec,
  phaseTone,
  type PluginCategory,
  type PluginPhase,
} from './catalog';

type HubTab = 'configured' | 'catalog';

export function PluginsPage() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const { can } = useAuth();
  const canWrite = can('plugins:write');

  const [tab, setTab] = useState<HubTab>('configured');
  const [items, setItems] = useState<Plugin[]>([]);
  const [routes, setRoutes] = useState<Route[]>([]);
  const [phaseFilter, setPhaseFilter] = useState<'all' | PluginPhase>('all');
  const [search, setSearch] = useState('');
  const [sort, setSort] = useState<SortState | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<Plugin | null>(null);

  const [catalogCategory, setCatalogCategory] = useState<'all' | PluginCategory>('all');
  const [catalogPhase, setCatalogPhase] = useState<'all' | PluginPhase>('all');
  const [catalogSearch, setCatalogSearch] = useState('');

  const load = async () => {
    try {
      const [pRes, rRes] = await Promise.all([
        apiRequest<ListResponse<Plugin>>('/api/v1/plugins?limit=500'),
        can('routes:read')
          ? apiRequest<ListResponse<Route>>('/api/v1/routes?limit=500').catch(() => ({
              items: [] as Route[],
              total: 0,
              limit: 500,
              offset: 0,
            }))
          : Promise.resolve({ items: [] as Route[], total: 0, limit: 500, offset: 0 }),
      ]);
      setItems(pRes.items ?? []);
      setRoutes(rRes.items ?? []);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load plugins');
    }
  };

  useEffect(() => {
    void load();
  }, []);

  const usageByPluginId = useMemo(() => {
    const map = new Map<string, string[]>();
    const add = (pid: string, routeId: string) => {
      const list = map.get(pid);
      if (list) {
        if (!list.includes(routeId)) list.push(routeId);
      } else {
        map.set(pid, [routeId]);
      }
    };
    for (const r of routes) {
      for (const pid of r.plugins?.pre_route ?? []) add(pid, r.id);
      for (const pid of r.plugins?.pre_upstream ?? []) add(pid, r.id);
      for (const pid of r.plugins?.post_response ?? []) add(pid, r.id);
    }
    return map;
  }, [routes]);

  const countByKind = useMemo(() => {
    const counts = new Map<string, number>();
    for (const p of items) {
      counts.set(p.kind, (counts.get(p.kind) ?? 0) + 1);
    }
    return counts;
  }, [items]);

  const confirmRemove = async () => {
    if (!deleteTarget) return;
    try {
      await apiRequest(`/api/v1/plugins/${encodeURIComponent(deleteTarget.id)}`, { method: 'DELETE' });
      toast.success(`Deleted plugin ${deleteTarget.id}`);
      setDeleteTarget(null);
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Delete failed');
    }
  };

  const visible = useMemo(() => {
    const q = search.trim().toLowerCase();
    const list = items.filter((i) => {
      if (phaseFilter !== 'all' && i.phase !== phaseFilter) return false;
      if (!q) return true;
      const spec = findPluginSpec(i.kind);
      return (
        i.id.toLowerCase().includes(q) ||
        i.kind.toLowerCase().includes(q) ||
        (spec?.name.toLowerCase().includes(q) ?? false) ||
        (spec?.category.toLowerCase().includes(q) ?? false)
      );
    });
    return sortRows(list, sort, {
      id: (i) => i.id,
      kind: (i) => i.kind,
      phase: (i) => i.phase,
      usage: (i) => (i.phase === 'background' ? 9999 : (usageByPluginId.get(i.id)?.length ?? 0)),
      updated: (i) => Date.parse(i.updated_at),
    });
  }, [items, phaseFilter, search, sort, usageByPluginId]);

  const filteredCatalog = useMemo(() => {
    const q = catalogSearch.trim().toLowerCase();
    return PLUGIN_CATALOG.filter((p) => {
      if (catalogCategory !== 'all' && p.category !== catalogCategory) return false;
      if (catalogPhase !== 'all' && p.phase !== catalogPhase) return false;
      if (!q) return true;
      return (
        p.name.toLowerCase().includes(q) ||
        p.kind.toLowerCase().includes(q) ||
        p.category.toLowerCase().includes(q) ||
        p.phase.toLowerCase().includes(q) ||
        p.description.toLowerCase().includes(q)
      );
    });
  }, [catalogCategory, catalogPhase, catalogSearch]);

  return (
    <div className="space-y-4">
      <PageHeader
        title={t('pages.plugins.title')}
        subtitle={t('pages.plugins.subtitle')}
        badge={<Badge tone="neutral">{t('common.configured', { count: items.length })}</Badge>}
        actions={
          canWrite && (
            <Button variant="primary" onClick={() => setTab('catalog')}>
              <Plus className="w-3.5 h-3.5" /> {t('pages.plugins.newBtn')}
            </Button>
          )
        }
      />

      <TabBar<HubTab>
        active={tab}
        onChange={setTab}
        tabs={[
          { key: 'configured', label: 'Configured Plugins', icon: Puzzle, count: items.length },
          { key: 'catalog', label: 'Plugin Catalog', icon: Layers, count: PLUGIN_CATALOG.length },
        ]}
      />

      {tab === 'configured' ? (
        <div className="space-y-4">
          <div className="flex flex-wrap items-center justify-between gap-3 rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] px-3.5 py-2.5">
            <div className="flex flex-wrap items-center gap-1.5">
              {(['all', ...PLUGIN_PHASES] as const).map((ph) => {
                const count = ph === 'all' ? items.length : items.filter((i) => i.phase === ph).length;
                const active = phaseFilter === ph;
                return (
                  <button
                    key={ph}
                    type="button"
                    onClick={() => setPhaseFilter(ph)}
                    className={`px-2.5 py-1 rounded text-xs font-medium transition-colors cursor-pointer ${
                      active
                        ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white shadow-xs'
                        : 'bg-slate-100 dark:bg-[#141619] text-slate-600 dark:text-[#8E95A5] hover:text-slate-900 dark:hover:text-[#F0F2F5]'
                    }`}
                  >
                    {ph === 'all' ? 'All Phases' : ph} ({count})
                  </button>
                );
              })}
            </div>

            <div className="relative">
              <Search className="w-3.5 h-3.5 text-slate-400 absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
              <Input
                className="w-60 pl-8"
                placeholder="Filter by ID, kind, category…"
                value={search}
                onChange={(e) => setSearch(e.target.value)}
              />
            </div>
          </div>

          <Panel
            title="Plugin Instances"
            subtitle="Click any plugin to configure its parameters or inspect attached routes. Request-phase plugins activate when attached to a Route."
          >
            {visible.length === 0 ? (
              <EmptyState
                icon={<Puzzle className="w-5 h-5" />}
                title={items.length === 0 ? 'No plugins configured yet' : 'No matching plugins'}
                description={`Browse the ${PLUGIN_CATALOG.length} built-in Velda Edge plugins in the Plugin Catalog to configure one.`}
                action={
                  canWrite && (
                    <Button variant="primary" size="sm" onClick={() => setTab('catalog')}>
                      <Plus className="w-3.5 h-3.5" /> Browse Plugin Catalog
                    </Button>
                  )
                }
              />
            ) : (
              <Table
                sort={sort}
                onSort={setSort}
                headers={[
                  { label: 'Plugin', sortKey: 'id' },
                  { label: 'Phase', sortKey: 'phase' },
                  { label: 'Usage', sortKey: 'usage' },
                  'Summary',
                  { label: 'Updated', sortKey: 'updated' },
                  'Actions',
                ]}
              >
                {visible.map((item) => {
                  const spec = findPluginSpec(item.kind);
                  const Icon = categoryIcon(spec?.category ?? '');
                  const attachedRoutes = usageByPluginId.get(item.id) ?? [];
                  const summary = spec ? spec.summarize(item.config ?? {}) : '—';
                  return (
                    <tr
                      key={item.id}
                      onClick={() => navigate(`/plugins/${encodeURIComponent(item.id)}`)}
                      className="hover:bg-slate-50 dark:hover:bg-[#22252B]/70 cursor-pointer"
                    >
                      <td className="py-2.5 px-2.5 align-middle max-w-[240px]">
                        <div className="flex items-center gap-2.5 min-w-0">
                          <div className="w-8 h-8 rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] flex items-center justify-center shrink-0 text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]">
                            <Icon className="w-4 h-4" />
                          </div>
                          <div className="min-w-0">
                            <div className="mono font-medium text-[#24292E] dark:text-[#F0F2F5] truncate">
                              {item.id}
                            </div>
                            <div className="text-[11px] text-slate-500 dark:text-[#8E95A5] truncate">
                              {spec?.name ?? item.kind}{' '}
                              <span className="mono opacity-75">· {item.kind}</span>
                            </div>
                          </div>
                        </div>
                      </td>
                      <td className="py-2.5 px-2.5 align-middle whitespace-nowrap">
                        <Badge tone={phaseTone(item.phase)}>{item.phase}</Badge>
                      </td>
                      <td className="py-2.5 px-2.5 align-middle whitespace-nowrap">
                        {item.phase === 'background' ? (
                          <Badge tone="purple">
                            <Globe className="w-3 h-3" /> Global
                          </Badge>
                        ) : attachedRoutes.length > 0 ? (
                          <Badge
                            tone="emerald"
                            className="mono"
                          >
                            <RouteIcon className="w-3 h-3" /> {attachedRoutes.length}{' '}
                            {attachedRoutes.length === 1 ? 'route' : 'routes'}
                          </Badge>
                        ) : (
                          <Badge tone="neutral">Unattached</Badge>
                        )}
                      </td>
                      <td
                        className="py-2.5 px-2.5 align-middle mono text-[11.5px] text-slate-600 dark:text-[#9DA5B4] max-w-[200px] truncate"
                        title={summary}
                      >
                        {summary}
                      </td>
                      <td className="py-2.5 px-2.5 align-middle text-slate-500 dark:text-[#8E95A5] whitespace-nowrap">
                        {formatRelativeTime(item.updated_at)}
                      </td>
                      <td
                        className="py-2.5 px-2.5 align-middle whitespace-nowrap"
                        onClick={(e) => e.stopPropagation()}
                      >
                        {canWrite && (
                          <Button
                            size="sm"
                            variant="danger"
                            title="Delete plugin"
                            aria-label={`Delete ${item.id}`}
                            onClick={() => setDeleteTarget(item)}
                          >
                            <Trash2 className="w-3 h-3" />
                          </Button>
                        )}
                      </td>
                    </tr>
                  );
                })}
              </Table>
            )}
          </Panel>
        </div>
      ) : (
        <div className="space-y-4">
          <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] p-3 space-y-2.5">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="flex flex-wrap items-center gap-1.5">
                <button
                  type="button"
                  onClick={() => setCatalogCategory('all')}
                  className={`px-2.5 py-1 rounded text-xs font-medium transition-colors cursor-pointer ${
                    catalogCategory === 'all'
                      ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white'
                      : 'bg-slate-100 dark:bg-[#141619] text-slate-600 dark:text-[#8E95A5] hover:text-slate-900 dark:hover:text-[#F0F2F5]'
                  }`}
                >
                  All ({PLUGIN_CATALOG.length})
                </button>
                {PLUGIN_CATEGORIES.map((cat) => {
                  const count = PLUGIN_CATALOG.filter((p) => p.category === cat).length;
                  return (
                    <button
                      key={cat}
                      type="button"
                      onClick={() => setCatalogCategory(cat)}
                      className={`px-2.5 py-1 rounded text-xs font-medium transition-colors cursor-pointer ${
                        catalogCategory === cat
                          ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white'
                          : 'bg-slate-100 dark:bg-[#141619] text-slate-600 dark:text-[#8E95A5] hover:text-slate-900 dark:hover:text-[#F0F2F5]'
                      }`}
                    >
                      {cat} ({count})
                    </button>
                  );
                })}
              </div>

              <div className="relative">
                <Search className="w-3.5 h-3.5 text-slate-400 absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
                <Input
                  className="w-60 pl-8"
                  placeholder={`Search ${PLUGIN_CATALOG.length} plugins…`}
                  value={catalogSearch}
                  onChange={(e) => setCatalogSearch(e.target.value)}
                />
              </div>
            </div>

            <div className="flex flex-wrap items-center gap-1.5 pt-2 border-t border-slate-100 dark:border-[#242830]">
              <span className="text-[11px] font-medium text-slate-400 dark:text-[#6E7687] mr-1">
                Phase:
              </span>
              {(['all', ...PLUGIN_PHASES] as const).map((ph) => (
                <button
                  key={ph}
                  type="button"
                  onClick={() => setCatalogPhase(ph)}
                  className={`px-2 py-0.5 rounded text-[11px] font-medium border transition-colors cursor-pointer ${
                    catalogPhase === ph
                      ? 'border-[var(--velda-accent)] dark:border-[var(--velda-accent-dark)] bg-[var(--velda-accent-soft)] text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]'
                      : 'border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] text-slate-600 dark:text-[#A5AEBE]'
                  }`}
                >
                  {ph === 'all' ? 'All' : ph}
                </button>
              ))}
            </div>
          </div>

          <div className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-3.5">
            {filteredCatalog.map((p) => {
              const Icon = categoryIcon(p.category);
              const existing = countByKind.get(p.kind) ?? 0;
              return (
                <button
                  key={p.kind}
                  type="button"
                  onClick={() => {
                    if (!canWrite) {
                      toast.error('You need plugins:write permission to create a plugin');
                      return;
                    }
                    navigate(`/plugins/new/${encodeURIComponent(p.kind)}`);
                  }}
                  className="group text-left rounded-lg border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] hover:border-[var(--velda-accent)] dark:hover:border-[var(--velda-accent-dark)] p-4 transition-all cursor-pointer flex flex-col justify-between gap-3 shadow-xs hover:shadow-md"
                >
                  <div className="space-y-2.5">
                    <div className="flex items-start justify-between gap-3">
                      <div className="flex items-center gap-3 min-w-0">
                        <div className="w-10 h-10 rounded-lg border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] flex items-center justify-center shrink-0 text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]">
                          <Icon className="w-5 h-5" />
                        </div>
                        <div className="min-w-0">
                          <div className="text-[14px] font-semibold text-[#24292E] dark:text-[#F0F2F5] group-hover:text-[var(--velda-accent)] dark:group-hover:text-[var(--velda-accent-dark)] transition-colors truncate">
                            {p.name}
                          </div>
                          <div className="text-[11px] mono text-slate-400 dark:text-[#7D8596] truncate">
                            {p.kind}
                          </div>
                        </div>
                      </div>
                      <ArrowRight className="w-4 h-4 text-slate-300 dark:text-[#464D5B] group-hover:text-[var(--velda-accent)] dark:group-hover:text-[var(--velda-accent-dark)] group-hover:translate-x-0.5 transition-all shrink-0 mt-1" />
                    </div>
                    <p className="text-xs text-slate-600 dark:text-[#9DA5B4] leading-relaxed line-clamp-2">
                      {p.description}
                    </p>
                  </div>

                  <div className="flex flex-wrap items-center justify-between gap-1.5 pt-2 border-t border-slate-100 dark:border-[#242830]">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <Badge tone={phaseTone(p.phase)}>{p.phase}</Badge>
                      <Badge tone="neutral">{p.category}</Badge>
                      {p.allowedEtpKinds && (
                        <Badge tone="purple">
                          <Cable className="w-2.5 h-2.5" /> ETP
                        </Badge>
                      )}
                    </div>
                    {existing > 0 && <Badge tone="emerald">{existing} configured</Badge>}
                  </div>
                </button>
              );
            })}
          </div>
        </div>
      )}

      <ConfirmDialog
        open={Boolean(deleteTarget)}
        title="Delete Draft Plugin?"
        message={`Delete plugin "${deleteTarget?.id}" (${deleteTarget?.kind}) from the Working Draft?`}
        confirmLabel="Delete Plugin"
        onCancel={() => setDeleteTarget(null)}
        onConfirm={() => void confirmRemove()}
      />
    </div>
  );
}
