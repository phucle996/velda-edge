import { useEffect, useMemo, useState } from 'react';
import { useNavigate, useParams } from 'react-router-dom';
import { toast } from 'sonner';
import {
  AlertTriangle,
  ArrowLeft,
  Code2,
  Database,
  Save,
  ShieldCheck,
  Sliders,
  Trash2,
} from 'lucide-react';
import { apiRequest } from '../../api/client';
import type { AiModel, ETP, ListResponse, LlmUpstream } from '../../api/types';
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
import { formatBytes, formatDurationSecs } from '../listeners/schema';

type SetupTab = 'form' | 'preview';

const ALLOWED_STORAGE_ETP_KINDS = new Set([
  'valkey',
  'redis',
  'dragonfly',
  'aws_elasticache',
  'gcp_memorystore',
  'upstash',
  'postgres',
  'mysql',
]);

interface ModelForm {
  id: string;
  model_name: string;
  llm_upstream_id: string;
  tokens_5h_limit: number;
  tokens_7d_limit: number;
  max_inflight: number;
  enabled: boolean;
  guardrail_enabled: boolean;
  guardrail_action: 'block' | 'redact';
  guardrail_scan_output: boolean;
  guardrail_detect_secrets: boolean;
  guardrail_detect_pii: boolean;
  guardrail_detect_prompt_injection: boolean;
  guardrail_blocked_terms_text: string;
  cache_enabled: boolean;
  cache_exact_max_bytes: number;
  cache_ttl_secs: number;
  cache_charge_quota_on_hit: boolean;
  cache_semantic_enabled: boolean;
  cache_embedding_model_id: string;
  cache_vector_etp_id: string;
  cache_similarity_threshold: number;
  cache_max_semantic_candidates: number;
}

function emptyForm(): ModelForm {
  return {
    id: '',
    model_name: '',
    llm_upstream_id: '',
    tokens_5h_limit: 0,
    tokens_7d_limit: 0,
    max_inflight: 0,
    enabled: true,
    guardrail_enabled: false,
    guardrail_action: 'block',
    guardrail_scan_output: false,
    guardrail_detect_secrets: true,
    guardrail_detect_pii: false,
    guardrail_detect_prompt_injection: false,
    guardrail_blocked_terms_text: '',
    cache_enabled: false,
    cache_exact_max_bytes: 64 * 1024 * 1024,
    cache_ttl_secs: 300,
    cache_charge_quota_on_hit: false,
    cache_semantic_enabled: false,
    cache_embedding_model_id: '',
    cache_vector_etp_id: '',
    cache_similarity_threshold: 0.92,
    cache_max_semantic_candidates: 128,
  };
}

function fromModel(m: AiModel): ModelForm {
  const g = m.guardrail;
  const c = m.cache;
  return {
    id: m.id,
    model_name: m.model_name,
    llm_upstream_id: m.llm_upstream_id,
    tokens_5h_limit: m.tokens_5h_limit,
    tokens_7d_limit: m.tokens_7d_limit,
    max_inflight: m.max_inflight,
    enabled: m.enabled,
    guardrail_enabled: Boolean(g?.enabled),
    guardrail_action: g?.action === 'redact' ? 'redact' : 'block',
    guardrail_scan_output: Boolean(g?.scan_output),
    guardrail_detect_secrets: g ? Boolean(g.detect_secrets) : true,
    guardrail_detect_pii: Boolean(g?.detect_pii),
    guardrail_detect_prompt_injection: Boolean(g?.detect_prompt_injection),
    guardrail_blocked_terms_text: (g?.blocked_terms ?? []).join('\n'),
    cache_enabled: Boolean(c?.enabled),
    cache_exact_max_bytes: c?.exact_max_bytes || 64 * 1024 * 1024,
    cache_ttl_secs: c?.ttl_secs || 300,
    cache_charge_quota_on_hit: Boolean(c?.charge_quota_on_hit),
    cache_semantic_enabled: Boolean(c?.semantic_enabled),
    cache_embedding_model_id: c?.embedding_model_id ?? '',
    cache_vector_etp_id: c?.vector_etp_id ?? '',
    cache_similarity_threshold: c?.similarity_threshold || 0.92,
    cache_max_semantic_candidates: c?.max_semantic_candidates || 128,
  };
}

