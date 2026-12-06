import { useEffect, useMemo, useState } from 'react';
import { toast } from 'sonner';
import {
  ArrowRight,
  CheckCircle2,
  Database,
  LayoutGrid,
  Plus,
  Search,
  Settings2,
  Trash2,
  XCircle,
  Zap,
} from 'lucide-react';
import { apiRequest } from '../../../api/client';
import type { ListResponse, ObsConnection, ObsSignal } from '../../../api/types';
import { useAuth } from '../../../auth/AuthContext';
import {
  Badge,
  Button,
  ConfirmDialog,
  EmptyState,
  Input,
  PageHeader,
  TabBar,
} from '../../../components/ui';
import { OBS_CATALOG, getCatalogItem, type ProviderCatalogItem } from './catalog';
import { ConnectionSetup } from './ConnectionSetup';

type MainTab = 'configured' | 'catalog';
type SignalFilter = '' | ObsSignal;

interface QuickProbeState {
  ok: boolean;
  label: string;
}

export function ConnectionsPage() {
  const { can } = useAuth();
  const canWrite = can('observability:connections:write');

  const [tab, setTab] = useState<MainTab>('configured');
  const [items, setItems] = useState<ObsConnection[]>([]);
  const [search, setSearch] = useState('');
  const [signalFilter, setSignalFilter] = useState<SignalFilter>('');
  const [probeMap, setProbeMap] = useState<Record<string, QuickProbeState>>({});
  const [probingId, setProbingId] = useState<string | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<ObsConnection | null>(null);

  const [setupState, setSetupState] = useState<{
    catalogItem: ProviderCatalogItem;
    initial: ObsConnection | null;
  } | null>(null);

  const load = async () => {
    try {
      const res = await apiRequest<ListResponse<ObsConnection>>('/api/v1/obs/connections');
      setItems(res.items ?? []);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load data sources');
    }
  };

  useEffect(() => {
    void load();
  }, []);

  const testConn = async (item: ObsConnection) => {
    setProbingId(item.id);
    try {
      const res = await apiRequest<{ ok: boolean; status_code?: number; latency_ms: number; error?: string }>(
        `/api/v1/obs/connections/${encodeURIComponent(item.id)}/test`,
        { method: 'POST' },
      );
      if (res.ok) {
        setProbeMap((prev) => ({
          ...prev,
          [item.id]: { ok: true, label: `OK · ${res.latency_ms}ms` },
        }));
        toast.success(`${item.name} reachable (HTTP ${res.status_code}, ${res.latency_ms}ms)`);
      } else {
        setProbeMap((prev) => ({
          ...prev,
          [item.id]: { ok: false, label: res.status_code ? `HTTP ${res.status_code}` : 'Unreachable' },
        }));
        toast.error(`${item.name} probe failed: ${res.error ?? `HTTP ${res.status_code}`}`);
      }
    } catch (err) {
      setProbeMap((prev) => ({ ...prev, [item.id]: { ok: false, label: 'Error' } }));
      toast.error(err instanceof Error ? err.message : 'Connection test failed');
    } finally {
      setProbingId(null);
    }
  };

  const confirmRemove = async () => {
    if (!deleteTarget) return;
    try {
      await apiRequest(`/api/v1/obs/connections/${encodeURIComponent(deleteTarget.id)}`, { method: 'DELETE' });
      toast.success(`Deleted ${deleteTarget.name}`);
      if (setupState?.initial?.id === deleteTarget.id) {
        setSetupState(null);
      }
      setDeleteTarget(null);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete data source');
    }
  };

  const filteredItems = useMemo(() => {
    const q = search.trim().toLowerCase();
    return items.filter((item) => {
      if (signalFilter && item.signal !== signalFilter) return false;
      if (!q) return true;
      return (
        item.name.toLowerCase().includes(q) ||
        item.provider.toLowerCase().includes(q) ||
        item.endpoint.toLowerCase().includes(q)
      );
    });
  }, [items, search, signalFilter]);

  const filteredCatalog = useMemo(() => {
    const q = search.trim().toLowerCase();
    return OBS_CATALOG.filter((c) => {
      if (signalFilter && !c.supportedSignals.includes(signalFilter)) return false;
      if (!q) return true;
      return (
        c.name.toLowerCase().includes(q) ||
        c.provider.toLowerCase().includes(q) ||
        c.tagline.toLowerCase().includes(q) ||
        c.tags.some((t) => t.toLowerCase().includes(q))
      );
    });
  }, [search, signalFilter]);

  if (setupState) {
    return (
      <>
        <ConnectionSetup
          catalogItem={setupState.catalogItem}
          initial={setupState.initial}
          canWrite={canWrite}
          onBack={() => {
            setSetupState(null);
            setTab('configured');
            void load();
          }}
          onSaved={(saved) => {
            setSetupState({ catalogItem: getCatalogItem(saved.provider), initial: saved });
            void load();
          }}
          onDelete={(conn) => setDeleteTarget(conn)}
        />
        <ConfirmDialog
          open={Boolean(deleteTarget)}
          title="Delete Observability Data Source?"
          message={`Delete connection "${deleteTarget?.name}" (${deleteTarget?.endpoint})?`}
          confirmLabel="Delete Connection"
          onCancel={() => setDeleteTarget(null)}
          onConfirm={() => void confirmRemove()}
        />
      </>
    );
  }

  return (
    <div className="space-y-4">
      <PageHeader
        title="Observability Connections"
        subtitle="Browse observability data sources and configure Prometheus, VictoriaMetrics, Mimir, Loki, ClickHouse, Elasticsearch, Tempo, and Jaeger"
        actions={
          canWrite && (
            <Button variant="primary" onClick={() => setTab('catalog')}>
              <Plus className="w-3.5 h-3.5" /> Add Data Source
            </Button>
          )
        }
      />

      <TabBar<MainTab>
        active={tab}
        onChange={setTab}
        tabs={[
          { key: 'configured', label: 'Data Sources', icon: Database, count: items.length },
          { key: 'catalog', label: 'Add New Connection', icon: LayoutGrid, count: OBS_CATALOG.length },
        ]}
      />

      <div className="flex flex-wrap items-center justify-between gap-3 rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] px-3.5 py-2.5">
        <div className="relative flex-1 min-w-[220px] max-w-md">
          <Search className="w-3.5 h-3.5 text-slate-400 dark:text-[#6E7687] absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
          <Input
            className="w-full pl-8"
            placeholder={
              tab === 'configured'
                ? 'Search configured data sources by name, provider, or URL…'
                : 'Filter catalog (Prometheus, Loki, ClickHouse, Tempo, PromQL…)'
            }
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
        </div>

        <div className="inline-flex items-center rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#111217] p-0.5">
          {([
            ['', 'All Signals'],
            ['metrics', 'Metrics'],
            ['logs', 'Logs'],
            ['traces', 'Traces'],
          ] as const).map(([val, label]) => (
            <button
              key={val || 'all'}
              type="button"
              onClick={() => setSignalFilter(val)}
              className={`px-2.5 py-1 rounded text-xs font-medium transition-colors cursor-pointer ${
                signalFilter === val
                  ? 'bg-[#3871DC] text-white shadow-xs'
                  : 'text-slate-600 hover:text-slate-900 dark:text-[#8E95A5] dark:hover:text-[#F0F2F5]'
              }`}
            >
              {label}
            </button>
          ))}
        </div>
      </div>

      {tab === 'configured' && (
        <div className="space-y-2.5">
          {filteredItems.length === 0 ? (
            <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] p-6">
              <EmptyState
                icon={<Database className="w-5 h-5" />}
                title={items.length === 0 ? 'No data sources configured yet' : 'No matching data sources'}
                description="Choose a backend from the Add New Connection catalog to start querying live metrics, logs, and traces."
                action={
                  canWrite && (
                    <Button variant="primary" size="sm" onClick={() => setTab('catalog')}>
                      <Plus className="w-3.5 h-3.5" /> Browse Catalog
                    </Button>
                  )
                }
              />
            </div>
          ) : (
            filteredItems.map((item) => {
              const cat = getCatalogItem(item.provider);
              const probe = probeMap[item.id];
              const authType = String(item.auth?.type ?? 'none');
              return (
                <div
                  key={item.id}
                  onClick={() => setSetupState({ catalogItem: cat, initial: item })}
                  className="group flex flex-wrap items-center justify-between gap-4 rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] hover:border-[#3871DC]/60 dark:hover:border-[#5794F2]/60 px-4 py-3.5 transition-colors cursor-pointer"
                >
                  <div className="flex items-center gap-3.5 min-w-0 flex-1">
                    <div
                      className={`w-10 h-10 rounded-lg flex items-center justify-center font-bold text-xs mono ring-1 shrink-0 ${cat.accentBg} ${cat.accentText} ${cat.accentRing}`}
                    >
                      {cat.shortCode}
                    </div>
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="text-[13.5px] font-semibold text-[#24292E] dark:text-[#F0F2F5] group-hover:text-[#3871DC] dark:group-hover:text-[#73A7FF] transition-colors">
                          {item.name}
                        </span>
                        <Badge tone="blue">{item.signal}</Badge>
                        <Badge tone="neutral">{cat.name}</Badge>
                        {item.is_default && <Badge tone="emerald">default</Badge>}
                        {!item.enabled && <Badge tone="rose">disabled</Badge>}
                        {probe && (
                          <Badge tone={probe.ok ? 'emerald' : 'rose'}>
                            {probe.ok ? (
                              <CheckCircle2 className="w-3 h-3" />
                            ) : (
                              <XCircle className="w-3 h-3" />
                            )}
                            {probe.label}
                          </Badge>
                        )}
                      </div>
                      <div className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-0.5 text-[11.5px] mono text-slate-500 dark:text-[#8E95A5]">
                        <span className="truncate max-w-md">{item.endpoint}</span>
                        <span>·</span>
                        <span>auth={authType}</span>
                        {Boolean(item.settings?.tenant_id || item.settings?.org_id) && (
                          <>
                            <span>·</span>
                            <span>tenant={String(item.settings?.tenant_id || item.settings?.org_id)}</span>
                          </>
                        )}
                      </div>
                    </div>
                  </div>

                  <div
                    className="flex items-center gap-1.5 shrink-0"
                    onClick={(e) => e.stopPropagation()}
                  >
                    <Button
                      size="sm"
                      onClick={() => void testConn(item)}
                      disabled={probingId === item.id}
                    >
                      <Zap className="w-3 h-3" /> {probingId === item.id ? 'Testing…' : 'Test'}
                    </Button>
                    <Button
                      size="sm"
                      variant="secondary"
                      onClick={() => setSetupState({ catalogItem: cat, initial: item })}
                    >
                      <Settings2 className="w-3 h-3" /> Configure
                    </Button>
                    {canWrite && (
                      <Button size="sm" variant="danger" onClick={() => setDeleteTarget(item)}>
                        <Trash2 className="w-3 h-3" />
                      </Button>
                    )}
                  </div>
                </div>
              );
            })
          )}
        </div>
      )}

      {tab === 'catalog' && (
        <div className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-3.5">
          {filteredCatalog.map((cat) => {
            const existingCount = items.filter((i) => i.provider === cat.provider).length;
            return (
              <div
                key={cat.provider}
                onClick={() => {
                  if (!canWrite) {
                    toast.error('You need observability:connections:write to add a data source');
                    return;
                  }
                  setSetupState({ catalogItem: cat, initial: null });
                }}
                className="group flex flex-col justify-between rounded-lg border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] hover:border-[#3871DC] dark:hover:border-[#5794F2] p-4 transition-all cursor-pointer shadow-xs hover:shadow-md"
              >
                <div className="space-y-3">
                  <div className="flex items-start justify-between gap-3">
                    <div className="flex items-center gap-3 min-w-0">
                      <div
                        className={`w-11 h-11 rounded-lg flex items-center justify-center font-bold text-sm mono ring-1 shrink-0 ${cat.accentBg} ${cat.accentText} ${cat.accentRing}`}
                      >
                        {cat.shortCode}
                      </div>
                      <div className="min-w-0">
                        <div className="text-[14px] font-semibold text-[#24292E] dark:text-[#F0F2F5] group-hover:text-[#3871DC] dark:group-hover:text-[#73A7FF] transition-colors truncate">
                          {cat.name}
                        </div>
                        <div className="text-[11.5px] text-slate-500 dark:text-[#8E95A5] truncate">
                          {cat.tagline}
                        </div>
                      </div>
                    </div>
                    {existingCount > 0 && (
                      <Badge tone="emerald">{existingCount} active</Badge>
                    )}
                  </div>

                  <p className="text-xs leading-relaxed text-slate-600 dark:text-[#A5AEBE]">
                    {cat.description}
                  </p>
                </div>

                <div className="mt-4 pt-3 border-t border-slate-100 dark:border-[#242830] flex items-center justify-between gap-2">
                  <div className="flex flex-wrap items-center gap-1">
                    {cat.supportedSignals.map((sig) => (
                      <Badge key={sig} tone="blue">
                        {sig}
                      </Badge>
                    ))}
                    {cat.tags.slice(0, 2).map((tag) => (
                      <Badge key={tag} tone="neutral">
                        {tag}
                      </Badge>
                    ))}
                  </div>
                  <span className="inline-flex items-center gap-1 text-xs font-medium text-[#3871DC] dark:text-[#5794F2] group-hover:translate-x-0.5 transition-transform shrink-0">
                    Setup <ArrowRight className="w-3.5 h-3.5" />
                  </span>
                </div>
              </div>
            );
          })}
        </div>
      )}

      <ConfirmDialog
        open={Boolean(deleteTarget)}
        title="Delete Observability Data Source?"
        message={`Delete connection "${deleteTarget?.name}" (${deleteTarget?.endpoint})?`}
        confirmLabel="Delete Connection"
        onCancel={() => setDeleteTarget(null)}
        onConfirm={() => void confirmRemove()}
      />
    </div>
  );
}
