import { useCallback, useEffect, useState } from 'react';
import { useLocation, useNavigate } from 'react-router-dom';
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
import type { AiKey, AiKeySecretResponse, ListResponse } from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import {
  Badge,
  Button,
  ConfirmDialog,
  EmptyState,
  PageHeader,
  Panel,
} from '../../components/ui';

function formatLimit(n: number): string {
  if (!n || n <= 0) return 'Unlimited';
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(n % 1_000_000 === 0 ? 0 : 1)}M`;
  if (n >= 1_000) return `${(n / 1_000).toFixed(n % 1_000 === 0 ? 0 : 1)}K`;
  return String(n);
}

interface AiKeysLocationState {
  revealedSecret?: { id: string; token: string };
}

export function AiKeysPage() {
  const { can } = useAuth();
  const navigate = useNavigate();
  const location = useLocation();
  const canCreate = can('tokens:create');
  const canDelete = can('tokens:delete');

  const [items, setItems] = useState<AiKey[]>([]);
  const [loading, setLoading] = useState(true);
  const [deleteTarget, setDeleteTarget] = useState<AiKey | null>(null);
  const [rotateTarget, setRotateTarget] = useState<AiKey | null>(null);
  const [revealedSecret, setRevealedSecret] = useState<{ id: string; token: string } | null>(
    () => (location.state as AiKeysLocationState | null)?.revealedSecret ?? null,
  );
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    const state = location.state as AiKeysLocationState | null;
    if (state?.revealedSecret) {
      setRevealedSecret(state.revealedSecret);
      setCopied(false);
      navigate('/ai/keys', { replace: true, state: null });
    }
  }, [location.state, navigate]);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const kRes = await apiRequest<ListResponse<AiKey>>('/api/v1/ai/keys');
      setItems(kRes.items ?? []);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load AI keys');
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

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
      window.dispatchEvent(new Event('velda:draft-changed'));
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
              <Button size="sm" variant="primary" onClick={() => navigate('/ai/keys/new')}>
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
              <Button size="sm" variant="primary" onClick={() => navigate('/ai/keys/new')}>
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
                  <tr
                    key={k.id}
                    onClick={() => navigate(`/ai/keys/${encodeURIComponent(k.id)}`)}
                    className="hover:bg-slate-50/60 dark:hover:bg-[#191C22] cursor-pointer"
                  >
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
                    <td
                      className="py-2.5 pl-3 text-right"
                      onClick={(e) => e.stopPropagation()}
                    >
                      <div className="inline-flex items-center gap-1">
                        {canCreate && (
                          <>
                            <Button
                              size="sm"
                              variant="ghost"
                              onClick={() => navigate(`/ai/keys/${encodeURIComponent(k.id)}`)}
                              aria-label="Edit"
                            >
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
