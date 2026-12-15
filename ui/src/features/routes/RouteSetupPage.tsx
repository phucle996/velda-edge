import { useEffect, useMemo, useState } from 'react';
import { Link, useNavigate, useParams, useSearchParams } from 'react-router-dom';
import { toast } from 'sonner';
import {
  AlertTriangle,
  ArrowDown,
  ArrowLeft,
  ArrowUp,
  Box,
  Code2,
  Copy,
  ExternalLink,
  Plug,
  Puzzle,
  Radio,
  Route as RouteIcon,
  Server,
  Sliders,
  Trash2,
  X,
} from 'lucide-react';
import { apiRequest } from '../../api/client';
import type { Container, ETP, Listener, ListResponse, Plugin, Route, Upstream } from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import {
  Badge,
  Button,
  CommitButton,
  ConfirmDialog,
  Field,
  Input,
  Panel,
  Select,
  Switch,
  TabBar,
} from '../../components/ui';
import {
  buildRoutePayload,
  createDefaultRouteForm,
  duplicateRouteForm,
  formatDurationMs,
  getRouteValidationWarnings,
  hydrateRouteForm,
  isPluginCompatible,
  isUpstreamCompatible,
  protocolLabel,
  protocolTone,
  resolveListenerProtocol,
  type AffinityType,
  type RouteFormState,
} from './schema';

type SetupTab = 'form' | 'preview';
type RequestPhase = 'pre_route' | 'pre_upstream' | 'post_response';

const IDLE_PRESETS = [
  { label: '15s', ms: 15_000 },
  { label: '30s', ms: 30_000 },
  { label: '60s', ms: 60_000 },
  { label: '5m', ms: 300_000 },
  { label: '10m', ms: 600_000 },
];

const PHASE_META: {
  key: RequestPhase;
  field: 'preRoute' | 'preUpstream' | 'postResponse';
  label: string;
  tone: 'blue' | 'amber' | 'purple';
  hint: string;
}[] = [
  {
    key: 'pre_route',
    field: 'preRoute',
    label: 'pre_route',
    tone: 'blue',
    hint: 'Before routing & upstream selection',
  },
  {
    key: 'pre_upstream',
    field: 'preUpstream',
    label: 'pre_upstream',
    tone: 'amber',
    hint: 'Auth, rate limit, request mutation',
  },
  {
    key: 'post_response',
    field: 'postResponse',
    label: 'post_response',
    tone: 'purple',
    hint: 'Compression, CORS, response headers',
  },
];

