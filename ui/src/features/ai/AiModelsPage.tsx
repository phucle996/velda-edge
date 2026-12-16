import { useCallback, useEffect, useState } from 'react';
import { useNavigate } from 'react-router-dom';
import { toast } from 'sonner';
import {
  Database,
  Layers,
  Pencil,
  Plus,
  RefreshCw,
  ShieldCheck,
  Trash2,
} from 'lucide-react';
import { apiRequest } from '../../api/client';
import type { AiModel, ListResponse } from '../../api/types';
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
  if (!n || n <= 0) return '∞';
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(n % 1_000_000 === 0 ? 0 : 1)}M`;
  if (n >= 1_000) return `${(n / 1_000).toFixed(n % 1_000 === 0 ? 0 : 1)}K`;
  return String(n);
}

export function AiModelsPage() {
  const { can } = useAuth();
  const navigate = useNavigate();
  const canWrite = can('upstreams:write');

  const [items, setItems] = useState<AiModel[]>([]);
  const [loading, setLoading] = useState(true);
  const [deleteTarget, setDeleteTarget] = useState<AiModel | null>(null);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const res = await apiRequest<ListResponse<AiModel>>('/api/v1/ai/models');
      setItems(res.items ?? []);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load AI models');
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const handleDelete = async () => {
    if (!deleteTarget) return;
    try {
      await apiRequest(`/api/v1/ai/models/${encodeURIComponent(deleteTarget.id)}`, {
        method: 'DELETE',
      });
      toast.success(`Deleted AI model "${deleteTarget.id}"`);
      setDeleteTarget(null);
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete AI model');
    }
  };

  return (
    <div className="space-y-5">
      <PageHeader
        title="AI Models"
        subtitle="First-class model identities binding an exact OpenAI wire model_name 1:1 to an LLM Upstream with per-model Guardrail, Prompt Cache, and global quota caps."
        actions={
          <div className="flex items-center gap-2">
            <Button size="sm" variant="secondary" onClick={() => void load()} disabled={loading}>
              <RefreshCw className={`w-3.5 h-3.5 ${loading ? 'animate-spin' : ''}`} /> Refresh
            </Button>
            {canWrite && (
              <Button size="sm" variant="primary" onClick={() => navigate('/ai/models/new')}>
                <Plus className="w-3.5 h-3.5" /> New Model
              </Button>
            )}
          </div>
        }
      />

      {!loading && items.length === 0 ? (
        <EmptyState
          icon={<Layers className="w-5 h-5" />}
          title="No AI models configured"
          description="Define a model pointing 1:1 to an LLM Upstream with optional per-model Guardrail and global 5h/7d quota cap, then expose it on an AI Listener."
          action={
            canWrite ? (
              <Button size="sm" variant="primary" onClick={() => navigate('/ai/models/new')}>
                <Plus className="w-3.5 h-3.5" /> Create Model
              </Button>
            ) : undefined
          }
        />
      ) : (
        <Panel title="Configured AI Models" subtitle={`${items.length} visible under your hierarchy (max 64 active)`}>
          <div className="overflow-x-auto">
            <table className="w-full text-left text-xs">
              <thead>
                <tr className="border-b border-[#DCE1E7] dark:border-[#2C3235] text-slate-500 dark:text-[#8E95A5]">
                  <th className="py-2 pr-3 font-medium">Model ID / Wire Name</th>
                  <th className="py-2 px-3 font-medium">LLM Upstream</th>
                  <th className="py-2 px-3 font-medium">Guardrail</th>
                  <th className="py-2 px-3 font-medium">Prompt Cache</th>
                  <th className="py-2 px-3 font-medium">Global Cap (5h / 7d / In-Flight)</th>
                  <th className="py-2 px-3 font-medium">Status</th>
                  <th className="py-2 pl-3 text-right font-medium">Actions</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-slate-100 dark:divide-[#242830]">
                {items.map((m) => (
                  <tr
                    key={m.id}
                    onClick={() => navigate(`/ai/models/${encodeURIComponent(m.id)}`)}
                    className="hover:bg-slate-50/60 dark:hover:bg-[#191C22] cursor-pointer"
                  >
                    <td className="py-2.5 pr-3">
                      <div className="mono font-medium text-[#24292E] dark:text-[#F0F2F5]">{m.id}</div>
                      <div className="mono text-[11px] text-slate-500 dark:text-[#8E95A5]">{m.model_name}</div>
                    </td>
                    <td className="py-2.5 px-3">
                      <Badge tone="blue" className="mono">
                        {m.llm_upstream_id}
                      </Badge>
                    </td>
                    <td className="py-2.5 px-3">
                      {m.guardrail?.enabled ? (
                        <Badge tone="purple">
                          <ShieldCheck className="w-3 h-3" /> {m.guardrail.action ?? 'block'}
                        </Badge>
                      ) : (
                        <span className="text-slate-400">Off</span>
                      )}
                    </td>
                    <td className="py-2.5 px-3">
                      {m.cache?.enabled ? (
                        <Badge tone="blue">
                          <Database className="w-3 h-3" />{' '}
                          {m.cache.semantic_enabled ? 'Exact + Semantic' : 'Exact'}
                        </Badge>
                      ) : (
                        <span className="text-slate-400">Off</span>
                      )}
                    </td>
                    <td className="py-2.5 px-3 mono text-[11px] text-slate-600 dark:text-[#CCCCDC]">
                      {formatLimit(m.tokens_5h_limit)} / {formatLimit(m.tokens_7d_limit)} / {m.max_inflight || '∞'}
                    </td>
                    <td className="py-2.5 px-3">
                      <Badge tone={m.enabled ? 'green' : 'red'}>{m.enabled ? 'enabled' : 'disabled'}</Badge>
                    </td>
                    <td
                      className="py-2.5 pl-3 text-right"
                      onClick={(e) => e.stopPropagation()}
                    >
                      <div className="inline-flex items-center gap-1">
                        {canWrite && (
                          <>
                            <Button
                              size="sm"
                              variant="ghost"
                              onClick={() => navigate(`/ai/models/${encodeURIComponent(m.id)}`)}
                              aria-label="Edit"
                            >
                              <Pencil className="w-3.5 h-3.5" />
                            </Button>
                            <Button
                              size="sm"
                              variant="ghost"
                              onClick={() => setDeleteTarget(m)}
                              aria-label="Delete"
                            >
                              <Trash2 className="w-3.5 h-3.5 text-red-500" />
                            </Button>
                          </>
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
        open={Boolean(deleteTarget)}
        title={`Delete AI Model "${deleteTarget?.id ?? ''}"?`}
        message="Remove this model from any AI Listeners before deleting."
        confirmLabel="Delete"
        danger
        onCancel={() => setDeleteTarget(null)}
        onConfirm={() => void handleDelete()}
      />
    </div>
  );
}
