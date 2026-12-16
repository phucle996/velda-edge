import { useEffect, useMemo, useState } from 'react';
import { useNavigate, useParams, useSearchParams } from 'react-router-dom';
import { toast } from 'sonner';
import {
  AlertTriangle,
  ArrowLeft,
  Code2,
  Copy,
  KeyRound,
  Plus,
  Save,
  ShieldCheck,
  Sliders,
  Trash2,
} from 'lucide-react';
import { apiRequest } from '../../api/client';
import type { Endpoint, ListResponse, LlmUpstream } from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import {
  Badge,
  Button,
  ConfirmDialog,
  Field,
  Input,
  Panel,
  Select,
  Switch,
  TabBar,
} from '../../components/ui';

type SetupTab = 'form' | 'preview';

interface UpstreamForm {
  id: string;
  transport: 'http1' | 'http2' | 'rdma';
  tls_enabled: boolean;
  tls_sni: string;
  tls_insecure_skip_verify: boolean;
  base_path: string;
  endpoints: Endpoint[];
  modelsText: string;
  kv_cache_affinity: boolean;
  max_inflight_per_endpoint: number;
  ttft_timeout_ms: number;
  provider_api_key: string;
  clear_provider_api_key: boolean;
  enabled: boolean;
}

function emptyForm(): UpstreamForm {
  return {
    id: '',
    transport: 'http1',
    tls_enabled: false,
    tls_sni: '',
    tls_insecure_skip_verify: false,
    base_path: '',
    endpoints: [{ address: '127.0.0.1:8000', weight: 1 }],
    modelsText: '',
    kv_cache_affinity: true,
    max_inflight_per_endpoint: 0,
    ttft_timeout_ms: 30_000,
    provider_api_key: '',
    clear_provider_api_key: false,
    enabled: true,
  };
}

function fromUpstream(u: LlmUpstream): UpstreamForm {
  return {
    id: u.id,
    transport: u.transport,
    tls_enabled: u.tls_enabled,
    tls_sni: u.tls_sni ?? '',
    tls_insecure_skip_verify: Boolean(u.tls_insecure_skip_verify),
    base_path: u.base_path ?? '',
    endpoints: u.endpoints.length > 0 ? u.endpoints.map((e) => ({ ...e })) : [{ address: '', weight: 1 }],
    modelsText: (u.models ?? []).join(', '),
    kv_cache_affinity: u.kv_cache_affinity,
    max_inflight_per_endpoint: u.max_inflight_per_endpoint,
    ttft_timeout_ms: u.ttft_timeout_ms || 30_000,
    provider_api_key: '',
    clear_provider_api_key: false,
    enabled: u.enabled,
  };
}

function parseModels(text: string): string[] {
  return text
    .split(/[\n,]/)
    .map((s) => s.trim())
    .filter(Boolean);
}

