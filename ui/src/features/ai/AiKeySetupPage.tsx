import { useEffect, useMemo, useState } from 'react';
import { useNavigate, useParams } from 'react-router-dom';
import { toast } from 'sonner';
import {
  AlertTriangle,
  ArrowLeft,
  Check,
  Code2,
  Copy,
  RotateCcw,
  Save,
  ShieldAlert,
  Sliders,
  Trash2,
} from 'lucide-react';
import { apiRequest } from '../../api/client';
import type { AiKey, AiKeySecretResponse, ListResponse, LlmUpstream } from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import {
  Badge,
  Button,
  ConfirmDialog,
  Field,
  Input,
  Panel,
  Switch,
  TabBar,
} from '../../components/ui';

type SetupTab = 'form' | 'preview';

interface KeyForm {
  id: string;
  name: string;
  allow_all_models: boolean;
  allowedModelsText: string;
  tokens_5h_limit: number;
  tokens_7d_limit: number;
  max_inflight: number;
  expires_at: string;
  enabled: boolean;
}

function emptyForm(): KeyForm {
  return {
    id: '',
    name: '',
    allow_all_models: false,
    allowedModelsText: '',
    tokens_5h_limit: 0,
    tokens_7d_limit: 0,
    max_inflight: 0,
    expires_at: '',
    enabled: true,
  };
}

function fromKey(k: AiKey): KeyForm {
  return {
    id: k.id,
    name: k.name,
    allow_all_models: k.allow_all_models,
    allowedModelsText: (k.allowed_models ?? []).join(', '),
    tokens_5h_limit: k.tokens_5h_limit,
    tokens_7d_limit: k.tokens_7d_limit,
    max_inflight: k.max_inflight,
    expires_at: k.expires_at ? k.expires_at.slice(0, 16) : '',
    enabled: k.enabled,
  };
}