export function AiModelSetupPage() {
  const { id: routeId } = useParams<{ id?: string }>();
  const navigate = useNavigate();
  const { can } = useAuth();
  const canWrite = can('upstreams:write');
  const isEdit = Boolean(routeId);

  const [loading, setLoading] = useState(true);
  const [notFound, setNotFound] = useState(false);
  const [upstreams, setUpstreams] = useState<LlmUpstream[]>([]);
  const [models, setModels] = useState<AiModel[]>([]);
  const [etps, setEtps] = useState<ETP[]>([]);
  const [form, setForm] = useState<ModelForm>(emptyForm);
  const [tab, setTab] = useState<SetupTab>('form');
  const [saving, setSaving] = useState(false);
  const [deleteOpen, setDeleteOpen] = useState(false);

  const storageEtps = useMemo(
    () => etps.filter((e) => e.enabled && ALLOWED_STORAGE_ETP_KINDS.has(e.kind)),
    [etps],
  );

  const embeddingModels = useMemo(() => {
    const selfId = (routeId ?? form.id).trim();
    return models.filter((m) => m.enabled && m.id !== selfId);
  }, [models, routeId, form.id]);

  useEffect(() => {
    let active = true;
    const load = async () => {
      setLoading(true);
      try {
        const [uRes, allModelsRes, eRes, mRes] = await Promise.all([
          apiRequest<ListResponse<LlmUpstream>>('/api/v1/ai/upstreams').catch(() => ({
            items: [] as LlmUpstream[],
            total: 0,
          })),
          apiRequest<ListResponse<AiModel>>('/api/v1/ai/models').catch(() => ({
            items: [] as AiModel[],
            total: 0,
          })),
          can('etp:read')
            ? apiRequest<ListResponse<ETP>>('/api/v1/etps?limit=500').catch(() => ({
                items: [] as ETP[],
                total: 0,
              }))
            : Promise.resolve({ items: [] as ETP[], total: 0 }),
          routeId
            ? apiRequest<AiModel>(`/api/v1/ai/models/${encodeURIComponent(routeId)}`).catch(() => null)
            : Promise.resolve(null),
        ]);
        if (!active) return;
        const ups = uRes.items ?? [];
        setUpstreams(ups);
        setModels(allModelsRes.items ?? []);
        setEtps(eRes.items ?? []);
        if (routeId) {
          if (!mRes) {
            setNotFound(true);
          } else {
            setForm(fromModel(mRes));
          }
        } else if (ups.length > 0) {
          setForm((prev) => ({ ...prev, llm_upstream_id: prev.llm_upstream_id || ups[0].id }));
        }
      } finally {
        if (active) setLoading(false);
      }
    };
    void load();
    return () => {
      active = false;
    };
  }, [routeId, can]);

  const payload = useMemo(() => {
    const blocked_terms = form.guardrail_blocked_terms_text
      .split(/[\n,]/)
      .map((s) => s.trim())
      .filter(Boolean);
    return {
      ...(isEdit ? {} : { id: form.id.trim() }),
      model_name: form.model_name.trim(),
      llm_upstream_id: form.llm_upstream_id.trim(),
      tokens_5h_limit: Number(form.tokens_5h_limit) || 0,
      tokens_7d_limit: Number(form.tokens_7d_limit) || 0,
      max_inflight: Number(form.max_inflight) || 0,
      enabled: form.enabled,
      guardrail: form.guardrail_enabled
        ? {
            enabled: true,
            action: form.guardrail_action,
            scan_output: form.guardrail_scan_output,
            detect_secrets: form.guardrail_detect_secrets,
            detect_pii: form.guardrail_detect_pii,
            detect_prompt_injection: form.guardrail_detect_prompt_injection,
            blocked_terms,
          }
        : null,
      cache: form.cache_enabled
        ? {
            enabled: true,
            exact_max_bytes: Number(form.cache_exact_max_bytes),
            ttl_secs: Number(form.cache_ttl_secs),
            charge_quota_on_hit: form.cache_charge_quota_on_hit,
            semantic_enabled: form.cache_semantic_enabled,
            ...(form.cache_semantic_enabled
              ? {
                  embedding_model_id: form.cache_embedding_model_id.trim(),
                  vector_etp_id: form.cache_vector_etp_id.trim(),
                  similarity_threshold: Number(form.cache_similarity_threshold),
                  max_semantic_candidates: Number(form.cache_max_semantic_candidates),
                }
              : {}),
          }
        : null,
    };
  }, [form, isEdit]);

  const handleSave = async () => {
    if (!isEdit && !form.id.trim()) {
      toast.error('Model ID (slug) is required');
      return;
    }
    if (!form.model_name.trim()) {
      toast.error('Exact OpenAI model_name is required');
      return;
    }
    if (!form.llm_upstream_id.trim()) {
      toast.error('Select a target LLM Upstream');
      return;
    }
    if (form.cache_enabled) {
      if (
        !Number.isFinite(form.cache_exact_max_bytes) ||
        form.cache_exact_max_bytes < 1024 * 1024 ||
        form.cache_exact_max_bytes > 1024 * 1024 * 1024
      ) {
        toast.error('Exact RAM Budget must be between 1 MiB and 1 GiB');
        return;
      }
      if (!Number.isFinite(form.cache_ttl_secs) || form.cache_ttl_secs < 1 || form.cache_ttl_secs > 86400) {
        toast.error('Cache TTL must be between 1 and 86400 seconds');
        return;
      }
      if (form.cache_semantic_enabled) {
        if (!form.cache_embedding_model_id.trim()) {
          toast.error('Semantic cache requires an Embedding AI Model');
          return;
        }
        if (form.cache_embedding_model_id.trim() === (routeId ?? form.id).trim()) {
          toast.error('Embedding AI Model cannot reference the model itself');
          return;
        }
        if (!form.cache_vector_etp_id.trim()) {
          toast.error('Semantic cache requires a Vector Storage ETP');
          return;
        }
        if (
          !Number.isFinite(form.cache_similarity_threshold) ||
          form.cache_similarity_threshold < 0.8 ||
          form.cache_similarity_threshold > 0.9999
        ) {
          toast.error('Cosine Similarity Threshold must be between 0.80 and 0.9999');
          return;
        }
        if (
          !Number.isFinite(form.cache_max_semantic_candidates) ||
          form.cache_max_semantic_candidates < 8 ||
          form.cache_max_semantic_candidates > 1024
        ) {
          toast.error('Max Semantic Candidates must be between 8 and 1024');
          return;
        }
      }
    }
    setSaving(true);
    try {
      if (isEdit && routeId) {
        await apiRequest(`/api/v1/ai/models/${encodeURIComponent(routeId)}`, {
          method: 'PUT',
          body: payload,
        });
        toast.success(`Updated AI model "${routeId}"`);
      } else {
        await apiRequest('/api/v1/ai/models', {
          method: 'POST',
          body: payload,
        });
        toast.success(`Created AI model "${form.id.trim()}"`);
      }
      window.dispatchEvent(new Event('velda:draft-changed'));
      navigate('/ai/models');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to save AI model');
    } finally {
      setSaving(false);
    }
  };

  const handleDelete = async () => {
    if (!routeId) return;
    try {
      await apiRequest(`/api/v1/ai/models/${encodeURIComponent(routeId)}`, { method: 'DELETE' });
      toast.success(`Deleted AI model "${routeId}"`);
      window.dispatchEvent(new Event('velda:draft-changed'));
      navigate('/ai/models');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete AI model');
    }
  };

  if (loading) {
    return <div className="py-16 text-center text-xs text-slate-500">Loading AI model...</div>;
  }

  if (notFound) {
    return (
      <div className="py-16 text-center space-y-3">
        <AlertTriangle className="w-6 h-6 text-amber-500 mx-auto" />
        <div className="text-sm font-medium text-[#24292E] dark:text-[#F0F2F5]">AI Model not found</div>
        <Button size="sm" variant="secondary" onClick={() => navigate('/ai/models')}>
          Back to AI Models
        </Button>
      </div>
    );
  }

  return (
    <div className="space-y-5 max-w-4xl">
      <div className="flex items-center justify-between gap-3">
        <div className="flex items-center gap-3">
          <Button size="sm" variant="ghost" onClick={() => navigate('/ai/models')}>
            <ArrowLeft className="w-4 h-4" />
          </Button>
          <div>
            <h1 className="text-lg font-semibold text-[#24292E] dark:text-[#F0F2F5]">
              {isEdit ? `Configure Model: ${routeId}` : 'New AI Model'}
            </h1>
            <p className="text-xs text-slate-500 dark:text-[#8E95A5]">
              Bind an exact OpenAI wire model name 1:1 to an LLM Upstream with per-model Guardrail, Prompt Cache, and global quota caps.
            </p>
          </div>
        </div>
        <div className="flex items-center gap-2">
          {isEdit && canWrite && (
            <Button size="sm" variant="danger" onClick={() => setDeleteOpen(true)}>
              <Trash2 className="w-3.5 h-3.5" /> Delete
            </Button>
          )}
          {canWrite && (
            <Button size="sm" variant="primary" onClick={() => void handleSave()} disabled={saving}>
              <Save className="w-3.5 h-3.5" /> {saving ? 'Saving...' : isEdit ? 'Save Changes' : 'Create Model'}
            </Button>
          )}
        </div>
      </div>

      <TabBar
        active={tab}
        onChange={(v) => setTab(v)}
        tabs={[
          { key: 'form', label: 'Configuration', icon: Sliders },
          { key: 'preview', label: 'JSON Preview', icon: Code2 },
        ]}
      />

      {tab === 'preview' ? (
        <Panel title="Compiled API Payload" subtitle="Sent to /api/v1/ai/models">
          <pre className="p-3 rounded-md bg-[#F8FAFC] dark:bg-[#0D0E12] border border-[#DCE1E7] dark:border-[#2C3235] text-xs mono overflow-x-auto">
            {JSON.stringify(payload, null, 2)}
          </pre>
        </Panel>
      ) : (
        <div className="space-y-5">
          <Panel title="Model Identity & Upstream Target" subtitle="1:1 binding to a pure infrastructure LLM Upstream pool">
            <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
              <Field label="Model ID" hint="unique slug (e.g. llama70b-prod)" required>
                <Input
                  className="mono"
                  disabled={isEdit || !canWrite}
                  placeholder="llama70b-prod"
                  value={form.id}
                  onChange={(e) => setForm({ ...form, id: e.target.value })}
                />
              </Field>
              <Field label="Exact OpenAI Wire Name" hint="exact 'model' string sent by clients" required>
                <Input
                  className="mono"
                  disabled={!canWrite}
                  placeholder="llama-3.3-70b-instruct"
                  value={form.model_name}
                  onChange={(e) => setForm({ ...form, model_name: e.target.value })}
                />
              </Field>
              <Field label="Target LLM Upstream" hint="1:1 dedicated connection pool" required>
                <Select
                  disabled={!canWrite}
                  value={form.llm_upstream_id}
                  onChange={(e) => setForm({ ...form, llm_upstream_id: e.target.value })}
                >
                  <option value="">Select LLM Upstream...</option>
                  {upstreams.map((u) => (
                    <option key={u.id} value={u.id}>
                      {u.id} ({u.transport.toUpperCase()} · {u.endpoints.map((ep) => ep.address).join(', ')})
                    </option>
                  ))}
                </Select>
              </Field>
              <div className="flex items-end pb-1.5">
                <label className="inline-flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC] cursor-pointer">
                  <Switch
                    checked={form.enabled}
                    disabled={!canWrite}
                    onChange={(enabled) => setForm({ ...form, enabled })}
                    label="Model Enabled"
                  />
                  <span>Model Enabled</span>
                </label>
              </div>
            </div>
          </Panel>

          <Panel
            title="Model-Level Global Quota Cap"
            subtitle="Protects the backing GPU cluster across all keys (0 = unlimited; adds only 1 compressed 32B/core slot)"
          >
            <div className="grid grid-cols-1 md:grid-cols-3 gap-4">
              <Field label="5-Hour Global Token Cap" hint="0 = unlimited">
                <Input
                  type="number"
                  min={0}
                  className="mono"
                  disabled={!canWrite}
                  value={form.tokens_5h_limit}
                  onChange={(e) => setForm({ ...form, tokens_5h_limit: Number(e.target.value) || 0 })}
                />
              </Field>
              <Field label="7-Day Global Token Cap" hint="0 = unlimited">
                <Input
                  type="number"
                  min={0}
                  className="mono"
                  disabled={!canWrite}
                  value={form.tokens_7d_limit}
                  onChange={(e) => setForm({ ...form, tokens_7d_limit: Number(e.target.value) || 0 })}
                />
              </Field>
              <Field label="Max Global In-Flight" hint="0 = unlimited">
                <Input
                  type="number"
                  min={0}
                  className="mono"
                  disabled={!canWrite}
                  value={form.max_inflight}
                  onChange={(e) => setForm({ ...form, max_inflight: Number(e.target.value) || 0 })}
                />
              </Field>
            </div>
          </Panel>

          <Panel
            title="Prompt Guardrail (Wire-Speed SIMD / DFA)"
            subtitle="Zero-IO in-memory protection against secret leaks, PII, prompt injection, and forbidden phrases on input prompts and SSE output streams."
            actions={
              <Badge tone={form.guardrail_enabled ? 'purple' : 'neutral'}>
                <ShieldCheck className="w-3 h-3" /> {form.guardrail_enabled ? form.guardrail_action : 'Disabled'}
              </Badge>
            }
          >
            <div className="space-y-4">
              <label className="inline-flex items-center gap-2 text-xs font-medium text-[#24292E] dark:text-[#F0F2F5] cursor-pointer">
                <Switch
                  checked={form.guardrail_enabled}
                  disabled={!canWrite}
                  onChange={(guardrail_enabled) => setForm({ ...form, guardrail_enabled })}
                  label="Enable Prompt Guardrail"
                />
                <span>Enable Prompt Guardrail</span>
              </label>

              {form.guardrail_enabled && (
                <div className="space-y-4 pt-3 border-t border-[#DCE1E7] dark:border-[#2C3235]">
                  <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                    <Field label="Enforcement Action">
                      <Select
                        disabled={!canWrite}
                        value={form.guardrail_action}
                        onChange={(e) =>
                          setForm({ ...form, guardrail_action: e.target.value === 'redact' ? 'redact' : 'block' })
                        }
                      >
                        <option value="block">Block (HTTP 400 guardrail_blocked)</option>
                        <option value="redact">Redact ([REDACTED] in-place; injections still block)</option>
                      </Select>
                    </Field>
                    <div className="flex items-end pb-1.5">
                      <label className="inline-flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC] cursor-pointer">
                        <Switch
                          checked={form.guardrail_scan_output}
                          disabled={!canWrite}
                          onChange={(guardrail_scan_output) => setForm({ ...form, guardrail_scan_output })}
                          label="Scan Streaming SSE Output"
                        />
                        <span>Scan Streaming SSE Output &amp; cancel GPU on leak</span>
                      </label>
                    </div>
                  </div>
                  <div className="flex flex-wrap gap-x-6 gap-y-2.5">
                    <label className="inline-flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC] cursor-pointer">
                      <Switch
                        checked={form.guardrail_detect_secrets}
                        disabled={!canWrite}
                        onChange={(guardrail_detect_secrets) => setForm({ ...form, guardrail_detect_secrets })}
                        label="Detect Secrets"
                      />
                      <span>Detect Secrets (vda_, sk-, AWS, GitHub, JWT, PEM)</span>
                    </label>
                    <label className="inline-flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC] cursor-pointer">
                      <Switch
                        checked={form.guardrail_detect_pii}
                        disabled={!canWrite}
                        onChange={(guardrail_detect_pii) => setForm({ ...form, guardrail_detect_pii })}
                        label="Detect PII"
                      />
                      <span>Detect PII (Email, Credit Card, SSN)</span>
                    </label>
                    <label className="inline-flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC] cursor-pointer">
                      <Switch
                        checked={form.guardrail_detect_prompt_injection}
                        disabled={!canWrite}
                        onChange={(guardrail_detect_prompt_injection) =>
                          setForm({ ...form, guardrail_detect_prompt_injection })
                        }
                        label="Detect Prompt Injection"
                      />
                      <span>Detect Prompt Injection</span>
                    </label>
                  </div>
                  <Field label="Custom Blocked Terms" hint="one per line or comma-separated (max 256)">
                    <textarea
                      rows={3}
                      disabled={!canWrite}
                      value={form.guardrail_blocked_terms_text}
                      onChange={(e) => setForm({ ...form, guardrail_blocked_terms_text: e.target.value })}
                      placeholder="Project-Orion&#10;internal-codename"
                      className="w-full rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#141619] px-3 py-2 text-xs mono text-[#24292E] dark:text-[#F0F2F5]"
                    />
                  </Field>
                </div>
              )}
            </div>
          </Panel>

          <Panel
            title="Prompt Cache (Exact + Semantic)"
            subtitle="Tenant-, model-, temperature-, and context-isolated SSE cache. Exact cache serves normalized prompt hits from RAM (<1 µs); Semantic cache matches meaning via an Embedding AI Model + Vector Storage ETP."
            actions={
              <Badge tone={form.cache_enabled ? 'blue' : 'neutral'}>
                <Database className="w-3 h-3" />{' '}
                {!form.cache_enabled
                  ? 'Disabled'
                  : form.cache_semantic_enabled
                    ? 'Exact + Semantic'
                    : 'Exact RAM'}
              </Badge>
            }
          >
            <div className="space-y-4">
              <label className="inline-flex items-center gap-2 text-xs font-medium text-[#24292E] dark:text-[#F0F2F5] cursor-pointer">
                <Switch
                  checked={form.cache_enabled}
                  disabled={!canWrite}
                  onChange={(cache_enabled) => setForm({ ...form, cache_enabled })}
                  label="Enable Prompt Cache"
                />
                <span>Enable Prompt Cache</span>
              </label>

              {form.cache_enabled && (
                <div className="space-y-4 pt-3 border-t border-[#DCE1E7] dark:border-[#2C3235]">
                  <div className="grid grid-cols-1 md:grid-cols-3 gap-4">
                    <Field
                      label="Exact RAM Budget"
                      hint={`${formatBytes(form.cache_exact_max_bytes)} (1 MiB – 1 GiB)`}
                      required
                    >
                      <Input
                        type="number"
                        min={1024 * 1024}
                        max={1024 * 1024 * 1024}
                        className="mono"
                        disabled={!canWrite}
                        value={form.cache_exact_max_bytes}
                        onChange={(e) =>
                          setForm({ ...form, cache_exact_max_bytes: Number(e.target.value) || 0 })
                        }
                      />
                    </Field>
                    <Field
                      label="Cache TTL (secs)"
                      hint={`${formatDurationSecs(form.cache_ttl_secs)} (≤ 86400)`}
                      required
                    >
                      <Input
                        type="number"
                        min={1}
                        max={86400}
                        className="mono"
                        disabled={!canWrite}
                        value={form.cache_ttl_secs}
                        onChange={(e) =>
                          setForm({ ...form, cache_ttl_secs: Number(e.target.value) || 0 })
                        }
                      />
                    </Field>
                    <div className="flex items-end pb-1.5">
                      <label className="inline-flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC] cursor-pointer">
                        <Switch
                          checked={form.cache_charge_quota_on_hit}
                          disabled={!canWrite}
                          onChange={(cache_charge_quota_on_hit) =>
                            setForm({ ...form, cache_charge_quota_on_hit })
                          }
                          label="Charge Token Quota on Cache Hit"
                        />
                        <span>Charge Token Quota on Cache Hit</span>
                      </label>
                    </div>
                  </div>

                  <div className="pt-3 border-t border-[#DCE1E7] dark:border-[#2C3235] space-y-3">
                    <label className="inline-flex items-center gap-2 text-xs font-medium text-[#24292E] dark:text-[#F0F2F5] cursor-pointer">
                      <Switch
                        checked={form.cache_semantic_enabled}
                        disabled={!canWrite}
                        onChange={(cache_semantic_enabled) =>
                          setForm({ ...form, cache_semantic_enabled })
                        }
                        label="Enable Semantic Vector Cache"
                      />
                      <span>Enable Semantic Vector Cache (SQ8 AVX2 + Storage ETP)</span>
                    </label>

                    {form.cache_semantic_enabled && (
                      <div className="grid grid-cols-1 md:grid-cols-2 gap-4 pt-1">
                        <Field
                          label="Embedding AI Model"
                          hint="select an existing AI Model (binds wire name + upstream)"
                          required
                        >
                          <Select
                            disabled={!canWrite}
                            value={form.cache_embedding_model_id}
                            onChange={(e) =>
                              setForm({ ...form, cache_embedding_model_id: e.target.value })
                            }
                          >
                            <option value="">Select AI Model...</option>
                            {embeddingModels.map((m) => (
                              <option key={m.id} value={m.id}>
                                {m.id} ({m.model_name} → {m.llm_upstream_id})
                              </option>
                            ))}
                            {form.cache_embedding_model_id &&
                              !embeddingModels.some((m) => m.id === form.cache_embedding_model_id) && (
                                <option value={form.cache_embedding_model_id}>
                                  {form.cache_embedding_model_id} (saved)
                                </option>
                              )}
                          </Select>
                        </Field>
                        <Field label="Vector Storage ETP" hint="mandatory KV / SQL ETP" required>
                          <Select
                            disabled={!canWrite}
                            value={form.cache_vector_etp_id}
                            onChange={(e) =>
                              setForm({ ...form, cache_vector_etp_id: e.target.value })
                            }
                          >
                            <option value="">Select storage ETP...</option>
                            {storageEtps.map((e) => (
                              <option key={e.id} value={e.id}>
                                {e.id} ({e.kind})
                              </option>
                            ))}
                            {form.cache_vector_etp_id &&
                              !storageEtps.some((e) => e.id === form.cache_vector_etp_id) && (
                                <option value={form.cache_vector_etp_id}>
                                  {form.cache_vector_etp_id} (saved)
                                </option>
                              )}
                          </Select>
                        </Field>
                        <Field label="Cosine Similarity Threshold" hint="0.80 – 0.9999" required>
                          <Input
                            type="number"
                            step="0.01"
                            min={0.8}
                            max={0.9999}
                            className="mono"
                            disabled={!canWrite}
                            value={form.cache_similarity_threshold}
                            onChange={(e) =>
                              setForm({
                                ...form,
                                cache_similarity_threshold: Number(e.target.value) || 0,
                              })
                            }
                          />
                        </Field>
                        <Field label="Max Semantic Candidates" hint="8 – 1024" required>
                          <Input
                            type="number"
                            min={8}
                            max={1024}
                            className="mono"
                            disabled={!canWrite}
                            value={form.cache_max_semantic_candidates}
                            onChange={(e) =>
                              setForm({
                                ...form,
                                cache_max_semantic_candidates: Number(e.target.value) || 0,
                              })
                            }
                          />
                        </Field>
                      </div>
                    )}
                  </div>
                </div>
              )}
            </div>
          </Panel>
        </div>
      )}

      <ConfirmDialog
        open={deleteOpen}
        title={`Delete AI Model "${routeId ?? ''}"?`}
        message="Remove this model from any AI Listeners before deleting."
        confirmLabel="Delete"
        danger
        onCancel={() => setDeleteOpen(false)}
        onConfirm={() => void handleDelete()}
      />
    </div>
  );
}
