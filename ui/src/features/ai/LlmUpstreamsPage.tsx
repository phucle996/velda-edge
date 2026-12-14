import { useCallback, useEffect, useState } from 'react';
import { toast } from 'sonner';
import {
  Cpu,
  KeyRound,
  Pencil,
  Plus,
  RefreshCw,
  ShieldCheck,
  Trash2,
} from 'lucide-react';
import { apiRequest } from '../../api/client';
import type { Endpoint, ListResponse, LlmUpstream } from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import {
  Badge,
  Button,
  ConfirmDialog,
  Drawer,
  EmptyState,
  Field,
  Input,
  PageHeader,
  Panel,
  Select,
  Switch,
} from '../../components/ui';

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

export function LlmUpstreamsPage() {
  const { can } = useAuth();
  const canCreate = can('upstreams:create');
  const canUpdate = can('upstreams:update');
  const canDelete = can('upstreams:delete');

  const [items, setItems] = useState<LlmUpstream[]>([]);
  const [loading, setLoading] = useState(true);
  const [drawerOpen, setDrawerOpen] = useState(false);
  const [editing, setEditing] = useState<LlmUpstream | null>(null);
  const [form, setForm] = useState<UpstreamForm>(emptyForm);
  const [saving, setSaving] = useState(false);
  const [deleteTarget, setDeleteTarget] = useState<LlmUpstream | null>(null);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const res = await apiRequest<ListResponse<LlmUpstream>>('/api/v1/ai/upstreams');
      setItems(res.items ?? []);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load LLM upstreams');
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const openCreate = () => {
    setEditing(null);
    setForm(emptyForm());
    setDrawerOpen(true);
  };

  const openEdit = (u: LlmUpstream) => {
    setEditing(u);
    setForm(fromUpstream(u));
    setDrawerOpen(true);
  };

  const handleSave = async () => {
    const id = (editing ? editing.id : form.id).trim();
    if (!id) {
      toast.error('LLM Upstream ID is required');
      return;
    }
    const endpoints = form.endpoints
      .map((e) => ({ address: e.address.trim(), weight: Math.max(1, Number(e.weight) || 1) }))
      .filter((e) => e.address);
    if (endpoints.length === 0) {
      toast.error('At least one backend endpoint (host:port) is required');
      return;
    }
    const models = form.modelsText
      .split(/[\n,]/)
      .map((s) => s.trim())
      .filter(Boolean);

    const body: Record<string, unknown> = {
      id,
      transport: form.transport,
      tls_enabled: form.tls_enabled,
      tls_sni: form.tls_sni.trim(),
      tls_insecure_skip_verify: form.tls_insecure_skip_verify,
      base_path: form.base_path.trim(),
      endpoints,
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

    setSaving(true);
    try {
      if (editing) {
        await apiRequest(`/api/v1/ai/upstreams/${encodeURIComponent(editing.id)}`, {
          method: 'PUT',
          body: JSON.stringify(body),
        });
        toast.success(`Updated LLM upstream "${editing.id}"`);
      } else {
        await apiRequest('/api/v1/ai/upstreams', {
          method: 'POST',
          body: JSON.stringify(body),
        });
        toast.success(`Created LLM upstream "${id}"`);
      }
      setDrawerOpen(false);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to save LLM upstream');
    } finally {
      setSaving(false);
    }
  };

  const handleDelete = async () => {
    if (!deleteTarget) return;
    try {
      await apiRequest(`/api/v1/ai/upstreams/${encodeURIComponent(deleteTarget.id)}`, {
        method: 'DELETE',
      });
      toast.success(`Deleted LLM upstream "${deleteTarget.id}"`);
      setDeleteTarget(null);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete LLM upstream');
    }
  };

  return (
    <div className="space-y-5">
      <PageHeader
        title="LLM Upstreams"
        subtitle="Dedicated OpenAI-compatible inference pools (vLLM, SGLang, TensorRT-LLM, cloud LLM endpoints) with KV-cache prefix affinity and DP-sealed provider keys."
        actions={
          <div className="flex items-center gap-2">
            <Button size="sm" variant="secondary" onClick={() => void load()} disabled={loading}>
              <RefreshCw className={`w-3.5 h-3.5 ${loading ? 'animate-spin' : ''}`} /> Refresh
            </Button>
            {canCreate && (
              <Button size="sm" variant="primary" onClick={openCreate}>
                <Plus className="w-3.5 h-3.5" /> New LLM Upstream
              </Button>
            )}
          </div>
        }
      />

      {!loading && items.length === 0 ? (
        <EmptyState
          icon={<Cpu className="w-5 h-5" />}
          title="No LLM upstreams configured"
          description="Create an LLM upstream pointing to your GPU cluster or OpenAI-compatible inference provider, then map exact model names on an AI Gateway listener."
          action={
            canCreate ? (
              <Button size="sm" variant="primary" onClick={openCreate}>
                <Plus className="w-3.5 h-3.5" /> Create LLM Upstream
              </Button>
            ) : undefined
          }
        />
      ) : (
        <Panel title="Configured LLM Upstreams" subtitle={`${items.length} visible under your hierarchy`}>
          <div className="overflow-x-auto">
            <table className="w-full text-left text-xs">
              <thead>
                <tr className="border-b border-[#DCE1E7] dark:border-[#2C3235] text-slate-500 dark:text-[#8E95A5]">
                  <th className="py-2 pr-3 font-medium">ID</th>
                  <th className="py-2 px-3 font-medium">Transport</th>
                  <th className="py-2 px-3 font-medium">Models (Exact)</th>
                  <th className="py-2 px-3 font-medium">Endpoints</th>
                  <th className="py-2 px-3 font-medium">Routing / Limits</th>
                  <th className="py-2 px-3 font-medium">Status</th>
                  <th className="py-2 pl-3 text-right font-medium">Actions</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-slate-100 dark:divide-[#242830]">
                {items.map((u) => (
                  <tr key={u.id} className="hover:bg-slate-50/60 dark:hover:bg-[#191C22]">
                    <td className="py-2.5 pr-3">
                      <div className="mono font-medium text-[#24292E] dark:text-[#F0F2F5]">{u.id}</div>
                      {u.has_provider_api_key && (
                        <div className="inline-flex items-center gap-1 text-[11px] text-emerald-600 dark:text-emerald-400 mt-0.5">
                          <KeyRound className="w-3 h-3" /> Sealed provider key
                        </div>
                      )}
                    </td>
                    <td className="py-2.5 px-3">
                      <div className="flex items-center gap-1.5">
                        <Badge tone="blue" className="mono">
                          {u.transport.toUpperCase()}
                        </Badge>
                        {u.tls_enabled && (
                          <Badge tone="green">
                            <ShieldCheck className="w-3 h-3" /> TLS
                          </Badge>
                        )}
                      </div>
                    </td>
                    <td className="py-2.5 px-3">
                      <div className="flex flex-wrap gap-1 max-w-xs">
                        {u.models.length > 0 ? (
                          u.models.map((m) => (
                            <Badge key={m} tone="neutral" className="mono">
                              {m}
                            </Badge>
                          ))
                        ) : (
                          <span className="text-slate-400">Any mapped</span>
                        )}
                      </div>
                    </td>
                    <td className="py-2.5 px-3 mono text-[11px] text-slate-600 dark:text-[#CCCCDC]">
                      {u.endpoints.map((e) => e.address).join(', ')}
                    </td>
                    <td className="py-2.5 px-3 text-[11px] text-slate-600 dark:text-[#8E95A5]">
                      <div>{u.kv_cache_affinity ? 'KV-Cache Maglev' : 'Round-Robin'}</div>
                      <div className="mono">
                        TTFT {(u.ttft_timeout_ms / 1000).toFixed(0)}s · max_inflight{' '}
                        {u.max_inflight_per_endpoint || '∞'}
                      </div>
                    </td>
                    <td className="py-2.5 px-3">
                      <Badge tone={u.enabled ? 'green' : 'red'}>{u.enabled ? 'enabled' : 'disabled'}</Badge>
                    </td>
                    <td className="py-2.5 pl-3 text-right">
                      <div className="inline-flex items-center gap-1">
                        {canUpdate && (
                          <Button size="sm" variant="ghost" onClick={() => openEdit(u)} aria-label="Edit">
                            <Pencil className="w-3.5 h-3.5" />
                          </Button>
                        )}
                        {canDelete && (
                          <Button
                            size="sm"
                            variant="ghost"
                            onClick={() => setDeleteTarget(u)}
                            aria-label="Delete"
                          >
                            <Trash2 className="w-3.5 h-3.5 text-red-500" />
                          </Button>
                        )}
                      </div>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </Panel>
      )}

      <Drawer
        open={drawerOpen}
        onClose={() => setDrawerOpen(false)}
        title={editing ? `Edit LLM Upstream · ${editing.id}` : 'New LLM Upstream'}
        subtitle="OpenAI-compatible backend pool. Provider API key is write-only and DP-sealed."
        width="max-w-2xl"
        footer={
          <div className="flex items-center justify-end gap-2">
            <Button size="sm" variant="secondary" onClick={() => setDrawerOpen(false)}>
              Cancel
            </Button>
            <Button size="sm" variant="primary" onClick={() => void handleSave()} disabled={saving}>
              {saving ? 'Saving…' : editing ? 'Save Changes' : 'Create LLM Upstream'}
            </Button>
          </div>
        }
      >
        <div className="space-y-4">
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <Field label="Upstream ID" hint="slug" required>
              <Input
                className="mono"
                disabled={Boolean(editing)}
                placeholder="vllm-llama70b"
                value={form.id}
                onChange={(e) => setForm((f) => ({ ...f, id: e.target.value }))}
              />
            </Field>
            <Field label="Transport Protocol" required>
              <Select
                value={form.transport}
                onChange={(e) =>
                  setForm((f) => ({ ...f, transport: e.target.value as UpstreamForm['transport'] }))
                }
              >
                <option value="http1">HTTP/1.1</option>
                <option value="http2">HTTP/2</option>
                <option value="rdma">RDMA</option>
              </Select>
            </Field>
          </div>

          <Field
            label="Exact Model Names"
            hint="comma or newline separated (no aliases)"
          >
            <Input
              className="mono"
              placeholder="llama-3.3-70b-instruct, qwen2.5-72b"
              value={form.modelsText}
              onChange={(e) => setForm((f) => ({ ...f, modelsText: e.target.value }))}
            />
          </Field>

          <div className="space-y-2">
            <div className="flex items-center justify-between">
              <span className="text-xs font-medium text-[#24292E] dark:text-[#F0F2F5]">
                Backend Endpoints (host:port)
              </span>
              <Button
                type="button"
                size="sm"
                variant="secondary"
                onClick={() =>
                  setForm((f) => ({ ...f, endpoints: [...f.endpoints, { address: '', weight: 1 }] }))
                }
              >
                <Plus className="w-3.5 h-3.5" /> Add Endpoint
              </Button>
            </div>
            {form.endpoints.map((ep, idx) => (
              <div key={idx} className="grid grid-cols-[minmax(0,1fr)_90px_auto] gap-2 items-center">
                <Input
                  className="mono"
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
                  disabled={form.endpoints.length <= 1}
                  onClick={() =>
                    setForm((f) => ({ ...f, endpoints: f.endpoints.filter((_, i) => i !== idx) }))
                  }
                >
                  <Trash2 className="w-3.5 h-3.5 text-red-500" />
                </Button>
              </div>
            ))}
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
            <Field label="TTFT Timeout (ms)" hint="500–600000" required>
              <Input
                type="number"
                className="mono"
                min={500}
                max={600000}
                value={form.ttft_timeout_ms}
                onChange={(e) =>
                  setForm((f) => ({ ...f, ttft_timeout_ms: Number(e.target.value) || 30_000 }))
                }
              />
            </Field>
            <Field label="Max In-Flight / EP" hint="0 = unlimited">
              <Input
                type="number"
                className="mono"
                min={0}
                value={form.max_inflight_per_endpoint}
                onChange={(e) =>
                  setForm((f) => ({ ...f, max_inflight_per_endpoint: Number(e.target.value) || 0 }))
                }
              />
            </Field>
            <Field label="Base Path" hint="optional prefix">
              <Input
                className="mono"
                placeholder="/openai"
                value={form.base_path}
                onChange={(e) => setForm((f) => ({ ...f, base_path: e.target.value }))}
              />
            </Field>
          </div>

          <div className="flex flex-wrap items-center gap-5 pt-1">
            <label className="inline-flex items-center gap-2 text-xs cursor-pointer">
              <Switch
                checked={form.kv_cache_affinity}
                onChange={(kv_cache_affinity) => setForm((f) => ({ ...f, kv_cache_affinity }))}
                label="KV-Cache Prefix Affinity"
              />
              <span>KV-Cache Prefix Affinity (Maglev)</span>
            </label>
            <label className="inline-flex items-center gap-2 text-xs cursor-pointer">
              <Switch
                checked={form.tls_enabled}
                onChange={(tls_enabled) => setForm((f) => ({ ...f, tls_enabled }))}
                label="Upstream TLS"
              />
              <span>Upstream TLS</span>
            </label>
            <label className="inline-flex items-center gap-2 text-xs cursor-pointer">
              <Switch
                checked={form.enabled}
                onChange={(enabled) => setForm((f) => ({ ...f, enabled }))}
                label="Enabled"
              />
              <span>Enabled</span>
            </label>
          </div>

          {form.tls_enabled && (
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 rounded-md border border-[#DCE1E7] dark:border-[#2C3235] p-3">
              <Field label="TLS SNI" hint="defaults to endpoint host">
                <Input
                  className="mono"
                  placeholder="api.openai.com"
                  value={form.tls_sni}
                  onChange={(e) => setForm((f) => ({ ...f, tls_sni: e.target.value }))}
                />
              </Field>
              <div className="flex items-end pb-1.5">
                <label className="inline-flex items-center gap-2 text-xs cursor-pointer">
                  <Switch
                    checked={form.tls_insecure_skip_verify}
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

          <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] p-3 space-y-2">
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
                disabled={form.clear_provider_api_key}
                placeholder={editing?.has_provider_api_key ? '••••••••••••••••' : 'sk-...'}
                value={form.provider_api_key}
                onChange={(e) => setForm((f) => ({ ...f, provider_api_key: e.target.value }))}
              />
            </Field>
            {editing?.has_provider_api_key && (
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
        </div>
      </Drawer>

      <ConfirmDialog
        open={Boolean(deleteTarget)}
        title={`Delete LLM Upstream "${deleteTarget?.id ?? ''}"?`}
        message="Make sure no AI Gateway listener maps models to this upstream before deleting."
        confirmLabel="Delete"
        danger
        onCancel={() => setDeleteTarget(null)}
        onConfirm={() => void handleDelete()}
      />
    </div>
  );
}