export function RouteSetupPage() {
  const { id: editId } = useParams<{ id?: string }>();
  const [searchParams] = useSearchParams();
  const presetListenerId = searchParams.get('listener') ?? undefined;
  const duplicateId = searchParams.get('duplicate') ?? undefined;

  const navigate = useNavigate();
  const { can } = useAuth();
  const canWrite = can('routes:write');
  const canCommit = can('changes:commit');

  const isEdit = Boolean(editId);

  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [deleteOpen, setDeleteOpen] = useState(false);
  const [tab, setTab] = useState<SetupTab>('form');

  const [editingRoute, setEditingRoute] = useState<Route | null>(null);
  const [allRoutes, setAllRoutes] = useState<Route[]>([]);
  const [listeners, setListeners] = useState<Listener[]>([]);
  const [upstreams, setUpstreams] = useState<Upstream[]>([]);
  const [containers, setContainers] = useState<Container[]>([]);
  const [etps, setEtps] = useState<ETP[]>([]);
  const [plugins, setPlugins] = useState<Plugin[]>([]);
  const [form, setForm] = useState<RouteFormState>(() => createDefaultRouteForm([], []));

  useEffect(() => {
    let active = true;
    const init = async () => {
      setLoading(true);
      try {
        const [rRes, lRes, uRes, cRes, eRes, pRes] = await Promise.all([
          apiRequest<ListResponse<Route>>('/api/v1/routes?limit=500'),
          apiRequest<ListResponse<Listener>>('/api/v1/listeners?limit=500').catch(() => ({
            items: [] as Listener[],
            total: 0,
          })),
          apiRequest<ListResponse<Upstream>>('/api/v1/upstreams?limit=500').catch(() => ({
            items: [] as Upstream[],
            total: 0,
          })),
          apiRequest<ListResponse<Container>>('/api/v1/containers?limit=500').catch(() => ({
            items: [] as Container[],
            total: 0,
          })),
          apiRequest<ListResponse<ETP>>('/api/v1/etps?limit=500').catch(() => ({
            items: [] as ETP[],
            total: 0,
          })),
          apiRequest<ListResponse<Plugin>>('/api/v1/plugins?limit=500').catch(() => ({
            items: [] as Plugin[],
            total: 0,
          })),
        ]);
        if (!active) return;

        const rList = rRes.items ?? [];
        const lList = lRes.items ?? [];
        const uList = uRes.items ?? [];
        const cList = cRes.items ?? [];
        const eList = eRes.items ?? [];
        const pList = pRes.items ?? [];

        setAllRoutes(rList);
        setListeners(lList);
        setUpstreams(uList);
        setContainers(cList);
        setEtps(eList);
        setPlugins(pList);

        if (editId) {
          const found = rList.find((r) => r.id === editId);
          if (!found) {
            toast.error(`Route "${editId}" not found`);
            navigate('/routes', { replace: true });
            return;
          }
          setEditingRoute(found);
          setForm(
            hydrateRouteForm(
              found,
              lList.find((l) => l.id === found.listener_id),
            ),
          );
        } else if (duplicateId) {
          const source = rList.find((r) => r.id === duplicateId);
          setEditingRoute(null);
          if (source) {
            setForm(
              duplicateRouteForm(
                source,
                new Set(rList.map((r) => r.id)),
                lList.find((l) => l.id === source.listener_id),
              ),
            );
          } else {
            setForm(createDefaultRouteForm(lList, uList, presetListenerId));
          }
        } else {
          setEditingRoute(null);
          setForm(createDefaultRouteForm(lList, uList, presetListenerId));
        }
      } catch (err) {
        toast.error(err instanceof Error ? err.message : 'Failed to load route');
      } finally {
        if (active) setLoading(false);
      }
    };
    void init();
    return () => {
      active = false;
    };
  }, [editId, duplicateId, presetListenerId, navigate]);

  const updateForm = (patch: Partial<RouteFormState>) => {
    setForm((prev) => ({ ...prev, ...patch }));
  };

  const selectedListener = useMemo(
    () => listeners.find((l) => l.id === form.listenerId),
    [listeners, form.listenerId],
  );
  const proto = resolveListenerProtocol(selectedListener) ?? form.fallbackProtocol;
  const isL7 = proto === 'http' || proto === 'grpc';

  const compatibleUpstreams = useMemo(
    () => upstreams.filter((u) => isUpstreamCompatible(u, proto)),
    [upstreams, proto],
  );
  const selectedUpstream = useMemo(
    () => upstreams.find((u) => u.id === form.upstreamId),
    [upstreams, form.upstreamId],
  );
  const selectedContainer = useMemo(
    () => containers.find((c) => c.id === form.containerId),
    [containers, form.containerId],
  );
  const selectedEtp = useMemo(
    () => etps.find((e) => e.id === form.etpId),
    [etps, form.etpId],
  );
  const upstreamOptions = useMemo(() => {
    if (selectedUpstream && !isUpstreamCompatible(selectedUpstream, proto)) {
      return [selectedUpstream, ...compatibleUpstreams];
    }
    return compatibleUpstreams;
  }, [compatibleUpstreams, selectedUpstream, proto]);

  const pluginById = useMemo(() => {
    const map = new Map<string, Plugin>();
    for (const p of plugins) map.set(p.id, p);
    return map;
  }, [plugins]);

  const payload = useMemo(
    () => buildRoutePayload(form, selectedListener),
    [form, selectedListener],
  );
  const warnings = useMemo(
    () => getRouteValidationWarnings(form, listeners, upstreams, plugins),
    [form, listeners, upstreams, plugins],
  );

  const siblingRoutes = useMemo(() => {
    if (!form.listenerId) return [];
    return allRoutes
      .filter((r) => r.listener_id === form.listenerId && r.id !== editingRoute?.id)
      .sort((a, b) => a.id.localeCompare(b.id));
  }, [allRoutes, form.listenerId, editingRoute?.id]);

  const totalPlugins = isL7
    ? form.preRoute.length + form.preUpstream.length + form.postResponse.length
    : 0;

  const handleListenerChange = (nextListenerId: string) => {
    const nextListener = listeners.find((l) => l.id === nextListenerId);
    const nextProto = resolveListenerProtocol(nextListener) ?? form.fallbackProtocol;

    const currentUp = upstreams.find((u) => u.id === form.upstreamId);
    let nextUpstreamId = form.upstreamId;
    if (!currentUp || !isUpstreamCompatible(currentUp, nextProto)) {
      nextUpstreamId = upstreams.find((u) => isUpstreamCompatible(u, nextProto))?.id ?? '';
    }

    const patch: Partial<RouteFormState> = {
      listenerId: nextListenerId,
      upstreamId: nextProto === 'etp' ? '' : nextUpstreamId,
      fallbackProtocol: nextProto,
      ...(nextProto === 'etp'
        ? { targetType: 'etp', containerId: '', etpId: form.etpId || etps[0]?.id || '' }
        : nextProto !== 'http'
          ? { targetType: 'upstream', containerId: '', etpId: '' }
          : { etpId: '' }),
    };

    if (nextProto === 'grpc') {
      const keep = (ids: string[]) =>
        ids.filter((pid) => {
          const p = pluginById.get(pid);
          return !p || isPluginCompatible(p, 'grpc');
        });
      patch.preRoute = keep(form.preRoute);
      patch.preUpstream = keep(form.preUpstream);
      patch.postResponse = keep(form.postResponse);
      if (form.pathMode === 'prefix' && form.pathValue === '/') patch.pathValue = '';
    } else if (nextProto === 'http' && !form.host && !form.pathValue) {
      patch.pathMode = 'prefix';
      patch.pathValue = '/';
    }

    updateForm(patch);
  };

  const movePlugin = (
    field: 'preRoute' | 'preUpstream' | 'postResponse',
    index: number,
    delta: -1 | 1,
  ) => {
    const list = [...form[field]];
    const next = index + delta;
    if (next < 0 || next >= list.length) return;
    [list[index], list[next]] = [list[next], list[index]];
    updateForm({ [field]: list });
  };

  const removePlugin = (field: 'preRoute' | 'preUpstream' | 'postResponse', id: string) => {
    updateForm({ [field]: form[field].filter((x) => x !== id) });
  };

  const attachPlugin = (field: 'preRoute' | 'preUpstream' | 'postResponse', id: string) => {
    if (!id || form[field].includes(id)) return;
    updateForm({ [field]: [...form[field], id] });
  };

  const handleSave = async (message: string) => {
    const targetId = editingRoute ? editingRoute.id : payload.id;
    if (!targetId) {
      toast.error('Route ID is required');
      return;
    }
    setSaving(true);
    try {
      const msg = message.trim() || `routes: ${editingRoute ? 'update' : 'add'} ${targetId}`;
      const headers = { 'X-Commit-Message': msg };
      if (editingRoute) {
        await apiRequest(`/api/v1/routes/${encodeURIComponent(editingRoute.id)}`, {
          method: 'PUT',
          body: payload,
          etag: `"${editingRoute.version}"`,
          headers,
        });
      } else {
        await apiRequest('/api/v1/routes', { method: 'POST', body: payload, headers });
      }
      toast.success(`Committed route ${targetId} ("${msg}")`);
      window.dispatchEvent(new Event('velda:draft-changed'));
      navigate('/routes');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to commit route');
    } finally {
      setSaving(false);
    }
  };

  const confirmDelete = async () => {
    if (!editingRoute) return;
    try {
      await apiRequest(`/api/v1/routes/${encodeURIComponent(editingRoute.id)}`, {
        method: 'DELETE',
      });
      toast.success(`Deleted ${editingRoute.id}`);
      window.dispatchEvent(new Event('velda:draft-changed'));
      navigate('/routes');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete route');
    }
  };

  if (loading) {
    return (
      <div className="space-y-4">
        <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] p-12 text-center text-xs text-slate-500">
          Loading route…
        </div>
      </div>
    );
  }

  const pathVal = form.pathValue.trim();
  const matchPreview =
    proto === 'tcp' || proto === 'udp' || proto === 'etp'
      ? `DIRECT ${proto.toUpperCase()}`
      : proto === 'grpc'
        ? [
            form.host.trim() && `@${form.host.trim()}`,
            pathVal ? (form.pathMode === 'exact' ? `=${pathVal}` : pathVal) : '/*',
          ]
            .filter(Boolean)
            .join(' ')
        : [
            form.host.trim() && form.host.trim(),
            pathVal ? (form.pathMode === 'exact' ? `=${pathVal}` : `${pathVal}*`) : '',
          ]
            .filter(Boolean)
            .join(' ') || 'no match rule';

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3 pb-4 border-b border-[#DCE1E7] dark:border-[#2C3235]">
        <div className="flex items-center gap-3 min-w-0">
          <Button size="sm" variant="secondary" onClick={() => navigate('/routes')}>
            <ArrowLeft className="w-3.5 h-3.5" /> Routes
          </Button>
          <div className="w-9 h-9 rounded-lg border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] flex items-center justify-center shrink-0 text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]">
            <RouteIcon className="w-4 h-4" />
          </div>
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              <h1 className="text-[18px] font-semibold text-[#24292E] dark:text-[#F0F2F5] truncate mono">
                {isEdit ? editingRoute?.id : duplicateId ? `Clone ${duplicateId}` : 'New Route'}
              </h1>
              <Badge tone={protocolTone(proto)} className="mono">
                {protocolLabel(proto)}
              </Badge>
              <Badge tone={form.enabled ? 'green' : 'red'}>
                {form.enabled ? 'enabled' : 'disabled'}
              </Badge>
            </div>
            <p className="text-xs text-slate-500 dark:text-[#8E95A5] truncate">
              Bind a Listener to a compatible Upstream with protocol-specific match rules and ordered plugins.
            </p>
          </div>
        </div>

        <div className="flex items-center gap-2 shrink-0">
          {isEdit && editingRoute && canWrite && (
            <>
              <Button
                size="sm"
                variant="secondary"
                onClick={() => navigate(`/routes/new?duplicate=${encodeURIComponent(editingRoute.id)}`)}
              >
                <Copy className="w-3.5 h-3.5" /> Duplicate
              </Button>
              <Button size="sm" variant="danger" onClick={() => setDeleteOpen(true)}>
                <Trash2 className="w-3.5 h-3.5" /> Delete
              </Button>
            </>
          )}
          {canWrite && (
            <CommitButton
              canCommit={canCommit}
              loading={saving}
              defaultMessage={`routes: ${isEdit ? 'update' : 'add'} ${form.id.trim() || 'route'}`}
              onCommit={(msg) => void handleSave(msg)}
            />
          )}
        </div>
      </div>

      {warnings.length > 0 && (
        <div className="rounded-md border border-amber-300/70 dark:border-amber-500/35 bg-amber-50/80 dark:bg-amber-500/10 px-4 py-3 space-y-1">
          {warnings.map((w) => (
            <div
              key={w}
              className="flex items-start gap-2 text-xs text-amber-800 dark:text-amber-300"
            >
              <AlertTriangle className="w-3.5 h-3.5 shrink-0 mt-0.5" />
              <span>{w}</span>
            </div>
          ))}
        </div>
      )}

      <div className="grid grid-cols-1 lg:grid-cols-[minmax(0,1fr)_310px] gap-5 items-start">
        <div className="space-y-4 min-w-0">
          <TabBar<SetupTab>
            active={tab}
            onChange={setTab}
            tabs={[
              { key: 'form', label: 'Configuration Form', icon: Sliders },
              { key: 'preview', label: 'Compiled JSON Preview', icon: Code2 },
            ]}
          />

          {tab === 'preview' ? (
            <Panel title="Compiled Route Payload" subtitle="Exact JSON submitted to Control Plane & compiled into Velda Edge binary snapshot.">
              <pre className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-[#111217] text-[#CCCCDC] p-4 text-[12px] mono overflow-x-auto leading-relaxed">
                {JSON.stringify(payload, null, 2)}
              </pre>
            </Panel>
          ) : (
            <div className="space-y-4">
              <Panel
                title="Route Binding"
                subtitle="Protocol family is automatically inherited from the selected Listener."
                actions={
                  <label className="inline-flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC] cursor-pointer">
                    <Switch
                      checked={form.enabled}
                      onChange={(enabled) => updateForm({ enabled })}
                      label="Route Enabled"
                      disabled={!canWrite}
                    />
                    <span>Enabled</span>
                  </label>
                }
              >
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3.5">
                  <Field label="Route ID" hint="slug" required>
                    <Input
                      className="mono"
                      value={form.id}
                      onChange={(e) => updateForm({ id: e.target.value })}
                      disabled={isEdit || !canWrite}
                      placeholder={proto === 'grpc' ? 'order-grpc' : 'api-v1'}
                    />
                  </Field>
                  <Field label="Listener" hint="determines protocol" required>
                    <Select
                      value={form.listenerId}
                      disabled={!canWrite}
                      onChange={(e) => handleListenerChange(e.target.value)}
                    >
                      <option value="">Select listener…</option>
                      {listeners
                        .filter((l) => resolveListenerProtocol(l) !== null || l.id === form.listenerId)
                        .map((l) => {
                          const lp = resolveListenerProtocol(l) ?? 'http';
                          return (
                            <option key={l.id} value={l.id}>
                              [{protocolLabel(lp)}] {l.id} ({l.address})
                            </option>
                          );
                        })}
                    </Select>
                  </Field>
                  <Field label="Target Type" hint="upstream · container · etp" required>
                    <div className="inline-flex w-full rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] p-0.5 text-[11.5px]">
                      <button
                        type="button"
                        disabled={!canWrite}
                        onClick={() => updateForm({ targetType: 'upstream' })}
                        className={`flex-1 inline-flex items-center justify-center gap-1.5 py-1.5 rounded font-medium transition-colors cursor-pointer ${
                          form.targetType === 'upstream'
                            ? 'bg-white dark:bg-[#22252B] text-[#24292E] dark:text-[#F0F2F5] shadow-xs'
                            : 'text-slate-500 dark:text-[#8E95A5] hover:text-[#24292E] dark:hover:text-[#F0F2F5]'
                        }`}
                      >
                        <Server className="w-3.5 h-3.5" /> Upstream
                      </button>
                      <button
                        type="button"
                        disabled={!canWrite}
                        onClick={() =>
                          updateForm({
                            targetType: 'container',
                            containerId: form.containerId || containers[0]?.id || '',
                          })
                        }
                        className={`flex-1 inline-flex items-center justify-center gap-1.5 py-1.5 rounded font-medium transition-colors cursor-pointer ${
                          form.targetType === 'container'
                            ? 'bg-white dark:bg-[#22252B] text-[#24292E] dark:text-[#F0F2F5] shadow-xs'
                            : 'text-slate-500 dark:text-[#8E95A5] hover:text-[#24292E] dark:hover:text-[#F0F2F5]'
                        }`}
                      >
                        <Box className="w-3.5 h-3.5" /> Container
                      </button>
                      <button
                        type="button"
                        disabled={!canWrite}
                        onClick={() =>
                          updateForm({
                            targetType: 'etp',
                            etpId: form.etpId || etps[0]?.id || '',
                          })
                        }
                        className={`flex-1 inline-flex items-center justify-center gap-1.5 py-1.5 rounded font-medium transition-colors cursor-pointer ${
                          form.targetType === 'etp'
                            ? 'bg-white dark:bg-[#22252B] text-[#24292E] dark:text-[#F0F2F5] shadow-xs'
                            : 'text-slate-500 dark:text-[#8E95A5] hover:text-[#24292E] dark:hover:text-[#F0F2F5]'
                        }`}
                      >
                        <Plug className="w-3.5 h-3.5" /> ETP
                      </button>
                    </div>
                  </Field>
                  <Field
                    label={
                      form.targetType === 'etp'
                        ? 'ETP Target'
                        : form.targetType === 'container'
                          ? 'Container Target'
                          : 'Upstream Target'
                    }
                    hint={
                      form.targetType === 'etp'
                        ? 'L4 ETP transport'
                        : form.targetType === 'container'
                          ? 'Serverless .wasm target'
                          : 'Backend upstream'
                    }
                    required
                  >
                    {form.targetType === 'etp' ? (
                      <Select
                        value={form.etpId}
                        disabled={!canWrite}
                        onChange={(e) => updateForm({ etpId: e.target.value })}
                      >
                        <option value="">
                          {etps.length === 0 ? 'No ETPs' : 'Select ETP…'}
                        </option>
                        {etps.map((e) => (
                          <option key={e.id} value={e.id}>
                            {e.id} ({e.kind})
                          </option>
                        ))}
                      </Select>
                    ) : form.targetType === 'container' ? (
                      <Select
                        value={form.containerId}
                        disabled={!canWrite}
                        onChange={(e) => updateForm({ containerId: e.target.value })}
                      >
                        <option value="">
                          {containers.length === 0 ? 'No containers' : 'Select container…'}
                        </option>
                        {containers.map((c) => (
                          <option key={c.id} value={c.id}>
                            {c.id} ({c.artifact_sha256.slice(0, 10)}…)
                          </option>
                        ))}
                      </Select>
                    ) : (
                      <Select
                        value={form.upstreamId}
                        disabled={!canWrite}
                        onChange={(e) => updateForm({ upstreamId: e.target.value })}
                      >
                        <option value="">
                          {upstreamOptions.length === 0 ? 'No upstreams' : 'Select upstream…'}
                        </option>
                        {upstreamOptions.map((u) => {
                          const ok = isUpstreamCompatible(u, proto);
                          return (
                            <option key={u.id} value={u.id}>
                              {u.id} ({u.transport_protocol}/{u.application_protocol})
                              {!ok ? ' — incompatible' : ''}
                            </option>
                          );
                        })}
                      </Select>
                    )}
                  </Field>
                </div>
              </Panel>

              {proto === 'http' && (
                <Panel
                  title="HTTP Match Rules"
                  subtitle="Matches on request path (query string ?… is ignored during routing and forwarded upstream intact)."
                >
                  <div className="grid grid-cols-1 sm:grid-cols-[1fr_1.5fr] gap-3">
                    <Field label="Host" hint="optional · e.g. api.velda.io">
                      <Input
                        className="mono"
                        disabled={!canWrite}
                        value={form.host}
                        onChange={(e) => updateForm({ host: e.target.value })}
                        placeholder="api.velda.io"
                      />
                    </Field>
                    <Field
                      label="Path Match"
                      hint={form.pathMode === 'exact' ? 'exact path only' : 'prefix match'}
                    >
                      <div className="flex items-stretch gap-1.5">
                        <div className="inline-flex rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] p-0.5 shrink-0">
                          {(
                            [
                              { key: 'prefix', label: 'Prefix' },
                              { key: 'exact', label: 'Exact' },
                            ] as const
                          ).map((m) => (
                            <button
                              key={m.key}
                              type="button"
                              disabled={!canWrite}
                              onClick={() => updateForm({ pathMode: m.key })}
                              className={`px-2.5 py-1 rounded text-[11.5px] font-medium transition-colors cursor-pointer ${
                                form.pathMode === m.key
                                  ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white'
                                  : 'text-slate-500 dark:text-[#8E95A5] hover:text-slate-900 dark:hover:text-[#F0F2F5]'
                              }`}
                            >
                              {m.label}
                            </button>
                          ))}
                        </div>
                        <Input
                          className="mono flex-1 min-w-0"
                          disabled={!canWrite}
                          value={form.pathValue}
                          onChange={(e) => updateForm({ pathValue: e.target.value })}
                          placeholder={form.pathMode === 'exact' ? '/healthz' : '/api/v1'}
                        />
                      </div>
                    </Field>
                  </div>
                </Panel>
              )}

              {proto === 'grpc' && (
                <Panel
                  title="gRPC Service Routing"
                  subtitle="Routes by gRPC :authority and /package.Service (or exact /package.Service/Method) on GrpcRouter."
                >
                  <div className="grid grid-cols-1 sm:grid-cols-[1fr_1.5fr] gap-3">
                    <Field label="Authority" hint="optional · :authority">
                      <Input
                        className="mono"
                        disabled={!canWrite}
                        value={form.host}
                        onChange={(e) => updateForm({ host: e.target.value })}
                        placeholder="grpc.velda.io"
                      />
                    </Field>
                    <Field
                      label="gRPC Target"
                      hint={
                        form.pathMode === 'exact' ? '/pkg.Service/Method' : '/pkg.Service or /*'
                      }
                    >
                      <div className="flex items-stretch gap-1.5">
                        <div className="inline-flex rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] p-0.5 shrink-0">
                          {(
                            [
                              { key: 'prefix', label: 'Service' },
                              { key: 'exact', label: 'Method' },
                            ] as const
                          ).map((m) => (
                            <button
                              key={m.key}
                              type="button"
                              disabled={!canWrite}
                              onClick={() => updateForm({ pathMode: m.key })}
                              className={`px-2.5 py-1 rounded text-[11.5px] font-medium transition-colors cursor-pointer ${
                                form.pathMode === m.key
                                  ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white'
                                  : 'text-slate-500 dark:text-[#8E95A5] hover:text-slate-900 dark:hover:text-[#F0F2F5]'
                              }`}
                            >
                              {m.label}
                            </button>
                          ))}
                        </div>
                        <Input
                          className="mono flex-1 min-w-0"
                          disabled={!canWrite}
                          value={form.pathValue}
                          onChange={(e) => updateForm({ pathValue: e.target.value })}
                          placeholder={
                            form.pathMode === 'exact'
                              ? '/order.v1.OrderService/Create'
                              : '/order.v1.OrderService'
                          }
                        />
                      </div>
                    </Field>
                  </div>
                </Panel>
              )}

              {(proto === 'tcp' || proto === 'udp' || proto === 'etp') && (
                <Panel
                  title={proto === 'etp' ? 'L4 ETP Forwarding' : `Raw ${proto.toUpperCase()} Forwarding`}
                  subtitle={
                    proto === 'etp'
                      ? `Direct L4 ETP tunnel exposure on ${selectedListener?.address ?? 'this listener'}.`
                      : `Direct L4 ${proto.toUpperCase()} forwarding for all traffic on ${selectedListener?.address ?? 'this listener'}.`
                  }
                >
                  {proto === 'udp' ? (
                    <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                      <Field label="UDP Session Affinity" required>
                        <Select
                          disabled={!canWrite}
                          value={form.affinityType}
                          onChange={(e) =>
                            updateForm({ affinityType: e.target.value as AffinityType })
                          }
                        >
                          <option value="client_ip">client_ip (5-tuple)</option>
                          <option value="token">token (datagram payload slice)</option>
                        </Select>
                      </Field>
                      {form.affinityType === 'token' && (
                        <>
                          <Field label="Byte Offset" hint="0–65534" required>
                            <Input
                              type="number"
                              className="mono"
                              disabled={!canWrite}
                              min={0}
                              max={65534}
                              value={form.affinityOffset}
                              onChange={(e) =>
                                updateForm({ affinityOffset: Number(e.target.value) || 0 })
                              }
                            />
                          </Field>
                          <Field label="Token Length" hint="1–16 bytes" required>
                            <Input
                              type="number"
                              className="mono"
                              disabled={!canWrite}
                              min={1}
                              max={16}
                              value={form.affinityLen}
                              onChange={(e) =>
                                updateForm({ affinityLen: Number(e.target.value) || 0 })
                              }
                            />
                          </Field>
                        </>
                      )}
                    </div>
                  ) : (
                    <div className="text-xs text-slate-500 dark:text-[#8E95A5]">
                      Direct L4 TCP stream proxying (<span className="mono">match.protocol = "tcp"</span>).
                    </div>
                  )}
                </Panel>
              )}

              <Panel
                title="Route Timeouts"
                subtitle="Explicit downstream idle timeout applied to this route (> 0 ms)."
              >
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 items-end">
                  <Field
                    label="Downstream Idle Timeout"
                    hint={formatDurationMs(form.downstreamIdleMs)}
                    required
                  >
                    <Input
                      type="number"
                      className="mono"
                      disabled={!canWrite}
                      min={1}
                      value={form.downstreamIdleMs}
                      onChange={(e) =>
                        updateForm({
                          downstreamIdleMs: e.target.value === '' ? 0 : Number(e.target.value),
                        })
                      }
                    />
                  </Field>
                  <div className="flex flex-wrap gap-1.5 pb-0.5">
                    {IDLE_PRESETS.map((preset) => (
                      <Button
                        key={preset.label}
                        type="button"
                        size="sm"
                        disabled={!canWrite}
                        variant={form.downstreamIdleMs === preset.ms ? 'primary' : 'secondary'}
                        onClick={() => updateForm({ downstreamIdleMs: preset.ms })}
                      >
                        {preset.label}
                      </Button>
                    ))}
                  </div>
                </div>
              </Panel>

              {isL7 && (
                <Panel
                  title="Phased Plugin Pipeline"
                  subtitle={
                    proto === 'grpc'
                      ? 'Plugins execute strictly in listed order. HTTP-only plugins are hidden for gRPC routes.'
                      : 'Plugins execute strictly in listed order within each request/response phase.'
                  }
                >
                  <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
                    {PHASE_META.map((phase) => {
                      const selected = form[phase.field];
                      const available = plugins.filter(
                        (p) =>
                          (p.phase === phase.key || p.phase === 'custom') &&
                          isPluginCompatible(p, proto) &&
                          !selected.includes(p.id),
                      );
                      return (
                        <div
                          key={phase.key}
                          className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/50 dark:bg-[#141619] p-3 flex flex-col justify-between gap-3"
                        >
                          <div className="space-y-2">
                            <div className="flex items-center justify-between gap-1">
                              <Badge tone={phase.tone} className="mono">
                                {phase.label}
                              </Badge>
                              <span className="text-[10.5px] text-slate-400 dark:text-[#7D8596] tabular-nums">
                                {selected.length} active
                              </span>
                            </div>
                            <p className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                              {phase.hint}
                            </p>

                            {selected.length === 0 ? (
                              <div className="rounded border border-dashed border-slate-200 dark:border-[#2C3235] px-2 py-3 text-[11px] text-slate-400 dark:text-[#6E7687] text-center">
                                No plugins attached
                              </div>
                            ) : (
                              <div className="space-y-1.5">
                                {selected.map((pid, idx) => {
                                  const meta = pluginById.get(pid);
                                  const incompatible = meta
                                    ? !isPluginCompatible(meta, proto)
                                    : false;
                                  return (
                                    <div
                                      key={pid}
                                      className={`flex items-center justify-between gap-1 rounded border px-2 py-1.5 ${
                                        incompatible
                                          ? 'border-amber-400/60 bg-amber-50/60 dark:bg-amber-500/10'
                                          : 'border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F]'
                                      }`}
                                    >
                                      <div className="min-w-0">
                                        <Link
                                          to={`/plugins/${encodeURIComponent(pid)}`}
                                          className="text-[11.5px] mono font-medium text-[#24292E] dark:text-[#F0F2F5] hover:text-[var(--velda-accent)] dark:hover:text-[var(--velda-accent-dark)] truncate block"
                                        >
                                          <span className="text-slate-400 mr-1">{idx + 1}.</span>
                                          {pid}
                                        </Link>
                                        {meta && (
                                          <div className="text-[10px] mono text-slate-400 dark:text-[#7D8596] truncate">
                                            {meta.kind}
                                            {incompatible ? ' · http-only' : ''}
                                          </div>
                                        )}
                                      </div>
                                      {canWrite && (
                                        <div className="flex items-center gap-0.5 shrink-0">
                                          <button
                                            type="button"
                                            title="Move up"
                                            disabled={idx === 0}
                                            onClick={() => movePlugin(phase.field, idx, -1)}
                                            className="p-0.5 rounded text-slate-400 hover:text-slate-700 dark:hover:text-white disabled:opacity-25 cursor-pointer"
                                          >
                                            <ArrowUp className="w-3 h-3" />
                                          </button>
                                          <button
                                            type="button"
                                            title="Move down"
                                            disabled={idx === selected.length - 1}
                                            onClick={() => movePlugin(phase.field, idx, 1)}
                                            className="p-0.5 rounded text-slate-400 hover:text-slate-700 dark:hover:text-white disabled:opacity-25 cursor-pointer"
                                          >
                                            <ArrowDown className="w-3 h-3" />
                                          </button>
                                          <button
                                            type="button"
                                            title="Detach plugin"
                                            onClick={() => removePlugin(phase.field, pid)}
                                            className="p-0.5 rounded text-slate-400 hover:text-rose-500 cursor-pointer"
                                          >
                                            <X className="w-3 h-3" />
                                          </button>
                                        </div>
                                      )}
                                    </div>
                                  );
                                })}
                              </div>
                            )}
                          </div>

                          {canWrite && (
                            <Select
                              value=""
                              disabled={available.length === 0}
                              onChange={(e) => attachPlugin(phase.field, e.target.value)}
                              className="text-xs"
                            >
                              <option value="">
                                {available.length === 0
                                  ? 'No compatible plugins left'
                                  : '+ Attach plugin…'}
                              </option>
                              {available.map((p) => (
                                <option key={p.id} value={p.id}>
                                  {p.id} ({p.kind})
                                </option>
                              ))}
                            </Select>
                          )}
                        </div>
                      );
                    })}
                  </div>
                </Panel>
              )}
            </div>
          )}
        </div>

        <aside className="space-y-4">
          <Panel title="Traffic Pipeline">
            <div className="space-y-2.5 text-xs">
              <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] px-3 py-2">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-[10px] uppercase tracking-wider text-slate-400 dark:text-[#7D8596]">
                    Ingress Listener
                  </span>
                  {selectedListener?.tls_enabled && <Badge tone="green">TLS</Badge>}
                </div>
                <div className="flex items-center gap-1.5 mt-1 mono font-medium text-[#24292E] dark:text-[#F0F2F5]">
                  <Radio className="w-3.5 h-3.5 text-blue-500 shrink-0" />
                  <span className="truncate">{selectedListener?.id ?? 'Unbound'}</span>
                </div>
                {selectedListener && (
                  <div className="text-[11px] mono text-slate-500 dark:text-[#8E95A5] mt-0.5">
                    {selectedListener.address} · {selectedListener.protocol}
                  </div>
                )}
              </div>

              <div className="flex justify-center text-slate-400">
                <ArrowDown className="w-3.5 h-3.5" />
              </div>

              <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] px-3 py-2">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-[10px] uppercase tracking-wider text-slate-400 dark:text-[#7D8596]">
                    Router Match
                  </span>
                  <Badge tone={protocolTone(proto)} className="mono">
                    {protocolLabel(proto)}
                  </Badge>
                </div>
                <div className="mono text-[12px] text-[#24292E] dark:text-[#F0F2F5] mt-1 break-all">
                  {matchPreview}
                </div>
                {isL7 && totalPlugins > 0 && (
                  <div className="flex items-center gap-1.5 mt-2 pt-2 border-t border-slate-200/70 dark:border-[#242830] text-[11px] text-amber-600 dark:text-amber-400 mono">
                    <Puzzle className="w-3 h-3 shrink-0" />
                    <span>
                      {form.preRoute.length} pre · {form.preUpstream.length} up ·{' '}
                      {form.postResponse.length} post
                    </span>
                  </div>
                )}
              </div>

              <div className="flex justify-center text-slate-400">
                <ArrowDown className="w-3.5 h-3.5" />
              </div>

              <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] px-3 py-2">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-[10px] uppercase tracking-wider text-slate-400 dark:text-[#7D8596]">
                    {form.targetType === 'etp'
                      ? 'Exposed ETP Transport'
                      : form.targetType === 'container'
                        ? 'Serverless Container'
                        : 'Backend Upstream'}
                  </span>
                  {form.targetType === 'etp' ? (
                    <Badge tone="amber">ETP L4</Badge>
                  ) : form.targetType === 'container' ? (
                    <Badge tone="purple">Wasm</Badge>
                  ) : (
                    selectedUpstream?.tls && <Badge tone="green">TLS</Badge>
                  )}
                </div>
                {form.targetType === 'etp' ? (
                  <>
                    <div className="flex items-center gap-1.5 mt-1 mono font-medium text-[#24292E] dark:text-[#F0F2F5]">
                      <Plug className="w-3.5 h-3.5 text-amber-500 shrink-0" />
                      <span className="truncate">{selectedEtp?.id ?? 'Unbound'}</span>
                    </div>
                    {selectedEtp && (
                      <div className="text-[11px] mono text-slate-500 dark:text-[#8E95A5] mt-0.5">
                        {selectedEtp.kind} · {selectedEtp.connection_key || 'pending key'}
                      </div>
                    )}
                  </>
                ) : form.targetType === 'container' ? (
                  <>
                    <div className="flex items-center gap-1.5 mt-1 mono font-medium text-[#24292E] dark:text-[#F0F2F5]">
                      <Box className="w-3.5 h-3.5 text-purple-500 shrink-0" />
                      <span className="truncate">{selectedContainer?.id ?? 'Unbound'}</span>
                    </div>
                    {selectedContainer && (
                      <div className="text-[11px] mono text-slate-500 dark:text-[#8E95A5] mt-0.5">
                        sha:{selectedContainer.artifact_sha256.slice(0, 12)}…
                      </div>
                    )}
                  </>
                ) : (
                  <>
                    <div className="flex items-center gap-1.5 mt-1 mono font-medium text-[#24292E] dark:text-[#F0F2F5]">
                      <Server className="w-3.5 h-3.5 text-emerald-500 shrink-0" />
                      <span className="truncate">{selectedUpstream?.id ?? 'Unbound'}</span>
                    </div>
                    {selectedUpstream && (
                      <div className="text-[11px] mono text-slate-500 dark:text-[#8E95A5] mt-0.5">
                        {selectedUpstream.application_protocol} ·{' '}
                        {selectedUpstream.mode === 'endpoints'
                          ? `${selectedUpstream.endpoints?.length ?? 0} endpoint(s)`
                          : String((selectedUpstream.target as { host?: string })?.host ?? 'dns')}
                      </div>
                    )}
                  </>
                )}
              </div>
            </div>
          </Panel>

          <Panel
            title="Same Listener Routes"
            subtitle={
              selectedListener
                ? `Other routes sharing ${selectedListener.id}`
                : 'Select a listener to inspect siblings'
            }
          >
            {siblingRoutes.length === 0 ? (
              <div className="text-xs text-slate-400 dark:text-[#6E7687]">
                No other routes on this listener.
              </div>
            ) : (
              <div className="space-y-1.5">
                {siblingRoutes.map((r) => {
                  const rule =
                    r.kind === 'l4'
                      ? (r.match?.protocol ?? 'tcp').toUpperCase()
                      : r.match?.path
                        ? `=${r.match.path}`
                        : (r.match?.path_prefix ?? r.match?.host ?? '/');
                  return (
                    <Link
                      key={r.id}
                      to={`/routes/${encodeURIComponent(r.id)}`}
                      className="flex items-center justify-between gap-2 rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/70 dark:bg-[#141619] hover:border-[var(--velda-accent)] dark:hover:border-[var(--velda-accent-dark)] px-2.5 py-1.5 transition-colors"
                    >
                      <div className="min-w-0">
                        <div className="mono text-[11.5px] font-medium text-[#24292E] dark:text-[#F0F2F5] truncate">
                          {r.id}
                        </div>
                        <div className="mono text-[10.5px] text-slate-500 dark:text-[#8E95A5] truncate">
                          {rule} → {r.etp_id || r.container_id || r.upstream_id}
                        </div>
                      </div>
                      <ExternalLink className="w-3 h-3 text-slate-400 shrink-0" />
                    </Link>
                  );
                })}
              </div>
            )}
          </Panel>
        </aside>
      </div>

      <ConfirmDialog
        open={deleteOpen}
        title="Delete Draft Route?"
        message={`Delete route "${editingRoute?.id}" (${editingRoute?.listener_id} → ${editingRoute?.etp_id || editingRoute?.container_id || editingRoute?.upstream_id}) from the Working Draft?`}
        confirmLabel="Delete Route"
        onCancel={() => setDeleteOpen(false)}
        onConfirm={() => void confirmDelete()}
      />
    </div>
  );
}
