import { useEffect, useMemo, useState } from 'react';
import { Link, useNavigate, useParams, useSearchParams } from 'react-router-dom';
import { toast } from 'sonner';
import {
  AlertTriangle,
  ArrowLeft,
  Code2,
  Copy,
  ExternalLink,
  Plus,
  Route as RouteIcon,
  Server,
  ShieldCheck,
  Sliders,
  Trash2,
} from 'lucide-react';
import { apiRequest } from '../../api/client';
import type { ListResponse, Route, Upstream } from '../../api/types';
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
  Textarea,
} from '../../components/ui';
import {
  LB_ALGORITHMS,
  allowedTransportsForApp,
  appProtoLabel,
  appProtoTone,
  buildUpstreamPayload,
  createDefaultUpstreamForm,
  defaultAlpnForApp,
  duplicateUpstreamForm,
  formatBytes,
  formatDurationMs,
  getUpstreamValidationWarnings,
  hydrateUpstreamForm,
  isL4UpstreamApp,
  type UpstreamAppProto,
  type UpstreamFormState,
  type UpstreamTransport,
} from './schema';

type SetupTab = 'form' | 'preview';

function NumInput({
  value,
  min = 1,
  max,
  disabled,
  onChange,
}: {
  value: number;
  min?: number;
  max?: number;
  disabled?: boolean;
  onChange: (n: number) => void;
}) {
  return (
    <Input
      type="number"
      className="mono"
      min={min}
      max={max}
      disabled={disabled}
      value={Number.isFinite(value) ? value : 0}
      onChange={(e) => onChange(e.target.value === '' ? 0 : Number(e.target.value))}
    />
  );
}

