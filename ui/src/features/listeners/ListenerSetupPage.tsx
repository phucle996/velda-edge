import { useEffect, useMemo, useState } from 'react';
import { Link, useNavigate, useParams, useSearchParams } from 'react-router-dom';
import { toast } from 'sonner';
import {
  AlertTriangle,
  ArrowLeft,
  Code2,
  Copy,
  Cpu,
  ExternalLink,
  Network,
  Plus,
  Radio,
  Route as RouteIcon,
  ShieldCheck,
  Sliders,
  Trash2,
} from 'lucide-react';
import { apiRequest } from '../../api/client';
import type { ETP, Listener, ListResponse, LlmUpstream, Route } from '../../api/types';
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
import { ProtocolConfigFields } from './ProtocolConfigFields';
import {
  buildListenerPayload,
  createDefaultListenerForm,
  duplicateListenerForm,
  getListenerValidationWarnings,
  hydrateListenerForm,
  listenerProtoLabel,
  listenerProtoTone,
  type AppProto,
  type ListenerFormState,
} from './schema';

type SetupTab = 'form' | 'preview';

const SAMPLING_PRESETS = [
  { label: '100% (1.0)', v: 1.0 },
  { label: '10% (0.1)', v: 0.1 },
  { label: '1% (0.01)', v: 0.01 },
  { label: 'Off (0.0)', v: 0.0 },
];

