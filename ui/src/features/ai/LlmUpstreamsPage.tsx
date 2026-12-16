import { useCallback, useEffect, useState } from 'react';
import { useNavigate } from 'react-router-dom';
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
import type { ListResponse, LlmUpstream } from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import {
  Badge,
  Button,
  ConfirmDialog,
  EmptyState,
  PageHeader,
  Panel,
} from '../../components/ui';

export function LlmUpstreamsPage() {
  const { can } = useAuth();
  const navigate = useNavigate();
  const canWrite = can('upstreams:write');

  const [items, setItems] = useState<LlmUpstream[]>([]);
  const [loading, setLoading] = useState(true);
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

  const handleDelete = async () => {
    if (!deleteTarget) return;
    try {
      await apiRequest(`/api/v1/ai/upstreams/${encodeURIComponent(deleteTarget.id)}`, {
        method: 'DELETE',
      });
      toast.success(`Deleted LLM upstream "${deleteTarget.id}"`);
      setDeleteTarget(null);
      window.dispatchEvent(new Event('velda:draft-changed'));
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
            {canWrite && (
              <Button size="sm" variant="primary" onClick={() => navigate('/ai/upstreams/new')}>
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
            canWrite ? (
              <Button size="sm" variant="primary" onClick={() => navigate('/ai/upstreams/new')}>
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
                  <tr
                    key={u.id}
                    onClick={() => navigate(`/ai/upstreams/${encodeURIComponent(u.id)}`)}
                    className="hover:bg-slate-50/60 dark:hover:bg-[#191C22] cursor-pointer"
                  >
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
                              onClick={() => navigate(`/ai/upstreams/${encodeURIComponent(u.id)}`)}
                              aria-label="Edit"
                            >
                              <Pencil className="w-3.5 h-3.5" />
                            </Button>
                            <Button
                              size="sm"
                              variant="ghost"
                              onClick={() => setDeleteTarget(u)}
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