export function UpstreamSetupPage() {
  const { id: editId } = useParams<{ id?: string }>();
  const [searchParams] = useSearchParams();
  const duplicateId = searchParams.get('duplicate') ?? undefined;

  const navigate = useNavigate();
  const { can } = useAuth();
  const canWrite = can('upstreams:write');
  const canCommit = can('changes:commit');

  const isEdit = Boolean(editId);

  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [deleteOpen, setDeleteOpen] = useState(false);
  const [tab, setTab] = useState<SetupTab>('form');

  const [editingUpstream, setEditingUpstream] = useState<Upstream | null>(null);
  const [routes, setRoutes] = useState<Route[]>([]);
  const [form, setForm] = useState<UpstreamFormState>(createDefaultUpstreamForm);
  const [autoTlsEnabled, setAutoTlsEnabled] = useState(false);

  useEffect(() => {
    let active = true;
    const init = async () => {
      setLoading(true);
      try {
        const [uRes, rRes] = await Promise.all([
          apiRequest<ListResponse<Upstream>>('/api/v1/upstreams?limit=500'),
          can('routes:read')
            ? apiRequest<ListResponse<Route>>('/api/v1/routes?limit=500').catch(() => ({
                items: [] as Route[],
              }))
            : Promise.resolve({ items: [] as Route[] }),
        ]);
        if (!active) return;

        const uList = uRes.items ?? [];
        setRoutes(rRes.items ?? []);

        if (editId) {
          const found = uList.find((u) => u.id === editId);
          if (!found) {
            toast.error(`Upstream "${editId}" not found`);
            navigate('/upstreams', { replace: true });
            return;
          }
          setEditingUpstream(found);
          setForm(hydrateUpstreamForm(found));
        } else if (duplicateId) {
          const source = uList.find((u) => u.id === duplicateId);
          setEditingUpstream(null);
          if (source) {
            setForm(duplicateUpstreamForm(source, new Set(uList.map((u) => u.id))));
          } else {
            setForm(createDefaultUpstreamForm());
          }
        } else {
          setEditingUpstream(null);
          setForm(createDefaultUpstreamForm());
        }
      } catch (err) {
        toast.error(err instanceof Error ? err.message : 'Failed to load upstream');
      } finally {
        if (active) setLoading(false);
      }
    };
    void init();
    return () => {
      active = false;
    };
  }, [editId, duplicateId, can, navigate]);

  const updateForm = (patch: Partial<UpstreamFormState>) => {
    setForm((prev) => ({ ...prev, ...patch }));
  };

  const allowedTransports = useMemo(
    () => allowedTransportsForApp(form.appProto),
    [form.appProto],
  );
  const payload = useMemo(() => buildUpstreamPayload(form), [form]);
  const warnings = useMemo(() => getUpstreamValidationWarnings(form), [form]);

  const attachedRoutes = useMemo(() => {
    if (!editingUpstream) return [];
    return routes
      .filter((r) => r.upstream_id === editingUpstream.id)
      .sort((a, b) => a.id.localeCompare(b.id));
  }, [editingUpstream, routes]);

  const totalWeight = useMemo(
    () => form.endpoints.reduce((sum, ep) => sum + (ep.weight > 0 ? ep.weight : 0), 0),
    [form.endpoints],
  );

  const handleAppProtoChange = (nextApp: UpstreamAppProto) => {
    const allowed = allowedTransportsForApp(nextApp);
    const nextTransport = allowed.includes(form.transport) ? form.transport : allowed[0];
    const nextAlpn = defaultAlpnForApp(nextApp, nextTransport);
    const needsQuicTls = nextApp === 'http3' || nextApp === 'grpc_h3';
    let nextTlsEnabled = form.tls.enabled;
    if (nextTransport === 'rdma') {
      nextTlsEnabled = false;
      setAutoTlsEnabled(false);
    } else if (needsQuicTls && !form.tls.enabled) {
      nextTlsEnabled = true;
      setAutoTlsEnabled(true);
    } else if (!needsQuicTls && autoTlsEnabled) {
      nextTlsEnabled = false;
      setAutoTlsEnabled(false);
    }
    updateForm({
      appProto: nextApp,
      transport: nextTransport,
      tls: {
        ...form.tls,
        enabled: nextTlsEnabled,
        alpn: nextAlpn,
        tls13: needsQuicTls ? true : form.tls.tls13,
      },
    });
  };

  const handleTransportChange = (nextTransport: UpstreamTransport) => {
    const needsQuicTls = form.appProto === 'http3' || form.appProto === 'grpc_h3';
    let nextTlsEnabled = form.tls.enabled;
    if (nextTransport === 'rdma') {
      nextTlsEnabled = false;
      setAutoTlsEnabled(false);
    } else if (needsQuicTls && !form.tls.enabled) {
      nextTlsEnabled = true;
      setAutoTlsEnabled(true);
    } else if (!needsQuicTls && autoTlsEnabled) {
      nextTlsEnabled = false;
      setAutoTlsEnabled(false);
    }
    updateForm({
      transport: nextTransport,
      tls: {
        ...form.tls,
        enabled: nextTlsEnabled,
        alpn: defaultAlpnForApp(form.appProto, nextTransport),
        tls13: needsQuicTls ? true : form.tls.tls13,
      },
    });
  };

  const handleSave = async (message: string) => {
    const targetId = editingUpstream ? editingUpstream.id : payload.id;
    if (!targetId) {
      toast.error('Upstream ID is required');
      return;
    }
    setSaving(true);
    try {
      const msg = message.trim() || `upstreams: ${editingUpstream ? 'update' : 'add'} ${targetId}`;
      const headers = { 'X-Commit-Message': msg };
      if (editingUpstream) {
        await apiRequest(`/api/v1/upstreams/${encodeURIComponent(editingUpstream.id)}`, {
          method: 'PUT',
          body: payload,
          etag: `"${editingUpstream.version}"`,
          headers,
        });
      } else {
        await apiRequest('/api/v1/upstreams', { method: 'POST', body: payload, headers });
      }
      toast.success(`Committed upstream ${targetId} ("${msg}")`);
      window.dispatchEvent(new Event('velda:draft-changed'));
      navigate('/upstreams');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to commit upstream');
    } finally {
      setSaving(false);
    }
  };

  const confirmDelete = async () => {
    if (!editingUpstream) return;
    try {
      await apiRequest(`/api/v1/upstreams/${encodeURIComponent(editingUpstream.id)}`, {
        method: 'DELETE',
      });
      toast.success(`Deleted ${editingUpstream.id}`);
      window.dispatchEvent(new Event('velda:draft-changed'));
      navigate('/upstreams');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete upstream');
    }
  };

  if (loading) {
    return (
      <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] p-12 text-center text-xs text-slate-500">
        Loading upstream…
      </div>
    );
  }

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3 pb-4 border-b border-[#DCE1E7] dark:border-[#2C3235]">
        <div className="flex items-center gap-3 min-w-0">
          <Button size="sm" variant="secondary" onClick={() => navigate('/upstreams')}>
            <ArrowLeft className="w-3.5 h-3.5" /> Upstreams
          </Button>
          <div className="w-9 h-9 rounded-lg border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] flex items-center justify-center shrink-0 text-emerald-600 dark:text-emerald-400">
            <Server className="w-4 h-4" />
          </div>
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              <h1 className="text-[18px] font-semibold text-[#24292E] dark:text-[#F0F2F5] truncate mono">
                {isEdit
                  ? editingUpstream?.id
                  : duplicateId
                    ? `Clone ${duplicateId}`
                    : 'New Upstream'}
              </h1>
              <Badge tone={appProtoTone(form.appProto)} className="mono">
                {appProtoLabel(form.appProto)}
              </Badge>
              <Badge tone="neutral" className="mono">
                {form.transport.toUpperCase()}
              </Badge>
              {form.tls.enabled && (
                <Badge tone="green">
                  <ShieldCheck className="w-3 h-3" />{' '}
                  {form.tls.client_cert_pem.trim() ? 'mTLS' : 'TLS'}
                </Badge>
              )}
              <Badge tone={form.enabled ? 'green' : 'red'}>
                {form.enabled ? 'enabled' : 'disabled'}
              </Badge>
            </div>
            <p className="text-xs text-slate-500 dark:text-[#8E95A5] truncate">
              Configure physical backend targets, load balancing, sharded pool limits, health probes, and upstream TLS.
            </p>
          </div>
        </div>

        <div className="flex items-center gap-2 shrink-0">
          {isEdit && editingUpstream && canWrite && (
            <>
              <Button
                size="sm"
                variant="secondary"
                onClick={() =>
                  navigate(`/upstreams/new?duplicate=${encodeURIComponent(editingUpstream.id)}`)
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
              defaultMessage={`upstreams: ${isEdit ? 'update' : 'add'} ${form.id.trim() || 'upstream'}`}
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
              title="Compiled Upstream Payload"
              subtitle="Exact JSON validated by Control Plane and compiled into Velda Edge binary artifacts."
            >
              <pre className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-[#111217] text-[#CCCCDC] p-4 text-[12px] mono overflow-x-auto leading-relaxed">
                {JSON.stringify(payload, null, 2)}
              </pre>
            </Panel>
          ) : (
            <div className="space-y-4">
              <Panel
                title="Core & Protocol"
                subtitle="Transport options automatically adapt to the selected application protocol."
                actions={
                  <label className="inline-flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC] cursor-pointer">
                    <Switch
                      checked={form.enabled}
                      onChange={(enabled) => updateForm({ enabled })}
                      label="Upstream Enabled"
                      disabled={!canWrite}
                    />
                    <span>Enabled</span>
                  </label>
                }
              >
                <div className="grid grid-cols-1 sm:grid-cols-2 2xl:grid-cols-4 gap-3">
                  <Field label="Upstream ID" hint="slug" required>
                    <Input
                      className="mono"
                      value={form.id}
                      onChange={(e) => updateForm({ id: e.target.value })}
                      disabled={isEdit || !canWrite}
                      placeholder="api-backend"
                    />
                  </Field>
                  <Field label="Application Protocol" required>
                    <Select
                      value={form.appProto}
                      disabled={!canWrite}
                      onChange={(e) => handleAppProtoChange(e.target.value as UpstreamAppProto)}
                    >
                      <option value="http1">http1 (HTTP/1.1 · TCP/RDMA)</option>
                      <option value="http2">http2 (HTTP/2 · TCP/RDMA)</option>
                      <option value="http3">http3 (HTTP/3 · QUIC/UDP)</option>
                      <option value="grpc_h2">grpc_h2 (gRPC over H2 · TCP/RDMA)</option>
                      <option value="grpc_h3">grpc_h3 (gRPC over H3 · QUIC/UDP)</option>
                      <option value="tcp">tcp (L4 Direct TCP/RDMA)</option>
                      <option value="udp">udp (L4 Direct UDP)</option>
                    </Select>
                  </Field>
                  <Field label="Transport Protocol" required>
                    <Select
                      value={form.transport}
                      disabled={!canWrite || allowedTransports.length === 1}
                      onChange={(e) =>
                        handleTransportChange(e.target.value as UpstreamTransport)
                      }
                    >
                      {allowedTransports.map((tr) => (
                        <option key={tr} value={tr}>
                          {tr.toUpperCase()}
                        </option>
                      ))}
                    </Select>
                  </Field>
                  <Field label="Load Balancer" required>
                    <Select
                      value={form.lbAlgo}
                      disabled={!canWrite}
                      onChange={(e) => updateForm({ lbAlgo: e.target.value })}
                    >
                      {LB_ALGORITHMS.map((a) => (
                        <option key={a.value} value={a.value}>
                          {a.label}
                        </option>
                      ))}
                    </Select>
                  </Field>
                </div>

                {!isL4UpstreamApp(form.appProto) && (
                  <div className="flex flex-wrap items-center gap-4 pt-3 mt-3 border-t border-slate-100 dark:border-[#242830]">
                    <span className="text-[11.5px] font-medium text-slate-500 dark:text-[#8E95A5]">
                      Upstream Streaming:
                    </span>
                    <label className="inline-flex items-center gap-1.5 text-xs cursor-pointer">
                      <input
                        type="checkbox"
                        disabled={!canWrite}
                        checked={form.streamClient}
                        onChange={(e) => updateForm({ streamClient: e.target.checked })}
                      />
                      <span>client (request body streaming)</span>
                    </label>
                    <label className="inline-flex items-center gap-1.5 text-xs cursor-pointer">
                      <input
                        type="checkbox"
                        disabled={!canWrite}
                        checked={form.streamServer}
                        onChange={(e) => updateForm({ streamServer: e.target.checked })}
                      />
                      <span>server (response body streaming)</span>
                    </label>
                  </div>
                )}
              </Panel>

              <Panel
                title="Targets & Discovery"
                subtitle={
                  form.mode === 'endpoints'
                    ? 'Static list of physical backend socket addresses and positive routing weights.'
                    : 'Dynamic DNS resolution with periodic background refresh.'
                }
                actions={
                  <div className="inline-flex rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] p-0.5">
                    {(
                      [
                        { key: 'endpoints', label: 'Static Endpoints' },
                        { key: 'dns', label: 'Dynamic DNS' },
                      ] as const
                    ).map((m) => (
                      <button
                        key={m.key}
                        type="button"
                        disabled={!canWrite}
                        onClick={() => updateForm({ mode: m.key })}
                        className={`px-2.5 py-1 rounded text-[11.5px] font-medium transition-colors cursor-pointer ${
                          form.mode === m.key
                            ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white'
                            : 'text-slate-500 dark:text-[#8E95A5] hover:text-slate-900 dark:hover:text-[#F0F2F5]'
                        }`}
                      >
                        {m.label}
                      </button>
                    ))}
                  </div>
                }
              >
                {form.mode === 'endpoints' ? (
                  <div className="space-y-2.5">
                    <div className="grid grid-cols-[minmax(0,1fr)_100px_56px_34px] gap-2 px-1 text-[10.5px] uppercase tracking-wider font-medium text-slate-400 dark:text-[#7D8596]">
                      <span>Address (host:port)</span>
                      <span>Weight</span>
                      <span className="text-right">Share</span>
                      <span />
                    </div>
                    {form.endpoints.map((ep, idx) => {
                      const pct =
                        totalWeight > 0 && ep.weight > 0
                          ? Math.round((ep.weight / totalWeight) * 100)
                          : 0;
                      return (
                        <div
                          key={idx}
                          className="grid grid-cols-[minmax(0,1fr)_100px_56px_34px] gap-2 items-center"
                        >
                          <Input
                            className="mono"
                            disabled={!canWrite}
                            value={ep.address}
                            placeholder="10.0.1.10:8080"
                            onChange={(e) =>
                              updateForm({
                                endpoints: form.endpoints.map((x, i) =>
                                  i === idx ? { ...x, address: e.target.value } : x,
                                ),
                              })
                            }
                          />
                          <NumInput
                            value={ep.weight}
                            disabled={!canWrite}
                            onChange={(weight) =>
                              updateForm({
                                endpoints: form.endpoints.map((x, i) =>
                                  i === idx ? { ...x, weight } : x,
                                ),
                              })
                            }
                          />
                          <span className="text-xs mono text-right tabular-nums text-slate-500 dark:text-[#8E95A5]">
                            {pct}%
                          </span>
                          {canWrite && form.endpoints.length > 1 ? (
                            <Button
                              type="button"
                              size="sm"
                              variant="danger"
                              title="Remove endpoint"
                              onClick={() =>
                                updateForm({
                                  endpoints: form.endpoints.filter((_, i) => i !== idx),
                                })
                              }
                            >
                              <Trash2 className="w-3 h-3" />
                            </Button>
                          ) : (
                            <span />
                          )}
                        </div>
                      );
                    })}
                    {canWrite && (
                      <div className="pt-1">
                        <Button
                          type="button"
                          size="sm"
                          onClick={() =>
                            updateForm({
                              endpoints: [...form.endpoints, { address: '', weight: 100 }],
                            })
                          }
                        >
                          <Plus className="w-3 h-3" /> Add Endpoint
                        </Button>
                      </div>
                    )}
                  </div>
                ) : (
                  <div className="space-y-3">
                    <div className="grid grid-cols-1 sm:grid-cols-2 2xl:grid-cols-4 gap-3">
                      <Field label="Target Host" required>
                        <Input
                          className="mono"
                          disabled={!canWrite}
                          value={form.dns.host}
                          onChange={(e) =>
                            updateForm({ dns: { ...form.dns, host: e.target.value } })
                          }
                          placeholder="api.internal.svc"
                        />
                      </Field>
                      <Field label="Target Port" hint="1–65535" required>
                        <NumInput
                          value={form.dns.port}
                          min={1}
                          max={65535}
                          disabled={!canWrite}
                          onChange={(port) => updateForm({ dns: { ...form.dns, port } })}
                        />
                      </Field>
                      <Field label="Resolver Mode" required>
                        <Select
                          disabled={!canWrite}
                          value={form.dns.resolver_mode}
                          onChange={(e) =>
                            updateForm({
                              dns: {
                                ...form.dns,
                                resolver_mode: e.target.value as 'system' | 'custom',
                              },
                            })
                          }
                        >
                          <option value="system">system (/etc/resolv.conf)</option>
                          <option value="custom">custom nameservers</option>
                        </Select>
                      </Field>
                      <Field
                        label="Refresh Interval"
                        hint={formatDurationMs(form.dns.refresh_interval_ms)}
                        required
                      >
                        <NumInput
                          value={form.dns.refresh_interval_ms}
                          disabled={!canWrite}
                          onChange={(refresh_interval_ms) =>
                            updateForm({ dns: { ...form.dns, refresh_interval_ms } })
                          }
                        />
                      </Field>
                    </div>
                    {form.dns.resolver_mode === 'custom' && (
                      <Field label="Custom Nameservers" hint="comma-separated host:port" required>
                        <Input
                          className="mono"
                          disabled={!canWrite}
                          value={form.dns.nameservers}
                          onChange={(e) =>
                            updateForm({ dns: { ...form.dns, nameservers: e.target.value } })
                          }
                          placeholder="1.1.1.1:53, 8.8.8.8:53"
                        />
                      </Field>
                    )}
                  </div>
                )}
              </Panel>

              <Panel
                title="Timeouts & Connection Pool"
                subtitle="Explicit connection dial, idle, request timeouts and sharded lock-free pool boundaries."
              >
                <div className="space-y-4">
                  <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                    <Field
                      label="Connect Timeout"
                      hint={formatDurationMs(form.timeouts.connect_ms)}
                      required
                    >
                      <NumInput
                        value={form.timeouts.connect_ms}
                        disabled={!canWrite}
                        onChange={(connect_ms) =>
                          updateForm({ timeouts: { ...form.timeouts, connect_ms } })
                        }
                      />
                    </Field>
                    <Field
                      label="Idle Timeout"
                      hint={formatDurationMs(form.timeouts.idle_ms)}
                      required
                    >
                      <NumInput
                        value={form.timeouts.idle_ms}
                        disabled={!canWrite}
                        onChange={(idle_ms) =>
                          updateForm({ timeouts: { ...form.timeouts, idle_ms } })
                        }
                      />
                    </Field>
                    <Field
                      label="Request Timeout"
                      hint={formatDurationMs(form.timeouts.request_ms)}
                      required
                    >
                      <NumInput
                        value={form.timeouts.request_ms}
                        disabled={!canWrite}
                        onChange={(request_ms) =>
                          updateForm({ timeouts: { ...form.timeouts, request_ms } })
                        }
                      />
                    </Field>
                  </div>

                  <div className="grid grid-cols-1 sm:grid-cols-3 xl:grid-cols-5 gap-3 pt-3 border-t border-slate-100 dark:border-[#242830]">
                    <Field label="Pool Shards" hint="shards" required>
                      <NumInput
                        value={form.pool.concurrency_shards}
                        disabled={!canWrite}
                        onChange={(concurrency_shards) =>
                          updateForm({ pool: { ...form.pool, concurrency_shards } })
                        }
                      />
                    </Field>
                    <Field label="Max Idle / Key" hint="conns" required>
                      <NumInput
                        value={form.pool.max_idle_per_key}
                        disabled={!canWrite}
                        onChange={(max_idle_per_key) =>
                          updateForm({ pool: { ...form.pool, max_idle_per_key } })
                        }
                      />
                    </Field>
                    <Field label="Max Streams" hint="H2/H3" required>
                      <NumInput
                        value={form.pool.max_concurrent_streams}
                        disabled={!canWrite}
                        onChange={(max_concurrent_streams) =>
                          updateForm({ pool: { ...form.pool, max_concurrent_streams } })
                        }
                      />
                    </Field>
                    <Field
                      label="Pool Idle TTL"
                      hint={formatDurationMs(form.pool.idle_timeout_ms)}
                      required
                    >
                      <NumInput
                        value={form.pool.idle_timeout_ms}
                        disabled={!canWrite}
                        onChange={(idle_timeout_ms) =>
                          updateForm({ pool: { ...form.pool, idle_timeout_ms } })
                        }
                      />
                    </Field>
                    <Field
                      label="Max Lifetime"
                      hint={formatDurationMs(form.pool.max_lifetime_ms)}
                      required
                    >
                      <NumInput
                        value={form.pool.max_lifetime_ms}
                        disabled={!canWrite}
                        onChange={(max_lifetime_ms) =>
                          updateForm({ pool: { ...form.pool, max_lifetime_ms } })
                        }
                      />
                    </Field>
                  </div>
                </div>
              </Panel>

              {!isL4UpstreamApp(form.appProto) && (
                <Panel
                  title="Proxy Buffering"
                  subtitle="Explicit request/response buffer limits for L7 upstream forwarding."
                  actions={
                    <label className="inline-flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC] cursor-pointer">
                      <Switch
                        checked={form.buffer.proxy_buffering}
                        disabled={!canWrite}
                        onChange={(proxy_buffering) =>
                          updateForm({ buffer: { ...form.buffer, proxy_buffering } })
                        }
                        label="Proxy Buffering"
                      />
                      <span>Buffering</span>
                    </label>
                  }
                >
                  <div className="grid grid-cols-1 sm:grid-cols-3 xl:grid-cols-5 gap-3">
                    <Field
                      label="Proxy Buffer"
                      hint={formatBytes(form.buffer.proxy_buffer_size)}
                      required
                    >
                      <NumInput
                        value={form.buffer.proxy_buffer_size}
                        disabled={!canWrite}
                        onChange={(proxy_buffer_size) =>
                          updateForm({ buffer: { ...form.buffer, proxy_buffer_size } })
                        }
                      />
                    </Field>
                    <Field
                      label="Client Body"
                      hint={formatBytes(form.buffer.client_body_buffer_size)}
                      required
                    >
                      <NumInput
                        value={form.buffer.client_body_buffer_size}
                        disabled={!canWrite}
                        onChange={(client_body_buffer_size) =>
                          updateForm({ buffer: { ...form.buffer, client_body_buffer_size } })
                        }
                      />
                    </Field>
                    <Field
                      label="Max Body Size"
                      hint={formatBytes(form.buffer.max_body_size)}
                      required
                    >
                      <NumInput
                        value={form.buffer.max_body_size}
                        disabled={!canWrite}
                        onChange={(max_body_size) =>
                          updateForm({ buffer: { ...form.buffer, max_body_size } })
                        }
                      />
                    </Field>
                    <Field label="Buffers Count" hint="slots" required>
                      <NumInput
                        value={form.buffer.proxy_buffers_count}
                        disabled={!canWrite}
                        onChange={(proxy_buffers_count) =>
                          updateForm({ buffer: { ...form.buffer, proxy_buffers_count } })
                        }
                      />
                    </Field>
                    <Field
                      label="Each Buffer"
                      hint={formatBytes(form.buffer.proxy_buffers_size)}
                      required
                    >
                      <NumInput
                        value={form.buffer.proxy_buffers_size}
                        disabled={!canWrite}
                        onChange={(proxy_buffers_size) =>
                          updateForm({ buffer: { ...form.buffer, proxy_buffers_size } })
                        }
                      />
                    </Field>
                  </div>
                </Panel>
              )}

              <Panel
                title="Health Checks"
                subtitle="Passive circuit-breaker ejection on live errors and optional active background probing."
              >
                <div className="space-y-3">
                  <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/50 dark:bg-[#141619] p-3.5 space-y-2.5">
                    <div className="flex items-center justify-between gap-2">
                      <div>
                        <div className="text-xs font-semibold text-[#24292E] dark:text-[#F0F2F5]">
                          Passive Health Tracking (Circuit Breaker)
                        </div>
                        <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                          Ejects failing endpoints based on consecutive upstream errors.
                        </div>
                      </div>
                      <Switch
                        checked={form.health.passive_enabled}
                        disabled={!canWrite}
                        onChange={(passive_enabled) =>
                          updateForm({ health: { ...form.health, passive_enabled } })
                        }
                        label="Enable Passive Health Check"
                      />
                    </div>
                    <div
                      className={`grid grid-cols-1 sm:grid-cols-2 gap-3 ${
                        form.health.passive_enabled ? '' : 'opacity-50'
                      }`}
                    >
                      <Field label="Max Consecutive Failures" hint="count" required>
                        <NumInput
                          value={form.health.passive_max_failures}
                          disabled={!canWrite}
                          onChange={(passive_max_failures) =>
                            updateForm({ health: { ...form.health, passive_max_failures } })
                          }
                        />
                      </Field>
                      <Field
                        label="Ejection Cooldown"
                        hint={formatDurationMs(form.health.passive_cooldown_ms)}
                        required
                      >
                        <NumInput
                          value={form.health.passive_cooldown_ms}
                          disabled={!canWrite}
                          onChange={(passive_cooldown_ms) =>
                            updateForm({ health: { ...form.health, passive_cooldown_ms } })
                          }
                        />
                      </Field>
                    </div>
                  </div>

                  <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/50 dark:bg-[#141619] p-3.5 space-y-2.5">
                    <div className="flex items-center justify-between gap-2">
                      <div>
                        <div className="text-xs font-semibold text-[#24292E] dark:text-[#F0F2F5]">
                          Active Health Probing
                        </div>
                        <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                          Periodically sends HTTP or TCP probes to each physical endpoint.
                        </div>
                      </div>
                      <Switch
                        checked={form.health.active_enabled}
                        disabled={!canWrite}
                        onChange={(active_enabled) =>
                          updateForm({ health: { ...form.health, active_enabled } })
                        }
                        label="Enable Active Health Check"
                      />
                    </div>
                    <div
                      className={`grid grid-cols-1 sm:grid-cols-3 gap-3 ${
                        form.health.active_enabled ? '' : 'opacity-50'
                      }`}
                    >
                      <Field label="Check Type" required>
                        <Select
                          disabled={!canWrite}
                          value={form.health.active_check_type}
                          onChange={(e) =>
                            updateForm({
                              health: {
                                ...form.health,
                                active_check_type: e.target.value as 'http' | 'tcp',
                              },
                            })
                          }
                        >
                          <option value="http">HTTP Probe</option>
                          <option value="tcp">TCP Connect</option>
                        </Select>
                      </Field>
                      <Field
                        label="Probe Interval"
                        hint={formatDurationMs(form.health.active_interval_ms)}
                        required
                      >
                        <NumInput
                          value={form.health.active_interval_ms}
                          disabled={!canWrite}
                          onChange={(active_interval_ms) =>
                            updateForm({ health: { ...form.health, active_interval_ms } })
                          }
                        />
                      </Field>
                      <Field
                        label="Probe Timeout"
                        hint={formatDurationMs(form.health.active_timeout_ms)}
                        required
                      >
                        <NumInput
                          value={form.health.active_timeout_ms}
                          disabled={!canWrite}
                          onChange={(active_timeout_ms) =>
                            updateForm({ health: { ...form.health, active_timeout_ms } })
                          }
                        />
                      </Field>
                      <Field label="Unhealthy Threshold" hint="fails" required>
                        <NumInput
                          value={form.health.active_unhealthy_threshold}
                          disabled={!canWrite}
                          onChange={(active_unhealthy_threshold) =>
                            updateForm({
                              health: { ...form.health, active_unhealthy_threshold },
                            })
                          }
                        />
                      </Field>
                      <Field label="Healthy Threshold" hint="passes" required>
                        <NumInput
                          value={form.health.active_healthy_threshold}
                          disabled={!canWrite}
                          onChange={(active_healthy_threshold) =>
                            updateForm({
                              health: { ...form.health, active_healthy_threshold },
                            })
                          }
                        />
                      </Field>
                      {form.health.active_check_type === 'http' && (
                        <>
                          <Field label="Probe Path" hint="starts with /" required>
                            <Input
                              className="mono"
                              disabled={!canWrite}
                              value={form.health.active_path}
                              onChange={(e) =>
                                updateForm({
                                  health: { ...form.health, active_path: e.target.value },
                                })
                              }
                              placeholder="/healthz"
                            />
                          </Field>
                          <div className="sm:col-span-3">
                            <Field label="Expected HTTP Statuses" hint="comma-separated" required>
                              <Input
                                className="mono"
                                disabled={!canWrite}
                                value={form.health.active_expected_statuses}
                                onChange={(e) =>
                                  updateForm({
                                    health: {
                                      ...form.health,
                                      active_expected_statuses: e.target.value,
                                    },
                                  })
                                }
                                placeholder="200, 204"
                              />
                            </Field>
                          </div>
                        </>
                      )}
                    </div>
                  </div>
                </div>
              </Panel>

              <Panel
                title="Upstream TLS / mTLS"
                subtitle="Encrypt traffic to backend endpoints with optional client-certificate mTLS."
                actions={
                  <label className="inline-flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC] cursor-pointer">
                    <Switch
                      checked={form.tls.enabled}
                      disabled={!canWrite || form.transport === 'rdma'}
                      onChange={(en) => {
                        setAutoTlsEnabled(false);
                        updateForm({
                          tls: {
                            ...form.tls,
                            enabled: en,
                            alpn:
                              en && !form.tls.alpn.trim()
                                ? defaultAlpnForApp(form.appProto, form.transport)
                                : form.tls.alpn,
                          },
                        });
                      }}
                      label="Enable Upstream TLS"
                    />
                    <span>{form.tls.enabled ? 'TLS Enabled' : 'Plaintext'}</span>
                  </label>
                }
              >
                {form.tls.enabled ? (
                  <div className="space-y-3">
                    <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                      <Field label="SNI Hostnames" hint="comma-separated" required>
                        <Input
                          className="mono"
                          disabled={!canWrite}
                          value={form.tls.sni}
                          onChange={(e) =>
                            updateForm({ tls: { ...form.tls, sni: e.target.value } })
                          }
                          placeholder="backend.internal.local"
                        />
                      </Field>
                      <Field label="ALPN Protocols" hint="comma-separated" required>
                        <Input
                          className="mono"
                          disabled={!canWrite}
                          value={form.tls.alpn}
                          onChange={(e) =>
                            updateForm({ tls: { ...form.tls, alpn: e.target.value } })
                          }
                          placeholder="h2, http/1.1"
                        />
                      </Field>
                    </div>
                    <div className="flex flex-wrap items-center gap-5">
                      <span className="text-xs font-medium text-slate-500 dark:text-[#8E95A5]">
                        TLS Versions:
                      </span>
                      <label className="inline-flex items-center gap-1.5 text-xs cursor-pointer">
                        <input
                          type="checkbox"
                          disabled={!canWrite}
                          checked={form.tls.tls12}
                          onChange={(e) =>
                            updateForm({ tls: { ...form.tls, tls12: e.target.checked } })
                          }
                        />
                        <span>tls1.2</span>
                      </label>
                      <label className="inline-flex items-center gap-1.5 text-xs cursor-pointer">
                        <input
                          type="checkbox"
                          disabled={!canWrite}
                          checked={form.tls.tls13}
                          onChange={(e) =>
                            updateForm({ tls: { ...form.tls, tls13: e.target.checked } })
                          }
                        />
                        <span>tls1.3</span>
                      </label>
                      <label className="inline-flex items-center gap-2 text-xs ml-auto cursor-pointer">
                        <Switch
                          checked={form.tls.insecure_skip_verify}
                          disabled={!canWrite}
                          onChange={(insecure_skip_verify) =>
                            updateForm({ tls: { ...form.tls, insecure_skip_verify } })
                          }
                          label="Insecure Skip Verify"
                        />
                        <span>Insecure Skip Verify</span>
                      </label>
                    </div>
                    <Field label="CA Bundle PEM" hint="optional">
                      <Textarea
                        rows={3}
                        className="mono text-[11.5px]"
                        disabled={!canWrite}
                        value={form.tls.ca_pem}
                        onChange={(e) =>
                          updateForm({ tls: { ...form.tls, ca_pem: e.target.value } })
                        }
                        placeholder="-----BEGIN CERTIFICATE-----"
                      />
                    </Field>
                    <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                      <Field label="mTLS Client Cert PEM" hint="optional">
                        <Textarea
                          rows={3}
                          className="mono text-[11.5px]"
                          disabled={!canWrite}
                          value={form.tls.client_cert_pem}
                          onChange={(e) =>
                            updateForm({
                              tls: { ...form.tls, client_cert_pem: e.target.value },
                            })
                          }
                          placeholder="-----BEGIN CERTIFICATE-----"
                        />
                      </Field>
                      <Field
                        label="mTLS Client Key PEM"
                        hint={isEdit ? 'leave •••••••• to keep existing key' : 'optional'}
                      >
                        <Textarea
                          rows={3}
                          className="mono text-[11.5px]"
                          disabled={!canWrite}
                          value={form.tls.client_key_pem}
                          onChange={(e) =>
                            updateForm({
                              tls: { ...form.tls, client_key_pem: e.target.value },
                            })
                          }
                          placeholder="-----BEGIN PRIVATE KEY-----"
                        />
                      </Field>
                    </div>
                  </div>
                ) : (
                  <div className="text-xs text-slate-500 dark:text-[#8E95A5]">
                    {form.transport === 'rdma'
                      ? 'RDMA transport operates directly over zero-copy RDMA fabric without TLS.'
                      : `Connections to backend endpoints use plaintext ${form.transport.toUpperCase()}. Toggle the switch above to enable TLS or mTLS.`}
                  </div>
                )}
              </Panel>
            </div>
          )}
        </div>

        <aside className="space-y-4">
          <Panel title="Cluster Summary">
            <dl className="space-y-2.5 text-xs">
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">Protocol</dt>
                <dd className="flex items-center gap-1">
                  <Badge tone="neutral" className="mono">
                    {form.transport.toUpperCase()}
                  </Badge>
                  <Badge tone={appProtoTone(form.appProto)} className="mono">
                    {appProtoLabel(form.appProto)}
                  </Badge>
                </dd>
              </div>
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">Discovery</dt>
                <dd className="mono text-[#24292E] dark:text-[#F0F2F5]">
                  {form.mode === 'endpoints'
                    ? `${form.endpoints.filter((e) => e.address.trim()).length} static endpoint(s)`
                    : `${form.dns.host}:${form.dns.port}`}
                </dd>
              </div>
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">Load Balancer</dt>
                <dd className="mono text-[#24292E] dark:text-[#F0F2F5]">{form.lbAlgo}</dd>
              </div>
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">Timeouts</dt>
                <dd className="mono text-[#24292E] dark:text-[#F0F2F5]">
                  {formatDurationMs(form.timeouts.connect_ms)} /{' '}
                  {formatDurationMs(form.timeouts.idle_ms)} /{' '}
                  {formatDurationMs(form.timeouts.request_ms)}
                </dd>
              </div>
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">Health Checks</dt>
                <dd className="flex items-center gap-1">
                  <Badge tone={form.health.passive_enabled ? 'emerald' : 'neutral'}>
                    Passive {form.health.passive_enabled ? 'ON' : 'OFF'}
                  </Badge>
                  <Badge tone={form.health.active_enabled ? 'emerald' : 'neutral'}>
                    Active {form.health.active_enabled ? 'ON' : 'OFF'}
                  </Badge>
                </dd>
              </div>
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">Security</dt>
                <dd>
                  <Badge tone={form.tls.enabled ? 'green' : 'neutral'}>
                    {form.tls.enabled
                      ? form.tls.client_cert_pem.trim()
                        ? 'mTLS'
                        : 'TLS'
                      : 'Plaintext'}
                  </Badge>
                </dd>
              </div>
            </dl>
          </Panel>

          {isEdit && (
            <Panel
              title="Referenced By Routes"
              subtitle={
                attachedRoutes.length > 0
                  ? `${attachedRoutes.length} route(s) forward traffic to this upstream`
                  : 'Not currently referenced by any route'
              }
            >
              {attachedRoutes.length === 0 ? (
                <div className="text-xs text-slate-400 dark:text-[#6E7687]">
                  No routes point to this upstream yet.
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
                            {r.listener_id} · {rule}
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
        title="Delete Draft Upstream?"
        message={`Delete upstream "${editingUpstream?.id}" from the Working Draft?${
          attachedRoutes.length > 0
            ? ` Warning: ${attachedRoutes.length} route(s) currently reference this upstream.`
            : ''
        }`}
        confirmLabel="Delete Upstream"
        onCancel={() => setDeleteOpen(false)}
        onConfirm={() => void confirmDelete()}
      />
    </div>
  );
}