export function LlmUpstreamSetupPage() {
  const { id: routeId } = useParams<{ id?: string }>();
  const [searchParams] = useSearchParams();
  const navigate = useNavigate();
  const { can } = useAuth();
  const canWrite = can('upstreams:write');

  const isEdit = Boolean(routeId);
  const duplicateFrom = searchParams.get('duplicate') ?? undefined;

  const [loading, setLoading] = useState(Boolean(routeId || duplicateFrom));
  const [notFound, setNotFound] = useState(false);
  const [editing, setEditing] = useState<LlmUpstream | null>(null);
  const [form, setForm] = useState<UpstreamForm>(emptyForm);
  const [tab, setTab] = useState<SetupTab>('form');
  const [saving, setSaving] = useState(false);
  const [deleteOpen, setDeleteOpen] = useState(false);

  useEffect(() => {
    let active = true;
    const load = async () => {
      if (!routeId && !duplicateFrom) {
        setLoading(false);
        return;
      }
      setLoading(true);
      try {
        const res = await apiRequest<ListResponse<LlmUpstream>>('/api/v1/ai/upstreams');
        if (!active) return;
        const list = res.items ?? [];
        if (routeId) {
          const found = list.find((u) => u.id === routeId);
          if (!found) {
            setNotFound(true);
          } else {
            setEditing(found);
            setForm(fromUpstream(found));
          }
        } else if (duplicateFrom) {
          const source = list.find((u) => u.id === duplicateFrom);
          if (source) {
            const existingIds = new Set(list.map((u) => u.id));
            let candidate = `${source.id}-copy`;
            let idx = 2;
            while (existingIds.has(candidate)) {
              candidate = `${source.id}-copy-${idx}`;
              idx += 1;
            }
            setForm({ ...fromUpstream(source), id: candidate });
          }
        }
      } catch (err) {
        if (!active) return;
        toast.error(err instanceof Error ? err.message : 'Failed to load LLM upstream');
      } finally {
        if (active) setLoading(false);
      }
    };
    void load();
    return () => {
      active = false;
    };
  }, [routeId, duplicateFrom]);

  const cleanEndpoints = useMemo(
    () =>
      form.endpoints
        .map((e) => ({ address: e.address.trim(), weight: Math.max(1, Number(e.weight) || 1) }))
        .filter((e) => e.address),
    [form.endpoints],
  );

  const models = useMemo(() => parseModels(form.modelsText), [form.modelsText]);

  const warnings = useMemo(() => {
    const w: string[] = [];
    if (!isEdit && !form.id.trim()) {
      w.push('Upstream ID is required (slug format, e.g. vllm-llama70b).');
    }
    if (cleanEndpoints.length === 0) {
      w.push('At least one backend endpoint (host:port) is required.');
    }
    if (form.ttft_timeout_ms < 500 || form.ttft_timeout_ms > 600_000) {
      w.push('TTFT timeout must be between 500 ms and 600,000 ms.');
    }
    return w;
  }, [isEdit, form.id, cleanEndpoints.length, form.ttft_timeout_ms]);

  const payload = useMemo(() => {
    const id = (editing ? editing.id : form.id).trim();
    const body: Record<string, unknown> = {
      id,
      transport: form.transport,
      tls_enabled: form.tls_enabled,
      tls_sni: form.tls_sni.trim(),
      tls_insecure_skip_verify: form.tls_insecure_skip_verify,
      base_path: form.base_path.trim(),
      endpoints: cleanEndpoints,
      models,
      kv_cache_affinity: form.kv_cache_affinity,
      max_inflight_per_endpoint: Math.max(0, Number(form.max_inflight_per_endpoint) || 0),
      ttft_timeout_ms: Math.max(500, Number(form.ttft_timeout_ms) || 30_000),
      clear_provider_api_key: form.clear_provider_api_key,
      enabled: form.enabled,
    };
    if (!form.clear_provider_api_key && form.provider_api_key.trim()) {
      body.provider_api_key = form.provider_api_key.trim();
    }
    return body;
  }, [editing, form, cleanEndpoints, models]);

  const previewPayload = useMemo(() => {
    if (!payload.provider_api_key) return payload;
    return { ...payload, provider_api_key: '<redacted-write-only>' };
  }, [payload]);

  const canSave = canWrite && !saving && Boolean((editing ? editing.id : form.id).trim()) && cleanEndpoints.length > 0;

  const handleSave = async () => {
    const id = (editing ? editing.id : form.id).trim();
    if (!id) {
      toast.error('LLM Upstream ID is required');
      return;
    }
    if (cleanEndpoints.length === 0) {
      toast.error('At least one backend endpoint (host:port) is required');
      return;
    }

    setSaving(true);
    try {
      if (editing) {
        await apiRequest(`/api/v1/ai/upstreams/${encodeURIComponent(editing.id)}`, {
          method: 'PUT',
          body: payload,
        });
        toast.success(`Updated LLM upstream "${editing.id}"`);
      } else {
        await apiRequest('/api/v1/ai/upstreams', {
          method: 'POST',
          body: payload,
        });
        toast.success(`Created LLM upstream "${id}"`);
      }
      window.dispatchEvent(new Event('velda:draft-changed'));
      navigate('/ai/upstreams');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to save LLM upstream');
    } finally {
      setSaving(false);
    }
  };

  const handleDelete = async () => {
    if (!editing) return;
    try {
      await apiRequest(`/api/v1/ai/upstreams/${encodeURIComponent(editing.id)}`, {
        method: 'DELETE',
      });
      toast.success(`Deleted LLM upstream "${editing.id}"`);
      window.dispatchEvent(new Event('velda:draft-changed'));
      navigate('/ai/upstreams');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete LLM upstream');
    }
  };

  if (loading) {
    return (
      <div className="py-16 text-center text-xs text-slate-500 dark:text-[#8E95A5]">
        Loading LLM upstream configuration…
      </div>
    );
  }

  if (notFound) {
    return (
      <div className="py-16 text-center space-y-3">
        <div className="text-sm font-medium text-[#24292E] dark:text-[#F0F2F5]">
          LLM Upstream &ldquo;{routeId}&rdquo; not found
        </div>
        <Button size="sm" variant="secondary" onClick={() => navigate('/ai/upstreams')}>
          <ArrowLeft className="w-3.5 h-3.5" /> Back to LLM Upstreams
        </Button>
      </div>
    );
  }

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-3 min-w-0">
          <Button size="sm" variant="secondary" onClick={() => navigate('/ai/upstreams')}>
            <ArrowLeft className="w-3.5 h-3.5" /> Back
          </Button>
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              <h1 className="text-base font-semibold text-[#24292E] dark:text-[#F0F2F5] truncate">
                {isEdit ? (
                  <span className="mono">{editing?.id}</span>
                ) : (
                  'New LLM Upstream'
                )}
              </h1>
              <Badge tone="blue" className="mono">
                {form.transport.toUpperCase()}
              </Badge>
              {form.tls_enabled && (
                <Badge tone="green">
                  <ShieldCheck className="w-3 h-3" /> TLS
                </Badge>
              )}
              <Badge tone={form.enabled ? 'green' : 'red'}>
                {form.enabled ? 'enabled' : 'disabled'}
              </Badge>
            </div>
            <p className="text-xs text-slate-500 dark:text-[#8E95A5] truncate">
              OpenAI-compatible inference backend pool with KV-cache prefix affinity and write-only DP-sealed provider keys.
            </p>
          </div>
        </div>

        <div className="flex items-center gap-2 shrink-0">
          {isEdit && editing && canWrite && (
            <>
              <Button
                size="sm"
                variant="secondary"
                onClick={() =>
                  navigate(`/ai/upstreams/new?duplicate=${encodeURIComponent(editing.id)}`)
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
            <Button size="sm" variant="primary" disabled={!canSave} onClick={() => void handleSave()}>
              <Save className="w-3.5 h-3.5" />
              {saving ? 'Saving…' : isEdit ? 'Save Changes' : 'Create LLM Upstream'}
            </Button>
          )}
        </div>
      </div>

      {warnings.length > 0 && (
        <div className="rounded-md border border-amber-300/70 dark:border-amber-500/35 bg-amber-50/80 dark:bg-amber-500/10 px-4 py-3 space-y-1">
          {warnings.map((w) => (
            <div key={w} className="flex items-start gap-2 text-xs text-amber-800 dark:text-amber-300">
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
              { key: 'preview', label: 'JSON Preview', icon: Code2 },
            ]}
          />

          {tab === 'preview' ? (
            <Panel
              title="LLM Upstream Payload"
              subtitle="Exact JSON sent to the Control Plane (provider API key is redacted in preview)."
            >
              <pre className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-[#111217] text-[#CCCCDC] p-4 text-[12px] mono overflow-x-auto leading-relaxed">
                {JSON.stringify(previewPayload, null, 2)}
              </pre>
            </Panel>
          ) : (
            <div className="space-y-4">
              <Panel
                title="Core Identity & Transport"
                subtitle="Declare exact model names served by this inference pool (no aliases)."
                actions={
                  <label className="inline-flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC] cursor-pointer">
                    <Switch
                      checked={form.enabled}
                      disabled={!canWrite}
                      onChange={(enabled) => setForm((f) => ({ ...f, enabled }))}
                      label="Enabled"
                    />
                    <span>Enabled</span>
                  </label>
                }
              >
                <div className="space-y-3">
                  <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                    <Field label="Upstream ID" hint="slug" required>
                      <Input
                        className="mono"
                        disabled={isEdit || !canWrite}
                        placeholder="vllm-llama70b"
                        value={form.id}
                        onChange={(e) => setForm((f) => ({ ...f, id: e.target.value }))}
                      />
                    </Field>
                    <Field label="Transport Protocol" required>
                      <Select
                        disabled={!canWrite}
                        value={form.transport}
                        onChange={(e) =>
                          setForm((f) => ({
                            ...f,
                            transport: e.target.value as UpstreamForm['transport'],
                          }))
                        }
                      >
                        <option value="http1">HTTP/1.1</option>
                        <option value="http2">HTTP/2</option>
                        <option value="rdma">RDMA</option>
                      </Select>
                    </Field>
                    <Field label="Base Path" hint="optional prefix">
                      <Input
                        className="mono"
                        disabled={!canWrite}
                        placeholder="/openai"
                        value={form.base_path}
                        onChange={(e) => setForm((f) => ({ ...f, base_path: e.target.value }))}
                      />
                    </Field>
                  </div>

                  <Field
                    label="Exact Model Names"
                    hint="comma or newline separated (no aliases; leave empty to allow any mapped model)"
                  >
                    <Input
                      className="mono"
                      disabled={!canWrite}
                      placeholder="llama-3.3-70b-instruct, qwen2.5-72b"
                      value={form.modelsText}
                      onChange={(e) => setForm((f) => ({ ...f, modelsText: e.target.value }))}
                    />
                  </Field>
                </div>
              </Panel>

              <Panel
                title="Backend Endpoints"
                subtitle="Inference server host:port targets and relative load-balancing weights."
                actions={
                  canWrite && (
                    <Button
                      type="button"
                      size="sm"
                      variant="secondary"
                      onClick={() =>
                        setForm((f) => ({
                          ...f,
                          endpoints: [...f.endpoints, { address: '', weight: 1 }],
                        }))
                      }
                    >
                      <Plus className="w-3.5 h-3.5" /> Add Endpoint
                    </Button>
                  )
                }
              >
                <div className="space-y-2">
                  <div className="grid grid-cols-[minmax(0,1fr)_96px_auto] gap-2 text-[11px] font-medium text-slate-500 dark:text-[#8E95A5]">
                    <span>Address (host:port)</span>
                    <span>Weight</span>
                    <span className="w-8" />
                  </div>
                  {form.endpoints.map((ep, idx) => (
                    <div
                      key={idx}
                      className="grid grid-cols-[minmax(0,1fr)_96px_auto] gap-2 items-center"
                    >
                      <Input
                        className="mono"
                        disabled={!canWrite}
                        placeholder="10.0.1.10:8000"
                        value={ep.address}
                        onChange={(e) =>
                          setForm((f) => ({
                            ...f,
                            endpoints: f.endpoints.map((x, i) =>
                              i === idx ? { ...x, address: e.target.value } : x,
                            ),
                          }))
                        }
                      />
                      <Input
                        type="number"
                        className="mono"
                        disabled={!canWrite}
                        min={1}
                        value={ep.weight}
                        onChange={(e) =>
                          setForm((f) => ({
                            ...f,
                            endpoints: f.endpoints.map((x, i) =>
                              i === idx ? { ...x, weight: Number(e.target.value) || 1 } : x,
                            ),
                          }))
                        }
                      />
                      <Button
                        type="button"
                        size="sm"
                        variant="ghost"
                        disabled={!canWrite || form.endpoints.length <= 1}
                        onClick={() =>
                          setForm((f) => ({
                            ...f,
                            endpoints: f.endpoints.filter((_, i) => i !== idx),
                          }))
                        }
                        aria-label="Remove endpoint"
                      >
                        <Trash2 className="w-3.5 h-3.5 text-red-500" />
                      </Button>
                    </div>
                  ))}
                </div>
              </Panel>

              <Panel
                title="Routing, Concurrency & Timeouts"
                subtitle="Prefix-affinity routing maximizes vLLM/SGLang KV-cache reuse across GPU replicas."
              >
                <div className="space-y-3">
                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                    <Field label="TTFT Timeout (ms)" hint="500–600000" required>
                      <Input
                        type="number"
                        className="mono"
                        disabled={!canWrite}
                        min={500}
                        max={600000}
                        value={form.ttft_timeout_ms}
                        onChange={(e) =>
                          setForm((f) => ({
                            ...f,
                            ttft_timeout_ms: Number(e.target.value) || 30_000,
                          }))
                        }
                      />
                    </Field>
                    <Field label="Max In-Flight / Endpoint" hint="0 = unlimited">
                      <Input
                        type="number"
                        className="mono"
                        disabled={!canWrite}
                        min={0}
                        value={form.max_inflight_per_endpoint}
                        onChange={(e) =>
                          setForm((f) => ({
                            ...f,
                            max_inflight_per_endpoint: Number(e.target.value) || 0,
                          }))
                        }
                      />
                    </Field>
                  </div>

                  <div className="pt-2 border-t border-slate-100 dark:border-[#242830]">
                    <label className="inline-flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC] cursor-pointer">
                      <Switch
                        checked={form.kv_cache_affinity}
                        disabled={!canWrite}
                        onChange={(kv_cache_affinity) =>
                          setForm((f) => ({ ...f, kv_cache_affinity }))
                        }
                        label="KV-Cache Prefix Affinity"
                      />
                      <span>KV-Cache Prefix Affinity (Maglev consistent hashing on prompt prefix)</span>
                    </label>
                  </div>
                </div>
              </Panel>

              <Panel
                title="Upstream TLS & Provider Credentials"
                subtitle="Provider API key is write-only, encrypted at rest, and unsealed strictly in RAM on the Data Plane."
                actions={
                  <label className="inline-flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC] cursor-pointer">
                    <Switch
                      checked={form.tls_enabled}
                      disabled={!canWrite}
                      onChange={(tls_enabled) => setForm((f) => ({ ...f, tls_enabled }))}
                      label="Upstream TLS"
                    />
                    <span>Upstream TLS</span>
                  </label>
                }
              >
                <div className="space-y-3">
                  {form.tls_enabled && (
                    <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 pb-3 border-b border-slate-100 dark:border-[#242830]">
                      <Field label="TLS SNI" hint="defaults to endpoint host">
                        <Input
                          className="mono"
                          disabled={!canWrite}
                          placeholder="api.openai.com"
                          value={form.tls_sni}
                          onChange={(e) => setForm((f) => ({ ...f, tls_sni: e.target.value }))}
                        />
                      </Field>
                      <div className="flex items-end pb-1.5">
                        <label className="inline-flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC] cursor-pointer">
                          <Switch
                            checked={form.tls_insecure_skip_verify}
                            disabled={!canWrite}
                            onChange={(tls_insecure_skip_verify) =>
                              setForm((f) => ({ ...f, tls_insecure_skip_verify }))
                            }
                            label="Skip TLS Verify"
                          />
                          <span>Insecure skip verify</span>
                        </label>
                      </div>
                    </div>
                  )}

                  <Field
                    label="Provider API Key (Write-Only, DP-Sealed)"
                    hint={
                      editing?.has_provider_api_key
                        ? 'Currently set — leave blank to keep existing'
                        : 'Optional upstream Bearer key'
                    }
                  >
                    <Input
                      type="password"
                      className="mono"
                      disabled={!canWrite || form.clear_provider_api_key}
                      placeholder={editing?.has_provider_api_key ? '••••••••••••••••' : 'sk-...'}
                      value={form.provider_api_key}
                      onChange={(e) => setForm((f) => ({ ...f, provider_api_key: e.target.value }))}
                    />
                  </Field>
                  {editing?.has_provider_api_key && canWrite && (
                    <label className="inline-flex items-center gap-2 text-xs text-red-600 dark:text-red-400 cursor-pointer">
                      <input
                        type="checkbox"
                        checked={form.clear_provider_api_key}
                        onChange={(e) =>
                          setForm((f) => ({ ...f, clear_provider_api_key: e.target.checked }))
                        }
                      />
                      <span>Clear stored provider API key</span>
                    </label>
                  )}
                </div>
              </Panel>
            </div>
          )}
        </div>

        <aside className="space-y-4">
          <Panel title="Pool Summary">
            <dl className="space-y-2 text-xs">
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">Upstream ID</dt>
                <dd className="mono font-medium text-[#24292E] dark:text-[#F0F2F5] truncate">
                  {form.id.trim() || '—'}
                </dd>
              </div>
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">Transport</dt>
                <dd>
                  <Badge tone="blue" className="mono">
                    {form.transport.toUpperCase()}
                  </Badge>
                </dd>
              </div>
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">Routing</dt>
                <dd className="text-[#24292E] dark:text-[#F0F2F5]">
                  {form.kv_cache_affinity ? 'KV-Cache Maglev' : 'Round-Robin'}
                </dd>
              </div>
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">Endpoints</dt>
                <dd className="mono text-[#24292E] dark:text-[#F0F2F5]">{cleanEndpoints.length}</dd>
              </div>
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">Declared Models</dt>
                <dd className="mono text-[#24292E] dark:text-[#F0F2F5]">
                  {models.length > 0 ? models.length : 'Any mapped'}
                </dd>
              </div>
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">TTFT Timeout</dt>
                <dd className="mono text-[#24292E] dark:text-[#F0F2F5]">
                  {(form.ttft_timeout_ms / 1000).toFixed(1)}s
                </dd>
              </div>
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">Max In-Flight / EP</dt>
                <dd className="mono text-[#24292E] dark:text-[#F0F2F5]">
                  {form.max_inflight_per_endpoint > 0 ? form.max_inflight_per_endpoint : 'Unlimited'}
                </dd>
              </div>
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">Upstream TLS</dt>
                <dd>
                  <Badge tone={form.tls_enabled ? 'green' : 'neutral'}>
                    {form.tls_enabled ? 'TLS' : 'Plaintext'}
                  </Badge>
                </dd>
              </div>
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">Provider Key</dt>
                <dd className="inline-flex items-center gap-1 text-[#24292E] dark:text-[#F0F2F5]">
                  {form.clear_provider_api_key ? (
                    <Badge tone="red">Will clear</Badge>
                  ) : form.provider_api_key.trim() ? (
                    <Badge tone="green">
                      <KeyRound className="w-3 h-3" /> Will seal
                    </Badge>
                  ) : editing?.has_provider_api_key ? (
                    <Badge tone="green">
                      <KeyRound className="w-3 h-3" /> Sealed
                    </Badge>
                  ) : (
                    <Badge tone="neutral">None</Badge>
                  )}
                </dd>
              </div>
            </dl>
          </Panel>
        </aside>
      </div>

      <ConfirmDialog
        open={deleteOpen}
        title={`Delete LLM Upstream "${editing?.id ?? ''}"?`}
        message="Make sure no AI Gateway listener maps models to this upstream before deleting."
        confirmLabel="Delete"
        danger
        onCancel={() => setDeleteOpen(false)}
        onConfirm={() => void handleDelete()}
      />
    </div>
  );
}
