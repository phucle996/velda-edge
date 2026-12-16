import { useEffect, useMemo, useState } from 'react';
import { useNavigate } from 'react-router-dom';
import { toast } from 'sonner';
import {
  ArrowLeft,
  Check,
  Code2,
  KeyRound,
  Sliders,
} from 'lucide-react';
import { apiRequest } from '../../api/client';
import type { AiKeySecretResponse, AiModel, ListResponse } from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import {
  Badge,
  Button,
  Field,
  Input,
  Panel,
  Switch,
  TabBar,
} from '../../components/ui';

type SetupTab = 'form' | 'preview';

function defaultExpiryLocal(days: number): string {
  const d = new Date(Date.now() + days * 24 * 60 * 60 * 1000);
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

export function AiKeySetupPage() {
  const navigate = useNavigate();
  const { can } = useAuth();
  const canCreate = can('tokens:create');

  const [models, setModels] = useState<AiModel[]>([]);
  const [loading, setLoading] = useState(true);
  const [name, setName] = useState('');
  const [fullAccess, setFullAccess] = useState(false);
  const [selectedModels, setSelectedModels] = useState<string[]>([]);
  const [tokens5h, setTokens5h] = useState(0);
  const [tokens7d, setTokens7d] = useState(0);
  const [maxInflight, setMaxInflight] = useState(0);
  const [expiresAt, setExpiresAt] = useState(() => defaultExpiryLocal(30));
  const [tab, setTab] = useState<SetupTab>('form');
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    let active = true;
    const load = async () => {
      setLoading(true);
      try {
        if (can('upstreams:read')) {
          const res = await apiRequest<ListResponse<AiModel>>('/api/v1/ai/models').catch(() => ({
            items: [] as AiModel[],
            total: 0,
          }));
          if (active) setModels((res.items ?? []).filter((m) => m.enabled));
        }
      } finally {
        if (active) setLoading(false);
      }
    };
    void load();
    return () => {
      active = false;
    };
  }, [can]);

  const toggleModel = (modelId: string) => {
    setSelectedModels((prev) =>
      prev.includes(modelId) ? prev.filter((id) => id !== modelId) : [...prev, modelId],
    );
  };

  const payload = useMemo(() => {
    const allowed_models = fullAccess ? ['*'] : selectedModels;
    let expires_at: string | null = null;
    if (expiresAt.trim()) {
      const parsed = new Date(expiresAt);
      if (!Number.isNaN(parsed.getTime())) {
        expires_at = parsed.toISOString();
      }
    }
    return {
      name: name.trim(),
      allowed_models,
      tokens_5h_limit: Number(tokens5h) || 0,
      tokens_7d_limit: Number(tokens7d) || 0,
      max_inflight: Number(maxInflight) || 0,
      ...(expires_at ? { expires_at } : {}),
    };
  }, [expiresAt, fullAccess, maxInflight, name, selectedModels, tokens5h, tokens7d]);

  const handleCreate = async () => {
    if (!payload.expires_at || new Date(payload.expires_at).getTime() <= Date.now()) {
      toast.error('Expiration date is required and must be in the future');
      return;
    }
    setSaving(true);
    try {
      const res = await apiRequest<AiKeySecretResponse>('/api/v1/ai/keys', {
        method: 'POST',
        body: payload,
      });
      toast.success('Issued new AI key — copy the plaintext secret now');
      window.dispatchEvent(new Event('velda:draft-changed'));
      navigate('/ai/keys', {
        state: {
          revealedSecret: {
            label: res.key.name || res.key.key_prefix,
            token: res.plaintext_key,
          },
        },
      });
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to issue AI key');
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="space-y-5 max-w-4xl">
      <div className="flex items-center justify-between gap-3">
        <div className="flex items-center gap-3">
          <Button size="sm" variant="ghost" onClick={() => navigate('/ai/keys')}>
            <ArrowLeft className="w-4 h-4" />
          </Button>
          <div>
            <h1 className="text-lg font-semibold text-[#24292E] dark:text-[#F0F2F5]">Issue New AI Key</h1>
            <p className="text-xs text-slate-500 dark:text-[#8E95A5]">
              Generates a 52-byte vda_... Bearer key keyed strictly by SHA-256 (single 64-byte cache line on Data Plane).
            </p>
          </div>
        </div>
        {canCreate && (
          <Button size="sm" variant="primary" onClick={() => void handleCreate()} disabled={saving}>
            <KeyRound className="w-3.5 h-3.5" /> {saving ? 'Issuing...' : 'Issue AI Key'}
          </Button>
        )}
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
        <Panel title="API Payload Preview" subtitle="Sent to POST /api/v1/ai/keys">
          <pre className="p-3 rounded-md bg-[#F8FAFC] dark:bg-[#0D0E12] border border-[#DCE1E7] dark:border-[#2C3235] text-xs mono overflow-x-auto">
            {JSON.stringify(payload, null, 2)}
          </pre>
        </Panel>
      ) : (
        <div className="space-y-5">
          <Panel
            title="Key Identity"
            subtitle="OpenAI-style lifecycle: no user slug, no toggle, no rotate — keys exist until revoked."
          >
            <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
              <Field label="Display Name (Optional)" hint="human label shown in Console only">
                <Input
                  disabled={!canCreate}
                  placeholder="Production Coding Agent"
                  value={name}
                  onChange={(e) => setName(e.target.value)}
                />
              </Field>
              <Field label="Expires At *" hint="required — permanent keys are disabled">
                <div className="space-y-1.5">
                  <Input
                    type="datetime-local"
                    disabled={!canCreate}
                    value={expiresAt}
                    onChange={(e) => setExpiresAt(e.target.value)}
                  />
                  <div className="flex flex-wrap gap-1.5">
                    {[
                      { label: '7d', days: 7 },
                      { label: '30d', days: 30 },
                      { label: '90d', days: 90 },
                      { label: '1y', days: 365 },
                    ].map((preset) => (
                      <button
                        key={preset.label}
                        type="button"
                        disabled={!canCreate}
                        onClick={() => setExpiresAt(defaultExpiryLocal(preset.days))}
                        className="px-2 py-0.5 rounded border border-[#DCE1E7] dark:border-[#2C3235] text-[11px] mono text-slate-600 dark:text-[#A7B0C0] hover:border-[var(--velda-accent)] hover:text-[var(--velda-accent)] cursor-pointer"
                      >
                        +{preset.label}
                      </button>
                    ))}
                  </div>
                </div>
              </Field>
            </div>
          </Panel>

          <Panel
            title="Model Access Scope (Fail-Closed)"
            subtitle="Select allowed Models from the AI Models catalog. Leave Full off and select none to block all models (403)."
            actions={
              <label className="inline-flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC] cursor-pointer">
                <Switch
                  checked={fullAccess}
                  disabled={!canCreate}
                  onChange={setFullAccess}
                  label="Full (All Models)"
                />
                <span>Full (All Models)</span>
              </label>
            }
          >
            {fullAccess ? (
              <div className="text-xs text-slate-600 dark:text-[#A7B0C0]">
                Key can invoke <Badge tone="purple">All Configured Models (*)</Badge> exposed on any AI Listener.
              </div>
            ) : loading ? (
              <div className="text-xs text-slate-500">Loading models...</div>
            ) : models.length === 0 ? (
              <div className="text-xs text-amber-600 dark:text-amber-400">
                No enabled AI Models found yet. Create a model under AI Gateway → Models first, or enable Full access.
              </div>
            ) : (
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
                {models.map((m) => {
                  const checked = selectedModels.includes(m.id);
                  return (
                    <button
                      key={m.id}
                      type="button"
                      disabled={!canCreate}
                      onClick={() => toggleModel(m.id)}
                      className={`flex items-center justify-between gap-2 rounded-md border px-3 py-2 text-left transition-colors cursor-pointer ${
                        checked
                          ? 'border-[var(--velda-accent)] bg-[var(--velda-accent)]/10 dark:bg-[var(--velda-accent-dark)]/20'
                          : 'border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#101217] hover:bg-slate-50 dark:hover:bg-[#171A21]'
                      }`}
                    >
                      <div className="min-w-0">
                        <div className="mono text-xs font-medium text-[#24292E] dark:text-[#F0F2F5] truncate">
                          {m.id}
                        </div>
                        <div className="mono text-[11px] text-slate-500 dark:text-[#8E95A5] truncate">
                          {m.model_name} → {m.llm_upstream_id}
                        </div>
                      </div>
                      <div
                        className={`w-4 h-4 rounded flex items-center justify-center shrink-0 border ${
                          checked
                            ? 'bg-[var(--velda-accent)] border-[var(--velda-accent)] text-white'
                            : 'border-slate-300 dark:border-[#3A4150]'
                        }`}
                      >
                        {checked && <Check className="w-3 h-3" />}
                      </div>
                    </button>
                  );
                })}
              </div>
            )}
          </Panel>

          <Panel
            title="Token Quotas & Concurrency"
            subtitle="0 in limit = Unlimited. Token quotas allow ~5% bounded in-flight overdraft and fail-closed if Quota ETP is unreachable."
          >
            <div className="grid grid-cols-1 md:grid-cols-3 gap-4">
              <Field label="5-Hour Token Limit" hint="0 = unlimited">
                <Input
                  type="number"
                  min={0}
                  className="mono"
                  disabled={!canCreate}
                  value={tokens5h}
                  onChange={(e) => setTokens5h(Number(e.target.value) || 0)}
                />
              </Field>
              <Field label="7-Day Token Limit" hint="0 = unlimited">
                <Input
                  type="number"
                  min={0}
                  className="mono"
                  disabled={!canCreate}
                  value={tokens7d}
                  onChange={(e) => setTokens7d(Number(e.target.value) || 0)}
                />
              </Field>
              <Field label="Max In-Flight Streams" hint="0 = unlimited">
                <Input
                  type="number"
                  min={0}
                  className="mono"
                  disabled={!canCreate}
                  value={maxInflight}
                  onChange={(e) => setMaxInflight(Number(e.target.value) || 0)}
                />
              </Field>
            </div>
          </Panel>
        </div>
      )}
    </div>
  );
}
