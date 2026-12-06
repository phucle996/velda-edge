import { useEffect, useState } from 'react';
import { toast } from 'sonner';
import { Eye, RotateCcw, RefreshCw } from 'lucide-react';
import { apiRequest, formatRelativeTime, shortHash } from '../../api/client';
import type { ListResponse, Release } from '../../api/types';
import { useAuth } from '../auth/AuthContext';
import { Badge, Button, EmptyState, Modal, PageHeader, Panel, Table } from '../../components/ui';

export function ReleasesPage() {
  const { can } = useAuth();
  const [items, setItems] = useState<Release[]>([]);
  const [selected, setSelected] = useState<Release | null>(null);

  const load = async () => {
    try {
      const res = await apiRequest<ListResponse<Release>>('/api/v1/releases?limit=100');
      setItems(res.items);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load releases');
    }
  };

  useEffect(() => {
    void load();
  }, []);

  const inspect = async (rev: number) => {
    try {
      const full = await apiRequest<Release>(`/api/v1/releases/${rev}`);
      setSelected(full);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load release detail');
    }
  };

  const rollback = async (rev: number) => {
    if (
      !confirm(
        `Rollback to revision #${rev}? This creates a NEW monotonically increasing revision so velda-sync anti-rollback accepts it cleanly.`
      )
    )
      return;
    try {
      const created = await apiRequest<Release>(`/api/v1/releases/${rev}/rollback`, { method: 'POST' });
      toast.success(`Published rollback as Release rev #${created.revision}`);
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Rollback failed');
    }
  };

  return (
    <div className="space-y-4">
      <PageHeader
        title="Releases & Rollback"
        subtitle="Immutable compiled snapshots served over the dedicated stateless Sync port (pre-compressed zstd/gzip)"
        actions={
          <Button onClick={() => void load()}>
            <RefreshCw className="w-3.5 h-3.5" /> Refresh
          </Button>
        }
      />

      <Panel>
        {items.length === 0 ? (
          <EmptyState title="No releases published yet" description="Approve and merge a Change Request PR to create revision #1." />
        ) : (
          <Table headers={['Revision', 'Config Hash', 'Summary', 'Source PR', 'By', 'Created', 'Actions']}>
            {items.map((r) => (
              <tr key={r.revision} className="hover:bg-slate-50 dark:hover:bg-gf-elevated/60">
                <td className="py-2.5 px-3 mono font-medium">
                  #{r.revision}{' '}
                  {r.is_active && (
                    <Badge tone="green" className="ml-1">
                      ACTIVE
                    </Badge>
                  )}
                </td>
                <td className="py-2.5 px-3 mono text-[12px]">{shortHash(r.config_hash, 18)}</td>
                <td className="py-2.5 px-3">{r.summary}</td>
                <td className="py-2.5 px-3 mono text-[12px]">{r.source_pr_id ?? '—'}</td>
                <td className="py-2.5 px-3 mono text-[12px]">{r.created_by}</td>
                <td className="py-2.5 px-3 text-slate-500 dark:text-[#8e95a5]">
                  {formatRelativeTime(r.created_at)}
                </td>
                <td className="py-2.5 px-3 flex items-center gap-1.5">
                  <Button size="sm" onClick={() => void inspect(r.revision)}>
                    <Eye className="w-3 h-3" /> Inspect
                  </Button>
                  {!r.is_active && can('release:rollback') && (
                    <Button size="sm" variant="amber" onClick={() => void rollback(r.revision)}>
                      <RotateCcw className="w-3 h-3" /> Rollback
                    </Button>
                  )}
                </td>
              </tr>
            ))}
          </Table>
        )}
      </Panel>

      <Modal
        open={Boolean(selected)}
        title={selected ? `Release Revision #${selected.revision}` : ''}
        subtitle={selected ? `SHA-256: ${selected.config_hash}` : undefined}
        onClose={() => setSelected(null)}
        width="max-w-4xl"
      >
        {selected && (
          <pre className="rounded border border-slate-200 dark:border-gf-border bg-slate-50 dark:bg-[#0d0e12] p-3 text-[11.5px] mono overflow-x-auto max-h-[65vh]">
            {JSON.stringify({ manifest: selected.manifest_json, domains: selected.domains_json }, null, 2)}
          </pre>
        )}
      </Modal>
    </div>
  );
}