export function ListenerSetupPage() {
  const { id: editId } = useParams<{ id?: string }>();
  const [searchParams] = useSearchParams();
  const duplicateId = searchParams.get('duplicate') ?? undefined;

  const navigate = useNavigate();
  const { can } = useAuth();
  const canWrite = can('listeners:write');
  const canCommit = can('changes:commit');

  const isEdit = Boolean(editId);

  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [deleteOpen, setDeleteOpen] = useState(false);
  const [tab, setTab] = useState<SetupTab>('form');

  const [editingListener, setEditingListener] = useState<Listener | null>(null);
  const [routes, setRoutes] = useState<Route[]>([]);
  const [etps, setEtps] = useState<ETP[]>([]);
  const [llmUpstreams, setLlmUpstreams] = useState<LlmUpstream[]>([]);
  const [form, setForm] = useState<ListenerFormState>(createDefaultListenerForm);

  useEffect(() => {
    let active = true;
    const init = async () => {
      setLoading(true);
      try {
        const [lRes, rRes, eRes, llmRes] = await Promise.all([
          apiRequest<ListResponse<Listener>>('/api/v1/listeners?limit=500'),
          can('routes:read')
            ? apiRequest<ListResponse<Route>>('/api/v1/routes?limit=500').catch(() => ({
                items: [] as Route[],
              }))
            : Promise.resolve({ items: [] as Route[] }),
          can('etp:read')
            ? apiRequest<ListResponse<ETP>>('/api/v1/etps?limit=500').catch(() => ({
                items: [] as ETP[],
              }))
            : Promise.resolve({ items: [] as ETP[] }),
          can('upstreams:read')
            ? apiRequest<ListResponse<LlmUpstream>>('/api/v1/ai/upstreams').catch(() => ({
                items: [] as LlmUpstream[],
              }))
            : Promise.resolve({ items: [] as LlmUpstream[] }),
        ]);
        if (!active) return;

        const lList = lRes.items ?? [];
        setRoutes(rRes.items ?? []);
        setEtps(eRes.items ?? []);
        setLlmUpstreams(llmRes.items ?? []);

        if (editId) {
          const found = lList.find((l) => l.id === editId);
          if (!found) {
            toast.error(`Listener "${editId}" not found`);
            navigate('/listeners', { replace: true });
            return;
          }
          setEditingListener(found);
          setForm(hydrateListenerForm(found));
        } else if (duplicateId) {
          const source = lList.find((l) => l.id === duplicateId);
          setEditingListener(null);
          if (source) {
            setForm(duplicateListenerForm(source, new Set(lList.map((l) => l.id))));
          } else {
            setForm(createDefaultListenerForm());
          }
        } else {
          setEditingListener(null);
          setForm(createDefaultListenerForm());
        }
      } catch (err) {
        toast.error(err instanceof Error ? err.message : 'Failed to load listener');
      } finally {
        if (active) setLoading(false);
      }
    };
    void init();
    return () => {
      active = false;
    };
  }, [editId, duplicateId, can, navigate]);

  const updateForm = (patch: Partial<ListenerFormState>) => {
    setForm((prev) => ({ ...prev, ...patch }));
  };

  const payload = useMemo(() => buildListenerPayload(form), [form]);
  const warnings = useMemo(() => getListenerValidationWarnings(form), [form]);

  const attachedRoutes = useMemo(() => {
    if (!editingListener) return [];
    return routes
      .filter((r) => r.listener_id === editingListener.id)
      .sort((a, b) => a.id.localeCompare(b.id));
  }, [editingListener, routes]);

  const streamingSummary = useMemo(() => {
    if (form.appProto === 'raw') return 'L4 direct';
    if (form.appProto === 'etp') return 'L4 ETP Router';
    if (form.appProto === 'ai') return 'SSE stream: true';
    if (form.streamClient && form.streamServer) return 'duplex';
    if (form.streamClient) return 'client';
    if (form.streamServer) return 'server';
    return 'buffered';
  }, [form.appProto, form.streamClient, form.streamServer]);

  const handleSave = async (message: string) => {
    const targetId = editingListener ? editingListener.id : payload.id;
    if (!targetId) {
      toast.error('Listener ID is required');
      return;
    }
    setSaving(true);
    try {
      const msg = message.trim() || `listeners: ${editingListener ? 'update' : 'add'} ${targetId}`;
      const headers = { 'X-Commit-Message': msg };
      if (editingListener) {
        await apiRequest(`/api/v1/listeners/${encodeURIComponent(editingListener.id)}`, {
          method: 'PUT',
          body: payload,
          etag: `"${editingListener.version}"`,
          headers,
        });
      } else {
        await apiRequest('/api/v1/listeners', { method: 'POST', body: payload, headers });
      }
      toast.success(`Committed listener ${targetId} ("${msg}")`);
      window.dispatchEvent(new Event('velda:draft-changed'));
      navigate('/listeners');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to commit listener');
    } finally {
      setSaving(false);
    }
  };

  const confirmDelete = async () => {
    if (!editingListener) return;
    try {
      await apiRequest(`/api/v1/listeners/${encodeURIComponent(editingListener.id)}`, {
        method: 'DELETE',
      });
      toast.success(`Deleted ${editingListener.id}`);
      window.dispatchEvent(new Event('velda:draft-changed'));
      navigate('/listeners');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete listener');
    }
  };

  if (loading) {
    return (
      <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] p-12 text-center text-xs text-slate-500">
        Loading listener…
      </div>
    );
  }

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3 pb-4 border-b border-[#DCE1E7] dark:border-[#2C3235]">
        <div className="flex items-center gap-3 min-w-0">
          <Button size="sm" variant="secondary" onClick={() => navigate('/listeners')}>
            <ArrowLeft className="w-3.5 h-3.5" /> Listeners
          </Button>
          <div className="w-9 h-9 rounded-lg border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] flex items-center justify-center shrink-0 text-blue-600 dark:text-blue-400">
            <Radio className="w-4 h-4" />
          </div>
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              <h1 className="text-[18px] font-semibold text-[#24292E] dark:text-[#F0F2F5] truncate mono">
                {isEdit
                  ? editingListener?.id
                  : duplicateId
                    ? `Clone ${duplicateId}`
                    : 'New Listener'}
              </h1>
              <Badge tone={listenerProtoTone(form.transport, form.appProto)} className="mono">
                {listenerProtoLabel(form.transport, form.appProto)}
              </Badge>
              <Badge tone={form.ingressMode === 'xdp' ? 'purple' : 'neutral'} className="mono">
                {form.ingressMode === 'xdp'
                  ? `XDP · ${form.xdp.attach_mode.toUpperCase()}`
                  : 'Socket'}
              </Badge>
              {form.tlsEnabled && (
                <Badge tone="green">
                  <ShieldCheck className="w-3 h-3" /> TLS
                </Badge>
              )}
              <Badge tone={form.enabled ? 'green' : 'red'}>
                {form.enabled ? 'enabled' : 'disabled'}
              </Badge>
            </div>
            <p className="text-xs text-slate-500 dark:text-[#8E95A5] truncate">
              Bind an edge ingress port with explicit transport, protocol family, telemetry sampling, and framing limits.
            </p>
          </div>
        </div>

        <div className="flex items-center gap-2 shrink-0">
          {isEdit && editingListener && canWrite && (
            <>
              <Button
                size="sm"
                variant="secondary"
                onClick={() =>
                  navigate(`/listeners/new?duplicate=${encodeURIComponent(editingListener.id)}`)
                }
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
              defaultMessage={`listeners: ${isEdit ? 'update' : 'add'} ${form.id.trim() || 'listener'}`}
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
            <Panel
              title="Compiled Listener Payload"
              subtitle="Exact JSON validated by Control Plane and compiled into Velda Edge binary artifacts."
            >
              <pre className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-[#111217] text-[#CCCCDC] p-4 text-[12px] mono overflow-x-auto leading-relaxed">
                {JSON.stringify(payload, null, 2)}
              </pre>
            </Panel>
          ) : (
            <div className="space-y-4">
              <Panel
                title="Core Binding"
                subtitle="Declared protocol family strictly isolates HTTP, gRPC, and Raw L4 pipelines without hot-path sniffing."
                actions={
                  <label className="inline-flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC] cursor-pointer">
                    <Switch
                      checked={form.enabled}
                      disabled={!canWrite}
                      onChange={(enabled) => updateForm({ enabled })}
                      label="Listener Enabled"
                    />
                    <span>Enabled</span>
                  </label>
                }
              >
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                  <Field label="Listener ID" hint="slug" required>
                    <Input
                      className="mono"
                      value={form.id}
                      onChange={(e) => updateForm({ id: e.target.value })}
                      disabled={isEdit || !canWrite}
                      placeholder="http-edge-8080"
                    />
                  </Field>
                  <Field label="Bind Address" hint="host:port" required>
                    <Input
                      className="mono"
                      value={form.address}
                      disabled={!canWrite}
                      onChange={(e) => updateForm({ address: e.target.value })}
                      placeholder="0.0.0.0:8080"
                    />
                  </Field>
                  <Field label="Transport Protocol" required>
                    <Select
                      value={form.transport}
                      disabled={!canWrite}
                      onChange={(e) => {
                        const nextTransport = e.target.value as 'tcp' | 'udp';
                        const needsQuicTls =
                          nextTransport === 'udp' &&
                          (form.appProto === 'http' ||
                            form.appProto === 'grpc' ||
                            form.appProto === 'ai');
                        updateForm({
                          transport: nextTransport,
                          ...(needsQuicTls ? { tlsEnabled: true } : {}),
                          ...(nextTransport === 'tcp' && form.xdp.engine === 'af_xdp'
                            ? { xdp: { ...form.xdp, engine: 'pass_filter' } }
                            : {}),
                        });
                      }}
                    >
                      <option value="tcp">TCP (HTTP/1.1, HTTP/2, gRPC, AI)</option>
                      <option value="udp">UDP (HTTP/3 QUIC, gRPC/QUIC, AI/H3, Raw)</option>
                    </Select>
                  </Field>
                  <Field label="Protocol Family" required>
                    <Select
                      value={form.appProto}
                      disabled={!canWrite}
                      onChange={(e) => {
                        const next = e.target.value as AppProto;
                        const needsQuicTls =
                          form.transport === 'udp' &&
                          (next === 'http' || next === 'grpc' || next === 'ai');
                        updateForm({
                          appProto: next,
                          ...(next === 'etp' ? { transport: 'tcp' } : {}),
                          ...(next === 'etp' && form.xdp.engine === 'af_xdp'
                            ? { xdp: { ...form.xdp, engine: 'pass_filter' } }
                            : {}),
                          ...(needsQuicTls ? { tlsEnabled: true } : {}),
                        });
                      }}
                    >
                      <option value="http">http (HTTP/1.1, H2, H3)</option>
                      <option value="grpc">grpc (gRPC H2 / QUIC)</option>
                      <option value="raw">raw (L4 TCP / UDP)</option>
                      <option value="etp">etp (L4 Binary ETP Router)</option>
                      <option value="ai">ai (Native OpenAI AI Gateway)</option>
                    </Select>
                  </Field>
                </div>

                <div className="flex flex-wrap items-center justify-between gap-4 pt-3 mt-3 border-t border-slate-100 dark:border-[#242830]">
                  <label className="inline-flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC] cursor-pointer">
                    <Switch
                      checked={form.tlsEnabled}
                      disabled={!canWrite}
                      onChange={(tlsEnabled) => updateForm({ tlsEnabled })}
                      label="TLS Termination"
                    />
                    <span>TLS Termination (matches profiles under TLS / mTLS)</span>
                  </label>

                  {form.appProto !== 'raw' && form.appProto !== 'etp' && form.appProto !== 'ai' && (
                    <div className="flex items-center gap-4">
                      <span className="text-[11.5px] font-medium text-slate-500 dark:text-[#8E95A5]">
                        Streaming:
                      </span>
                      <label className="inline-flex items-center gap-1.5 text-xs cursor-pointer">
                        <input
                          type="checkbox"
                          disabled={!canWrite}
                          checked={form.streamClient}
                          onChange={(e) => updateForm({ streamClient: e.target.checked })}
                        />
                        <span>client</span>
                      </label>
                      <label className="inline-flex items-center gap-1.5 text-xs cursor-pointer">
                        <input
                          type="checkbox"
                          disabled={!canWrite}
                          checked={form.streamServer}
                          onChange={(e) => updateForm({ streamServer: e.target.checked })}
                        />
                        <span>server</span>
                      </label>
                    </div>
                  )}
                </div>
              </Panel>

              <Panel
                title="Ingress Intake (Socket vs XDP)"
                subtitle="Controls how packets enter at the NIC/OS edge. Completely independent of application protocol pipelines downstream."
              >
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                  <button
                    type="button"
                    disabled={!canWrite}
                    onClick={() => updateForm({ ingressMode: 'socket' })}
                    className={`text-left rounded-md border px-3.5 py-3 transition-colors ${
                      form.ingressMode === 'socket'
                        ? 'border-blue-500 bg-blue-50/70 dark:bg-blue-500/10 ring-1 ring-blue-500/30'
                        : 'border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/50 dark:bg-[#141619] hover:border-slate-300 dark:hover:border-[#3D444D]'
                    } ${!canWrite ? 'opacity-60 cursor-not-allowed' : 'cursor-pointer'}`}
                  >
                    <div className="flex items-center justify-between gap-2">
                      <span className="inline-flex items-center gap-2 text-xs font-semibold text-[#24292E] dark:text-[#F0F2F5]">
                        <Network className="w-3.5 h-3.5 text-blue-500" />
                        Standard Socket
                      </span>
                      <Badge tone={form.ingressMode === 'socket' ? 'blue' : 'neutral'} className="mono text-[10px]">
                        velda-sock
                      </Badge>
                    </div>
                    <p className="text-[11px] text-slate-500 dark:text-[#8E95A5] mt-1.5 leading-relaxed">
                      Linux kernel stack (SO_REUSEPORT, TCP_FASTOPEN, BBR, UDP GRO/GSO). Works everywhere without elevated BPF capabilities.
                    </p>
                  </button>

                  <button
                    type="button"
                    disabled={!canWrite}
                    onClick={() => updateForm({ ingressMode: 'xdp' })}
                    className={`text-left rounded-md border px-3.5 py-3 transition-colors ${
                      form.ingressMode === 'xdp'
                        ? 'border-purple-500 bg-purple-50/70 dark:bg-purple-500/10 ring-1 ring-purple-500/30'
                        : 'border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/50 dark:bg-[#141619] hover:border-slate-300 dark:hover:border-[#3D444D]'
                    } ${!canWrite ? 'opacity-60 cursor-not-allowed' : 'cursor-pointer'}`}
                  >
                    <div className="flex items-center justify-between gap-2">
                      <span className="inline-flex items-center gap-2 text-xs font-semibold text-[#24292E] dark:text-[#F0F2F5]">
                        <Cpu className="w-3.5 h-3.5 text-purple-500" />
                        eBPF / XDP
                      </span>
                      <Badge tone={form.ingressMode === 'xdp' ? 'purple' : 'neutral'} className="mono text-[10px]">
                        velda-xdp
                      </Badge>
                    </div>
                    <p className="text-[11px] text-slate-500 dark:text-[#8E95A5] mt-1.5 leading-relaxed">
                      NIC-driver eBPF packet intake (PassFilter IP drop before sk_buff, or AF_XDP UMEM zero-copy RX for UDP).
                    </p>
                  </button>
                </div>

                {form.ingressMode === 'xdp' && (
                  <div className="mt-4 pt-4 border-t border-slate-100 dark:border-[#242830] space-y-3">
                    <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                      <Field label="NIC Interface" hint="e.g. eth0, enp1s0" required>
                        <Input
                          className="mono"
                          disabled={!canWrite}
                          value={form.xdp.interface}
                          onChange={(e) =>
                            updateForm({ xdp: { ...form.xdp, interface: e.target.value } })
                          }
                          placeholder="enp1s0"
                        />
                      </Field>

                      <Field label="XDP Engine" required>
                        <Select
                          disabled={!canWrite}
                          value={form.xdp.engine}
                          onChange={(e) =>
                            updateForm({
                              xdp: {
                                ...form.xdp,
                                engine: e.target.value as 'pass_filter' | 'af_xdp',
                              },
                            })
                          }
                        >
                          <option value="pass_filter">PassFilter (TCP &amp; UDP driver filter)</option>
                          <option value="af_xdp" disabled={form.transport !== 'udp'}>
                            AF_XDP (UDP UMEM kernel-bypass){form.transport !== 'udp' ? ' — UDP only' : ''}
                          </option>
                        </Select>
                      </Field>

                      <Field label="Attach Mode" required>
                        <Select
                          disabled={!canWrite}
                          value={form.xdp.attach_mode}
                          onChange={(e) => {
                            const nextMode = e.target.value as 'skb' | 'drv' | 'hw';
                            updateForm({
                              xdp: {
                                ...form.xdp,
                                attach_mode: nextMode,
                                ...(nextMode === 'skb' ? { zero_copy: false } : {}),
                              },
                            });
                          }}
                        >
                          <option value="drv">drv — Native NIC Driver</option>
                          <option value="skb">skb — Generic Kernel SKB</option>
                          <option value="hw">hw — SmartNIC Offload</option>
                        </Select>
                      </Field>
                    </div>

                    {form.xdp.engine === 'pass_filter' ? (
                      <Field
                        label="Driver-Level Blocked Source IPv4 (drop_ipv4)"
                        hint="optional · comma or newline separated · dropped before sk_buff"
                      >
                        <Input
                          className="mono"
                          disabled={!canWrite}
                          value={form.xdp.drop_ipv4_text}
                          onChange={(e) =>
                            updateForm({ xdp: { ...form.xdp, drop_ipv4_text: e.target.value } })
                          }
                          placeholder="203.0.113.10, 198.51.100.42"
                        />
                      </Field>
                    ) : (
                      <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 items-center">
                        <Field label="UMEM Frame Count" hint="power of 2 (>= 64)">
                          <Input
                            type="number"
                            className="mono"
                            disabled={!canWrite}
                            min={64}
                            step={64}
                            value={form.xdp.frame_count}
                            onChange={(e) =>
                              updateForm({
                                xdp: { ...form.xdp, frame_count: Number(e.target.value) },
                              })
                            }
                          />
                        </Field>
                        <label className="inline-flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC] cursor-pointer pt-4">
                          <Switch
                            checked={form.xdp.zero_copy}
                            disabled={!canWrite || form.xdp.attach_mode === 'skb'}
                            onChange={(zero_copy) =>
                              updateForm({ xdp: { ...form.xdp, zero_copy } })
                            }
                            label="AF_XDP Zero-Copy DMA"
                          />
                          <span>
                            Request Zero-Copy DMA (auto-falls back to XDP_COPY if driver lacks ZC)
                          </span>
                        </label>
                      </div>
                    )}
                  </div>
                )}
              </Panel>

              {form.appProto !== 'raw' && form.appProto !== 'etp' && form.appProto !== 'ai' && (
                <Panel
                  title="Telemetry Sampling"
                  subtitle="Explicit per-listener observability sampling ratio (0.0 disables, 1.0 samples 100% of requests)."
                >
                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 items-end">
                    <Field label="Sampling Rate (rate)" hint="0.0 – 1.0" required>
                      <Input
                        type="number"
                        className="mono"
                        disabled={!canWrite}
                        min={0}
                        max={1}
                        step={0.01}
                        value={form.samplingRate}
                        onChange={(e) => updateForm({ samplingRate: Number(e.target.value) })}
                      />
                    </Field>
                    <div className="flex flex-wrap gap-1.5 pb-0.5">
                      {SAMPLING_PRESETS.map((preset) => (
                        <Button
                          key={preset.label}
                          type="button"
                          size="sm"
                          disabled={!canWrite}
                          variant={form.samplingRate === preset.v ? 'primary' : 'secondary'}
                          onClick={() => updateForm({ samplingRate: preset.v })}
                        >
                          {preset.label}
                        </Button>
                      ))}
                    </div>
                  </div>
                </Panel>
              )}

              <ProtocolConfigFields
                appProto={form.appProto}
                form={form}
                etps={etps}
                llmUpstreams={llmUpstreams}
                disabled={!canWrite}
                onChange={updateForm}
              />
            </div>
          )}
        </div>

        <aside className="space-y-4">
          <Panel title="Listener Summary">
            <dl className="space-y-2.5 text-xs">
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">Address</dt>
                <dd className="mono text-[#24292E] dark:text-[#F0F2F5]">{form.address || '—'}</dd>
              </div>
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">Protocol</dt>
                <dd className="flex items-center gap-1">
                  <Badge tone="neutral" className="mono">
                    {form.transport.toUpperCase()}
                  </Badge>
                  <Badge tone={listenerProtoTone(form.transport, form.appProto)} className="mono">
                    {listenerProtoLabel(form.transport, form.appProto)}
                  </Badge>
                </dd>
              </div>
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">Ingress</dt>
                <dd className="flex items-center gap-1">
                  <Badge tone={form.ingressMode === 'xdp' ? 'purple' : 'neutral'} className="mono">
                    {form.ingressMode === 'xdp'
                      ? `XDP · ${form.xdp.engine}`
                      : 'Socket'}
                  </Badge>
                  {form.ingressMode === 'xdp' && form.xdp.interface && (
                    <Badge tone="neutral" className="mono">
                      {form.xdp.interface}
                    </Badge>
                  )}
                </dd>
              </div>
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">TLS</dt>
                <dd>
                  <Badge tone={form.tlsEnabled ? 'green' : 'neutral'}>
                    {form.tlsEnabled ? 'TLS Enabled' : 'Plaintext'}
                  </Badge>
                </dd>
              </div>
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">Streaming</dt>
                <dd className="mono text-[#24292E] dark:text-[#F0F2F5]">{streamingSummary}</dd>
              </div>
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">Sampling</dt>
                <dd className="mono text-[#24292E] dark:text-[#F0F2F5]">
                  {form.appProto === 'raw' || form.appProto === 'etp'
                    ? '—'
                    : `${Math.round(Math.max(0, Math.min(1, form.samplingRate)) * 100)}%`}
                </dd>
              </div>
            </dl>
          </Panel>

          {isEdit && editingListener && (
            <Panel
              title="Attached Routes"
              subtitle={
                attachedRoutes.length > 0
                  ? `${attachedRoutes.length} route(s) bound to this listener`
                  : 'No routes bound to this listener yet'
              }
              actions={
                can('routes:write') && (
                  <Button
                    size="sm"
                    onClick={() =>
                      navigate(`/routes/new?listener=${encodeURIComponent(editingListener.id)}`)
                    }
                  >
                    <Plus className="w-3 h-3" /> Add Route
                  </Button>
                )
              }
            >
              {attachedRoutes.length === 0 ? (
                <div className="text-xs text-slate-400 dark:text-[#6E7687]">
                  Attach a route to forward ingress traffic to a backend upstream.
                </div>
              ) : (
                <div className="space-y-1.5">
                  {attachedRoutes.map((r) => {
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
                          <div className="flex items-center gap-1.5 mono text-[11.5px] font-medium text-[#24292E] dark:text-[#F0F2F5] truncate">
                            <RouteIcon className="w-3 h-3 text-blue-500 shrink-0" />
                            <span className="truncate">{r.id}</span>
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
          )}
        </aside>
      </div>

      <ConfirmDialog
        open={deleteOpen}
        title="Delete Draft Listener?"
        message={`Delete listener "${editingListener?.id}" (${editingListener?.address}) from the Working Draft?${
          attachedRoutes.length > 0
            ? ` Warning: ${attachedRoutes.length} route(s) currently bind to this listener.`
            : ''
        }`}
        confirmLabel="Delete Listener"
        onCancel={() => setDeleteOpen(false)}
        onConfirm={() => void confirmDelete()}
      />
    </div>
  );
}