function formatLimit(n: number): string {
  if (!n || n <= 0) return 'Unlimited';
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(n % 1_000_000 === 0 ? 0 : 1)}M`;
  if (n >= 1_000) return `${(n / 1_000).toFixed(n % 1_000 === 0 ? 0 : 1)}K`;
  return String(n);
}

export function AiKeySetupPage() {
  const { id: routeId } = useParams<{ id?: string }>();
  const navigate = useNavigate();
  const { can } = useAuth();
  const canCreate = can('tokens:create');
  const canDelete = can('tokens:delete');

  const isEdit = Boolean(routeId);

  const [loading, setLoading] = useState(true);
  const [notFound, setNotFound] = useState(false);
  const [editing, setEditing] = useState<AiKey | null>(null);
  const [llmUpstreams, setLlmUpstreams] = useState<LlmUpstream[]>([]);
  const [form, setForm] = useState<KeyForm>(emptyForm);
  const [tab, setTab] = useState<SetupTab>('form');
  const [saving, setSaving] = useState(false);
  const [rotateOpen, setRotateOpen] = useState(false);
  const [deleteOpen, setDeleteOpen] = useState(false);
  const [revealedSecret, setRevealedSecret] = useState<{ id: string; token: string } | null>(null);
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    let active = true;
    const load = async () => {
      setLoading(true);
      try {
        const [kRes, uRes] = await Promise.all([
          routeId
            ? apiRequest<ListResponse<AiKey>>('/api/v1/ai/keys')
            : Promise.resolve({ items: [] as AiKey[], total: 0 }),
          can('upstreams:read')
            ? apiRequest<ListResponse<LlmUpstream>>('/api/v1/ai/upstreams').catch(() => ({
                items: [] as LlmUpstream[],
              }))
            : Promise.resolve({ items: [] as LlmUpstream[] }),
        ]);
        if (!active) return;
        setLlmUpstreams(uRes.items ?? []);
        if (routeId) {
          const found = (kRes.items ?? []).find((k) => k.id === routeId);
          if (!found) {
            setNotFound(true);
          } else {
            setEditing(found);
            setForm(fromKey(found));
          }
        }
      } catch (err) {
        if (!active) return;
        toast.error(err instanceof Error ? err.message : 'Failed to load AI key');
      } finally {
        if (active) setLoading(false);
      }
    };
    void load();
    return () => {
      active = false;
    };
  }, [routeId, can]);

  const knownModels = useMemo(() => {
    const s = new Set<string>();
    for (const u of llmUpstreams) {
      for (const m of u.models ?? []) s.add(m);
    }
    return Array.from(s).sort();
  }, [llmUpstreams]);

  const allowedModels = useMemo(
    () =>
      form.allow_all_models
        ? []
        : form.allowedModelsText
            .split(/[\n,]/)
            .map((s) => s.trim())
            .filter(Boolean),
    [form.allow_all_models, form.allowedModelsText],
  );

  const toggleSuggestedModel = (model: string) => {
    const next = allowedModels.includes(model)
      ? allowedModels.filter((x) => x !== model)
      : [...allowedModels, model];
    setForm((f) => ({ ...f, allowedModelsText: next.join(', ') }));
  };

  const warnings = useMemo(() => {
    const w: string[] = [];
    if (!isEdit && !form.id.trim()) {
      w.push('Key ID is required (slug format, e.g. prod-agent-key).');
    }
    if (!form.allow_all_models && allowedModels.length === 0) {
      w.push('Fail-closed scope: Full access is off and allowlist is empty — this key will block all models (403).');
    }
    return w;
  }, [isEdit, form.id, form.allow_all_models, allowedModels.length]);

  const payload = useMemo(() => {
    const id = (editing ? editing.id : form.id).trim();
    const body: Record<string, unknown> = {
      id,
      name: form.name.trim() || id,
      allow_all_models: form.allow_all_models,
      allowed_models: allowedModels,
      tokens_5h_limit: Math.max(0, Number(form.tokens_5h_limit) || 0),
      tokens_7d_limit: Math.max(0, Number(form.tokens_7d_limit) || 0),
      max_inflight: Math.max(0, Number(form.max_inflight) || 0),
      enabled: form.enabled,
    };
    if (form.expires_at.trim()) {
      body.expires_at = new Date(form.expires_at).toISOString();
    }
    return body;
  }, [editing, form, allowedModels]);

  const canSave = canCreate && !saving && Boolean((editing ? editing.id : form.id).trim());

  const handleSave = async () => {
    const id = (editing ? editing.id : form.id).trim();
    if (!id) {
      toast.error('AI Key ID is required');
      return;
    }

    setSaving(true);
    try {
      if (editing) {
        await apiRequest(`/api/v1/ai/keys/${encodeURIComponent(editing.id)}`, {
          method: 'PUT',
          body: payload,
        });
        toast.success(`Updated AI key "${editing.id}"`);
        window.dispatchEvent(new Event('velda:draft-changed'));
        navigate('/ai/keys');
      } else {
        const created = await apiRequest<AiKeySecretResponse>('/api/v1/ai/keys', {
          method: 'POST',
          body: payload,
        });
        toast.success(`Created AI key "${created.key.id}" — copy the secret now`);
        window.dispatchEvent(new Event('velda:draft-changed'));
        navigate('/ai/keys', {
          state: { revealedSecret: { id: created.key.id, token: created.plaintext_key } },
        });
      }
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to save AI key');
    } finally {
      setSaving(false);
    }
  };

  const handleRotate = async () => {
    if (!editing) return;
    try {
      const res = await apiRequest<AiKeySecretResponse>(
        `/api/v1/ai/keys/${encodeURIComponent(editing.id)}/rotate`,
        { method: 'POST' },
      );
      setEditing(res.key);
      setRevealedSecret({ id: res.key.id, token: res.plaintext_key });
      setCopied(false);
      setRotateOpen(false);
      toast.success(`Rotated AI key "${res.key.id}" — copy the new secret now`);
      window.dispatchEvent(new Event('velda:draft-changed'));
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to rotate AI key');
    }
  };

  const handleDelete = async () => {
    if (!editing) return;
    try {
      await apiRequest(`/api/v1/ai/keys/${encodeURIComponent(editing.id)}`, {
        method: 'DELETE',
      });
      toast.success(`Revoked AI key "${editing.id}"`);
      window.dispatchEvent(new Event('velda:draft-changed'));
      navigate('/ai/keys');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to revoke AI key');
    }
  };

  const copySecret = async () => {
    if (!revealedSecret) return;
    await navigator.clipboard.writeText(revealedSecret.token);
    setCopied(true);
    toast.success('Copied AI key to clipboard');
  };

  if (loading) {
    return (
      <div className="py-16 text-center text-xs text-slate-500 dark:text-[#8E95A5]">
        Loading AI key configuration…
      </div>
    );
  }

  if (notFound) {
    return (
      <div className="py-16 text-center space-y-3">
        <div className="text-sm font-medium text-[#24292E] dark:text-[#F0F2F5]">
          AI Key &ldquo;{routeId}&rdquo; not found
        </div>
        <Button size="sm" variant="secondary" onClick={() => navigate('/ai/keys')}>
          <ArrowLeft className="w-3.5 h-3.5" /> Back to AI Keys
        </Button>
      </div>
    );
  }

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-3 min-w-0">
          <Button size="sm" variant="secondary" onClick={() => navigate('/ai/keys')}>
            <ArrowLeft className="w-3.5 h-3.5" /> Back
          </Button>
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              <h1 className="text-base font-semibold text-[#24292E] dark:text-[#F0F2F5] truncate">
                {isEdit ? <span className="mono">{editing?.id}</span> : 'Issue New AI Key'}
              </h1>
              {form.allow_all_models ? (
                <Badge tone="purple">Full (All Models)</Badge>
              ) : allowedModels.length === 0 ? (
                <Badge tone="red">None (Blocked)</Badge>
              ) : (
                <Badge tone="blue">{allowedModels.length} model(s)</Badge>
              )}
              <Badge tone={form.enabled ? 'green' : 'red'}>
                {form.enabled ? 'active' : 'disabled'}
              </Badge>
            </div>
            <p className="text-xs text-slate-500 dark:text-[#8E95A5] truncate">
              Token quotas allow up to 5% in-flight overdraft and fail-closed if quota ETP storage is unreachable.
            </p>
          </div>
        </div>

        <div className="flex items-center gap-2 shrink-0">
          {isEdit && editing && canCreate && (
            <Button size="sm" variant="secondary" onClick={() => setRotateOpen(true)}>
              <RotateCcw className="w-3.5 h-3.5 text-amber-500" /> Rotate Secret
            </Button>
          )}
          {isEdit && editing && canDelete && (
            <Button size="sm" variant="danger" onClick={() => setDeleteOpen(true)}>
              <Trash2 className="w-3.5 h-3.5" /> Revoke
            </Button>
          )}
          {canCreate && (
            <Button size="sm" variant="primary" disabled={!canSave} onClick={() => void handleSave()}>
              <Save className="w-3.5 h-3.5" />
              {saving ? 'Saving…' : isEdit ? 'Save Changes' : 'Create AI Key'}
            </Button>
          )}
        </div>
      </div>

      {revealedSecret && (
        <div className="rounded-lg border border-amber-400/60 bg-amber-50/90 dark:bg-amber-500/10 p-4 space-y-2">
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-2 text-xs font-semibold text-amber-800 dark:text-amber-300">
              <ShieldAlert className="w-4 h-4 shrink-0" />
              <span>
                Rotated AI Key Secret for <code className="mono">{revealedSecret.id}</code> — Shown Once Only
              </span>
            </div>
            <Button size="sm" variant="ghost" onClick={() => setRevealedSecret(null)}>
              Dismiss
            </Button>
          </div>
          <p className="text-[11px] text-amber-700 dark:text-amber-300/90">
            Velda stores only the SHA-256 hash. Navigating away hides the plaintext token forever.
          </p>
          <div className="flex items-center gap-2">
            <code className="flex-1 rounded border border-amber-300/60 dark:border-amber-500/30 bg-white dark:bg-[#111217] px-3 py-2 text-xs mono text-[#24292E] dark:text-[#F0F2F5] select-all overflow-x-auto">
              {revealedSecret.token}
            </code>
            <Button size="sm" variant="primary" onClick={() => void copySecret()}>
              {copied ? <Check className="w-3.5 h-3.5" /> : <Copy className="w-3.5 h-3.5" />}
              {copied ? 'Copied' : 'Copy'}
            </Button>
          </div>
        </div>
      )}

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
              title="AI Key Payload"
              subtitle="Exact JSON sent to the Control Plane (secret token is generated server-side and hashed with SHA-256)."
            >
              <pre className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-[#111217] text-[#CCCCDC] p-4 text-[12px] mono overflow-x-auto leading-relaxed">
                {JSON.stringify(payload, null, 2)}
              </pre>
            </Panel>
          ) : (
            <div className="space-y-4">
              <Panel
                title="Key Identity"
                subtitle="Dedicated LLM client credential (vda_...), completely separate from Control Plane API keys."
                actions={
                  <label className="inline-flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC] cursor-pointer">
                    <Switch
                      checked={form.enabled}
                      disabled={!canCreate}
                      onChange={(enabled) => setForm((f) => ({ ...f, enabled }))}
                      label="Key Active"
                    />
                    <span>Key Active</span>
                  </label>
                }
              >
                <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                  <Field label="Key ID" hint="slug" required>
                    <Input
                      className="mono"
                      disabled={isEdit || !canCreate}
                      placeholder="prod-agent-key"
                      value={form.id}
                      onChange={(e) => setForm((f) => ({ ...f, id: e.target.value }))}
                    />
                  </Field>
                  <Field label="Display Name">
                    <Input
                      disabled={!canCreate}
                      placeholder="Production Coding Agent"
                      value={form.name}
                      onChange={(e) => setForm((f) => ({ ...f, name: e.target.value }))}
                    />
                  </Field>
                  <Field label="Expires At (Optional)" hint="UTC local datetime">
                    <Input
                      type="datetime-local"
                      disabled={!canCreate}
                      value={form.expires_at}
                      onChange={(e) => setForm((f) => ({ ...f, expires_at: e.target.value }))}
                    />
                  </Field>
                </div>
              </Panel>

              <Panel
                title="Model Access Scope (Fail-Closed)"
                subtitle="Leave Full off & allowlist empty to block all models (403)."
                actions={
                  <label className="inline-flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC] cursor-pointer">
                    <Switch
                      checked={form.allow_all_models}
                      disabled={!canCreate}
                      onChange={(allow_all_models) => setForm((f) => ({ ...f, allow_all_models }))}
                      label="Full Access"
                    />
                    <span>Full (All Models)</span>
                  </label>
                }
              >
                {form.allow_all_models ? (
                  <div className="text-xs text-slate-600 dark:text-[#8E95A5]">
                    This key is authorized to invoke any model mapped on any AI Gateway listener.
                  </div>
                ) : (
                  <div className="space-y-3">
                    <Field
                      label="Allowed Models (Exact Names)"
                      hint="comma or newline separated · empty = blocks all models"
                    >
                      <Input
                        className="mono"
                        disabled={!canCreate}
                        placeholder="llama-3.3-70b-instruct"
                        value={form.allowedModelsText}
                        onChange={(e) =>
                          setForm((f) => ({ ...f, allowedModelsText: e.target.value }))
                        }
                      />
                    </Field>
                    {knownModels.length > 0 && (
                      <div className="space-y-1.5">
                        <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                          Quick-select from configured LLM Upstreams:
                        </div>
                        <div className="flex flex-wrap gap-1.5">
                          {knownModels.map((m) => {
                            const active = allowedModels.includes(m);
                            return (
                              <button
                                key={m}
                                type="button"
                                disabled={!canCreate}
                                onClick={() => toggleSuggestedModel(m)}
                                className={`rounded px-2 py-0.5 text-[11px] mono border transition cursor-pointer ${
                                  active
                                    ? 'border-[var(--velda-accent)] bg-[var(--velda-accent)]/15 text-[var(--velda-accent)]'
                                    : 'border-[#DCE1E7] dark:border-[#2C3235] text-slate-600 dark:text-[#8E95A5]'
                                }`}
                              >
                                {active ? '✓ ' : '+ '}
                                {m}
                              </button>
                            );
                          })}
                        </div>
                      </div>
                    )}
                  </div>
                )}
              </Panel>

              <Panel
                title="Token Quotas & Concurrency"
                subtitle="0 in any limit means unlimited. Budgets are micro-sliced per core and reconciled against the mandatory Quota ETP."
              >
                <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                  <Field label="5-Hour Token Limit" hint="0 = Unlimited">
                    <Input
                      type="number"
                      className="mono"
                      disabled={!canCreate}
                      min={0}
                      value={form.tokens_5h_limit}
                      onChange={(e) =>
                        setForm((f) => ({ ...f, tokens_5h_limit: Number(e.target.value) || 0 }))
                      }
                    />
                  </Field>
                  <Field label="7-Day Token Limit" hint="0 = Unlimited">
                    <Input
                      type="number"
                      className="mono"
                      disabled={!canCreate}
                      min={0}
                      value={form.tokens_7d_limit}
                      onChange={(e) =>
                        setForm((f) => ({ ...f, tokens_7d_limit: Number(e.target.value) || 0 }))
                      }
                    />
                  </Field>
                  <Field label="Max In-Flight" hint="0 = Unlimited">
                    <Input
                      type="number"
                      className="mono"
                      disabled={!canCreate}
                      min={0}
                      value={form.max_inflight}
                      onChange={(e) =>
                        setForm((f) => ({ ...f, max_inflight: Number(e.target.value) || 0 }))
                      }
                    />
                  </Field>
                </div>
              </Panel>
            </div>
          )}
        </div>

        <aside className="space-y-4">
          <Panel title="Key Summary">
            <dl className="space-y-2 text-xs">
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">Key ID</dt>
                <dd className="mono font-medium text-[#24292E] dark:text-[#F0F2F5] truncate">
                  {form.id.trim() || '—'}
                </dd>
              </div>
              {editing?.key_prefix && (
                <div className="flex items-center justify-between gap-2">
                  <dt className="text-slate-500 dark:text-[#8E95A5]">Prefix</dt>
                  <dd className="mono text-[#24292E] dark:text-[#F0F2F5]">{editing.key_prefix}</dd>
                </div>
              )}
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">Model Scope</dt>
                <dd>
                  {form.allow_all_models ? (
                    <Badge tone="purple">Full</Badge>
                  ) : allowedModels.length === 0 ? (
                    <Badge tone="red">Blocked</Badge>
                  ) : (
                    <Badge tone="blue">{allowedModels.length} exact</Badge>
                  )}
                </dd>
              </div>
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">5h Token Limit</dt>
                <dd className="mono text-[#24292E] dark:text-[#F0F2F5]">
                  {formatLimit(form.tokens_5h_limit)}
                </dd>
              </div>
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">7d Token Limit</dt>
                <dd className="mono text-[#24292E] dark:text-[#F0F2F5]">
                  {formatLimit(form.tokens_7d_limit)}
                </dd>
              </div>
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">Max In-Flight</dt>
                <dd className="mono text-[#24292E] dark:text-[#F0F2F5]">
                  {formatLimit(form.max_inflight)}
                </dd>
              </div>
              <div className="flex items-center justify-between gap-2">
                <dt className="text-slate-500 dark:text-[#8E95A5]">Expires At</dt>
                <dd className="mono text-[#24292E] dark:text-[#F0F2F5]">
                  {form.expires_at ? form.expires_at.replace('T', ' ') : 'Never'}
                </dd>
              </div>
            </dl>
          </Panel>
        </aside>
      </div>

      <ConfirmDialog
        open={rotateOpen}
        title={`Rotate AI Key "${editing?.id ?? ''}"?`}
        message="The previous token will immediately stop working on velda-edge once rotated. A new plaintext secret will be shown once."
        confirmLabel="Rotate Secret"
        danger
        onCancel={() => setRotateOpen(false)}
        onConfirm={() => void handleRotate()}
      />

      <ConfirmDialog
        open={deleteOpen}
        title={`Revoke AI Key "${editing?.id ?? ''}"?`}
        message="All clients using this key will immediately receive 401 Unauthorized."
        confirmLabel="Revoke Key"
        danger
        onCancel={() => setDeleteOpen(false)}
        onConfirm={() => void handleDelete()}
      />
    </div>
  );
}
