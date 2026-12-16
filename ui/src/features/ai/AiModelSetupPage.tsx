import { useEffect, useMemo, useState } from 'react';
import { useNavigate, useParams } from 'react-router-dom';
import { toast } from 'sonner';
import {
  AlertTriangle,
  ArrowLeft,
  Code2,
  Save,
  ShieldCheck,
  Sliders,
  Trash2,
} from 'lucide-react';
import { apiRequest } from '../../api/client';
import type { AiModel, ListResponse, LlmUpstream } from '../../api/types';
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
  };
}

function fromModel(m: AiModel): ModelForm {
  const g = m.guardrail;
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
  const [form, setForm] = useState<ModelForm>(emptyForm);
  const [tab, setTab] = useState<SetupTab>('form');
  const [saving, setSaving] = useState(false);
  const [deleteOpen, setDeleteOpen] = useState(false);

  useEffect(() => {
    let active = true;
    const load = async () => {
      setLoading(true);
      try {
        const [uRes, mRes] = await Promise.all([
          apiRequest<ListResponse<LlmUpstream>>('/api/v1/ai/upstreams').catch(() => ({
            items: [] as LlmUpstream[],
            total: 0,
          })),
          routeId
            ? apiRequest<AiModel>(`/api/v1/ai/models/${encodeURIComponent(routeId)}`).catch(() => null)
            : Promise.resolve(null),
        ]);
        if (!active) return;
        const ups = uRes.items ?? [];
        setUpstreams(ups);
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
  }, [routeId]);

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
              Bind an exact OpenAI wire model name 1:1 to an LLM Upstream with isolated Guardrail and global quota caps.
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
              <div className="flex items-end pb-1">
                <Switch
                  checked={form.enabled}
                  disabled={!canWrite}
                  onChange={(enabled) => setForm({ ...form, enabled })}
                  label="Model Enabled"
                />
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
            title="Per-Model Guardrail Override"
            subtitle="When disabled, inherits the AI Listener guardrail. When enabled, runs dedicated zero-DOM DFA scanning for this model."
            actions={
              <Badge tone={form.guardrail_enabled ? 'purple' : 'neutral'}>
                <ShieldCheck className="w-3 h-3" /> {form.guardrail_enabled ? 'Custom Override' : 'Inherit Listener'}
              </Badge>
            }
          >
            <div className="space-y-4">
              <Switch
                checked={form.guardrail_enabled}
                disabled={!canWrite}
                onChange={(guardrail_enabled) => setForm({ ...form, guardrail_enabled })}
                label="Enable Per-Model Guardrail"
              />

              {form.guardrail_enabled && (
                <div className="space-y-4 pt-2 border-t border-[#DCE1E7] dark:border-[#2C3235]">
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
                    <div className="flex items-end pb-1">
                      <Switch
                        checked={form.guardrail_scan_output}
                        disabled={!canWrite}
                        onChange={(guardrail_scan_output) => setForm({ ...form, guardrail_scan_output })}
                        label="Scan Streaming SSE Output"
                      />
                    </div>
                  </div>
                  <div className="flex flex-wrap gap-5">
                    <Switch
                      checked={form.guardrail_detect_secrets}
                      disabled={!canWrite}
                      onChange={(guardrail_detect_secrets) => setForm({ ...form, guardrail_detect_secrets })}
                      label="Detect Secrets (vda_, sk-, AWS, GitHub, JWT, PEM)"
                    />
                    <Switch
                      checked={form.guardrail_detect_pii}
                      disabled={!canWrite}
                      onChange={(guardrail_detect_pii) => setForm({ ...form, guardrail_detect_pii })}
                      label="Detect PII (Email, Credit Card, SSN)"
                    />
                    <Switch
                      checked={form.guardrail_detect_prompt_injection}
                      disabled={!canWrite}
                      onChange={(guardrail_detect_prompt_injection) =>
                        setForm({ ...form, guardrail_detect_prompt_injection })
                      }
                      label="Detect Prompt Injection"
                    />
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
