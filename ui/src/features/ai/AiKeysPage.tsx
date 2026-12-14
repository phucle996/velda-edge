import { useCallback, useEffect, useMemo, useState } from 'react';
import { toast } from 'sonner';
import {
  Check,
  Copy,
  KeyRound,
  Pencil,
  Plus,
  RefreshCw,
  RotateCcw,
  ShieldAlert,
  Trash2,
} from 'lucide-react';
import { apiRequest } from '../../api/client';
import type { AiKey, AiKeySecretResponse, ListResponse, LlmUpstream } from '../../api/types';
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
  Switch,
} from '../../components/ui';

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

export function AiKeysPage() {
  const { can } = useAuth();
  const canCreate = can('tokens:create');
  const canDelete = can('tokens:revoke');

  const [items, setItems] = useState<AiKey[]>([]);
  const [llmUpstreams, setLlmUpstreams] = useState<LlmUpstream[]>([]);
  const [loading, setLoading] = useState(true);
  const [drawerOpen, setDrawerOpen] = useState(false);
  const [editing, setEditing] = useState<AiKey | null>(null);
  const [form, setForm] = useState<KeyForm>(emptyForm);
  const [saving, setSaving] = useState(false);
  const [deleteTarget, setDeleteTarget] = useState<AiKey | null>(null);
  const [rotateTarget, setRotateTarget] = useState<AiKey | null>(null);
  const [revealedSecret, setRevealedSecret] = useState<{ id: string; token: string } | null>(null);
  const [copied, setCopied] = useState(false);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const [kRes, uRes] = await Promise.all([
        apiRequest<ListResponse<AiKey>>('/api/v1/ai/keys'),
        can('upstreams:read')
          ? apiRequest<ListResponse<LlmUpstream>>('/api/v1/ai/upstreams').catch(() => ({
              items: [] as LlmUpstream[],
            }))
          : Promise.resolve({ items: [] as LlmUpstream[] }),
      ]);
      setItems(kRes.items ?? []);
      setLlmUpstreams(uRes.items ?? []);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load AI keys');
    } finally {
      setLoading(false);
    }
  }, [can]);

  useEffect(() => {
    void load();
  }, [load]);

  const knownModels = useMemo(() => {
    const s = new Set<string>();
    for (const u of llmUpstreams) {
      for (const m of u.models ?? []) s.add(m);
    }
    return Array.from(s).sort();
  }, [llmUpstreams]);

  const openCreate = () => {
    setEditing(null);
    setForm(emptyForm());
    setDrawerOpen(true);
  };

  const openEdit = (k: AiKey) => {
    setEditing(k);
    setForm(fromKey(k));
    setDrawerOpen(true);
  };

  const toggleSuggestedModel = (model: string) => {
    const cur = form.allowedModelsText
      .split(/[\n,]/)
      .map((s) => s.trim())
      .filter(Boolean);
    const next = cur.includes(model) ? cur.filter((x) => x !== model) : [...cur, model];
    setForm((f) => ({ ...f, allowedModelsText: next.join(', ') }));
  };

  const handleSave = async () => {
    const id = (editing ? editing.id : form.id).trim();
    if (!id) {
      toast.error('AI Key ID is required');
      return;
    }
    const allowed_models = form.allow_all_models
      ? []
      : form.allowedModelsText
          .split(/[\n,]/)
          .map((s) => s.trim())
          .filter(Boolean);

    const body: Record<string, unknown> = {
      id,
      name: form.name.trim() || id,
      allow_all_models: form.allow_all_models,
      allowed_models,
      tokens_5h_limit: Math.max(0, Number(form.tokens_5h_limit) || 0),
      tokens_7d_limit: Math.max(0, Number(form.tokens_7d_limit) || 0),
      max_inflight: Math.max(0, Number(form.max_inflight) || 0),
      enabled: form.enabled,
    };
    if (form.expires_at.trim()) {
      body.expires_at = new Date(form.expires_at).toISOString();
    }

    setSaving(true);
    try {
      if (editing) {
        await apiRequest(`/api/v1/ai/keys/${encodeURIComponent(editing.id)}`, {
          method: 'PUT',
          body: JSON.stringify(body),
        });
        toast.success(`Updated AI key "${editing.id}"`);
      } else {
        const created = await apiRequest<AiKeySecretResponse>('/api/v1/ai/keys', {
          method: 'POST',
          body: JSON.stringify(body),
        });
        setRevealedSecret({ id: created.key.id, token: created.plaintext_key });
        setCopied(false);
        toast.success(`Created AI key "${created.key.id}" — copy the secret now`);
      }
      setDrawerOpen(false);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to save AI key');
    } finally {
      setSaving(false);
    }
  };

  const handleRotate = async () => {
    if (!rotateTarget) return;
    try {
      const res = await apiRequest<AiKeySecretResponse>(
        `/api/v1/ai/keys/${encodeURIComponent(rotateTarget.id)}/rotate`,
        { method: 'POST' },
      );
      setRevealedSecret({ id: res.key.id, token: res.plaintext_key });
      setCopied(false);
      setRotateTarget(null);
      toast.success(`Rotated AI key "${res.key.id}" — copy the new secret now`);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to rotate AI key');
    }
  };

  const handleDelete = async () => {
    if (!deleteTarget) return;
    try {
      await apiRequest(`/api/v1/ai/keys/${encodeURIComponent(deleteTarget.id)}`, {
        method: 'DELETE',
      });
      toast.success(`Revoked AI key "${deleteTarget.id}"`);
      setDeleteTarget(null);
      await load();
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

  return (
    <div className="space-y-5">
      <PageHeader
        title="AI Gateway Keys"
        subtitle="Dedicated LLM client access tokens (vda_...) with explicit model allowlists and 5-hour / 7-day token quotas. Separate from Control Plane API keys."
        actions={
          <div className="flex items-center gap-2">
            <Button size="sm" variant="secondary" onClick={() => void load()} disabled={loading}>
              <RefreshCw className={`w-3.5 h-3.5 ${loading ? 'animate-spin' : ''}`} /> Refresh
            </Button>
            {canCreate && (
              <Button size="sm" variant="primary" onClick={openCreate}>
                <Plus className="w-3.5 h-3.5" /> New AI Key
              </Button>
            )}
          </div>
        }
      />

      {revealedSecret && (
        <div className="rounded-lg border border-amber-400/60 bg-amber-50/90 dark:bg-amber-500/10 p-4 space-y-2">
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-2 text-xs font-semibold text-amber-800 dark:text-amber-300">
              <ShieldAlert className="w-4 h-4 shrink-0" />
              <span>
                AI Key Secret for <code className="mono">{revealedSecret.id}</code> — Shown Once Only
              </span>
            </div>
            <Button size="sm" variant="ghost" onClick={() => setRevealedSecret(null)}>
              Dismiss
            </Button>
          </div>
          <p className="text-[11px] text-amber-700 dark:text-amber-300/90">
            Velda stores only the SHA-256 hash. Refreshing this page hides the plaintext token forever.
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

      {!loading && items.length === 0 ? (
        <EmptyState
          icon={<KeyRound className="w-5 h-5" />}
          title="No AI Gateway keys created"
          description="Issue a dedicated AI key (vda_...) with explicit model allowlists and 5h / 7d token budgets."
          action={
            canCreate ? (
              <Button size="sm" variant="primary" onClick={openCreate}>
                <Plus className="w-3.5 h-3.5" /> Create AI Key
              </Button>
            ) : undefined
          }
        />
      ) : (
        <Panel title="Issued AI Keys" subtitle={`${items.length} visible under your hierarchy`}>
          <div className="overflow-x-auto">
            <table className="w-full text-left text-xs">
              <thead>
                <tr className="border-b border-[#DCE1E7] dark:border-[#2C3235] text-slate-500 dark:text-[#8E95A5]">
                  <th className="py-2 pr-3 font-medium">ID / Name</th>
                  <th className="py-2 px-3 font-medium">Prefix</th>
                  <th className="py-2 px-3 font-medium">Model Access</th>
                  <th className="py-2 px-3 font-medium">5h Limit</th>
                  <th className="py-2 px-3 font-medium">7d Limit</th>
                  <th className="py-2 px-3 font-medium">Status</th>
                  <th className="py-2 pl-3 text-right font-medium">Actions</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-slate-100 dark:divide-[#242830]">
                {items.map((k) => (
                  <tr key={k.id} className="hover:bg-slate-50/60 dark:hover:bg-[#191C22]">
                    <td className="py-2.5 pr-3">
                      <div className="mono font-medium text-[#24292E] dark:text-[#F0F2F5]">{k.id}</div>
                      {k.name && k.name !== k.id && (
                        <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">{k.name}</div>
                      )}
                    </td>
                    <td className="py-2.5 px-3 mono text-[11px] text-slate-600 dark:text-[#CCCCDC]">
                      {k.key_prefix}
                    </td>
                    <td className="py-2.5 px-3">
                      {k.allow_all_models ? (
                        <Badge tone="purple">Full (All Models)</Badge>
                      ) : k.allowed_models.length === 0 ? (
                        <Badge tone="red">None (Blocked)</Badge>
                      ) : (
                        <div className="flex flex-wrap gap-1 max-w-xs">
                          {k.allowed_models.map((m) => (
                            <Badge key={m} tone="neutral" className="mono">
                              {m}
                            </Badge>
                          ))}
                        </div>
                      )}
                    </td>
                    <td className="py-2.5 px-3 mono">{formatLimit(k.tokens_5h_limit)}</td>
                    <td className="py-2.5 px-3 mono">{formatLimit(k.tokens_7d_limit)}</td>
                    <td className="py-2.5 px-3">
                      <Badge tone={k.enabled ? 'green' : 'red'}>{k.enabled ? 'active' : 'disabled'}</Badge>
                    </td>
                    <td className="py-2.5 pl-3 text-right">
                      <div className="inline-flex items-center gap-1">
                        {canCreate && (
                          <>
                            <Button size="sm" variant="ghost" onClick={() => openEdit(k)} aria-label="Edit">
                              <Pencil className="w-3.5 h-3.5" />
                            </Button>
                            <Button
                              size="sm"
                              variant="ghost"
                              onClick={() => setRotateTarget(k)}
                              aria-label="Rotate key"
                            >
                              <RotateCcw className="w-3.5 h-3.5 text-amber-500" />
                            </Button>
                          </>
                        )}
                        {canDelete && (
                          <Button
                            size="sm"
                            variant="ghost"
                            onClick={() => setDeleteTarget(k)}
                            aria-label="Revoke"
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
        title={editing ? `Edit AI Key · ${editing.id}` : 'Issue New AI Key'}
        subtitle="Token quotas allow up to 5% in-flight overdraft and fail-closed if quota ETP storage is unreachable."
        width="max-w-xl"
        footer={
          <div className="flex items-center justify-end gap-2">
            <Button size="sm" variant="secondary" onClick={() => setDrawerOpen(false)}>
              Cancel
            </Button>
            <Button size="sm" variant="primary" onClick={() => void handleSave()} disabled={saving}>
              {saving ? 'Saving…' : editing ? 'Save Changes' : 'Create AI Key'}
            </Button>
          </div>
        }
      >
        <div className="space-y-4">
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <Field label="Key ID" hint="slug" required>
              <Input
                className="mono"
                disabled={Boolean(editing)}
                placeholder="prod-agent-key"
                value={form.id}
                onChange={(e) => setForm((f) => ({ ...f, id: e.target.value }))}
              />
            </Field>
            <Field label="Display Name">
              <Input
                placeholder="Production Coding Agent"
                value={form.name}
                onChange={(e) => setForm((f) => ({ ...f, name: e.target.value }))}
              />
            </Field>
          </div>

          <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] p-3 space-y-3">
            <div className="flex items-center justify-between gap-2">
              <div>
                <div className="text-xs font-medium text-[#24292E] dark:text-[#F0F2F5]">
                  Model Access Scope (Fail-Closed)
                </div>
                <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                  Leave Full off & allowlist empty to block all models (403).
                </div>
              </div>
              <label className="inline-flex items-center gap-2 text-xs cursor-pointer">
                <Switch
                  checked={form.allow_all_models}
                  onChange={(allow_all_models) => setForm((f) => ({ ...f, allow_all_models }))}
                  label="Full Access"
                />
                <span>Full (All Models)</span>
              </label>
            </div>

            {!form.allow_all_models && (
              <div className="space-y-2">
                <Field label="Allowed Models (Exact Names)" hint="empty = blocks all models">
                  <Input
                    className="mono"
                    placeholder="llama-3.3-70b-instruct"
                    value={form.allowedModelsText}
                    onChange={(e) => setForm((f) => ({ ...f, allowedModelsText: e.target.value }))}
                  />
                </Field>
                {knownModels.length > 0 && (
                  <div className="flex flex-wrap gap-1.5">
                    {knownModels.map((m) => {
                      const active = form.allowedModelsText
                        .split(/[\n,]/)
                        .map((s) => s.trim())
                        .includes(m);
                      return (
                        <button
                          key={m}
                          type="button"
                          onClick={() => toggleSuggestedModel(m)}
                          className={`rounded px-2 py-0.5 text-[11px] mono border transition ${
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
                )}
              </div>
            )}
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
            <Field label="5-Hour Token Limit" hint="0 = Unlimited">
              <Input
                type="number"
                className="mono"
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
                min={0}
                value={form.max_inflight}
                onChange={(e) =>
                  setForm((f) => ({ ...f, max_inflight: Number(e.target.value) || 0 }))
                }
              />
            </Field>
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 items-end">
            <Field label="Expires At (Optional)" hint="UTC local datetime">
              <Input
                type="datetime-local"
                value={form.expires_at}
                onChange={(e) => setForm((f) => ({ ...f, expires_at: e.target.value }))}
              />
            </Field>
            <div className="pb-1.5">
              <label className="inline-flex items-center gap-2 text-xs cursor-pointer">
                <Switch
                  checked={form.enabled}
                  onChange={(enabled) => setForm((f) => ({ ...f, enabled }))}
                  label="Enabled"
                />
                <span>Key Active</span>
              </label>
            </div>
          </div>
        </div>
      </Drawer>

      <ConfirmDialog
        open={Boolean(rotateTarget)}
        title={`Rotate AI Key "${rotateTarget?.id ?? ''}"?`}
        message="The previous token will immediately stop working on velda-edge once rotated. A new plaintext secret will be shown once."
        confirmLabel="Rotate Secret"
        danger
        onCancel={() => setRotateTarget(null)}
        onConfirm={() => void handleRotate()}
      />

      <ConfirmDialog
        open={Boolean(deleteTarget)}
        title={`Revoke AI Key "${deleteTarget?.id ?? ''}"?`}
        message="All clients using this key will immediately receive 401 Unauthorized."
        confirmLabel="Revoke Key"
        danger
        onCancel={() => setDeleteTarget(null)}
        onConfirm={() => void handleDelete()}
      />
    </div>
  );
}
