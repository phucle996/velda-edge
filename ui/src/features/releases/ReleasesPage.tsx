import { useEffect, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import { Eye, RotateCcw, RefreshCw, History, FileCode2, Layers } from 'lucide-react';
import { apiRequest, formatRelativeTime, shortHash } from '../../api/client';
import type { ListResponse, Release } from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import {
  Badge,
  Button,
  ConfirmDialog,
  Drawer,
  EmptyState,
  PageHeader,
  Panel,
  TabBar,
  Table,
  sortRows,
  type SortState,
} from '../../components/ui';

type InspectTab = 'domains' | 'manifest';

export function ReleasesPage() {
  const { can } = useAuth();
  const { t } = useTranslation();
  const [items, setItems] = useState<Release[]>([]);
  const [sort, setSort] = useState<SortState | null>(null);
  const [selected, setSelected] = useState<Release | null>(null);
  const [inspectTab, setInspectTab] = useState<InspectTab>('domains');
  const [rollbackTarget, setRollbackTarget] = useState<Release | null>(null);
  const [rollingBack, setRollingBack] = useState(false);

  const load = async () => {
    try {
      const res = await apiRequest<ListResponse<Release>>('/api/v1/releases?limit=100');
      setItems(res.items ?? []);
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
      setInspectTab('domains');
      setSelected(full);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load release detail');
    }
  };

  const confirmRollback = async () => {
    if (!rollbackTarget) return;
    setRollingBack(true);
    try {
      const created = await apiRequest<Release>(`/api/v1/releases/${rollbackTarget.revision}/rollback`, {
        method: 'POST',
      });
      toast.success(`Published rollback to rev #${rollbackTarget.revision} as new Release rev #${created.revision}`);
      setRollbackTarget(null);
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Rollback failed');
    } finally {
      setRollingBack(false);
    }
  };

  const sorted = useMemo(
    () =>
      sortRows(items, sort, {
        revision: (r) => r.revision,
        hash: (r) => r.config_hash,
        summary: (r) => r.summary,
        pr: (r) => r.source_pr_id ?? '',
        by: (r) => r.created_by,
        created: (r) => Date.parse(r.created_at),
      }),
    [items, sort],
  );

  return (
    <div className="space-y-4">
      <PageHeader
        title={t('pages.releases.title')}
        subtitle={t('pages.releases.subtitle')}
        actions={
          <Button onClick={() => void load()}>
            <RefreshCw className="w-3.5 h-3.5" /> {t('common.refresh')}
          </Button>
        }
      />

      <Panel title="Release History">
        {items.length === 0 ? (
          <EmptyState
            icon={<History className="h-5 w-5" />}
            title="No releases published yet"
            description="Approve and merge a Change Request PR to publish revision #1."
          />
        ) : (
          <Table
            sort={sort}
            onSort={setSort}
            headers={[
              { label: 'Revision', sortKey: 'revision' },
              { label: 'Config Hash', sortKey: 'hash' },
              { label: 'Summary', sortKey: 'summary' },
              { label: 'Source PR', sortKey: 'pr' },
              { label: 'By', sortKey: 'by' },
              { label: 'Created', sortKey: 'created' },
              'Actions',
            ]}
          >
            {sorted.map((r) => (
              <tr key={r.revision} className="hover:bg-slate-50 dark:hover:bg-[#22252B]/60">
                <td className="py-2 px-2 align-middle mono font-medium whitespace-nowrap">
                  #{r.revision}{' '}
                  {r.is_active && (
                    <Badge tone="emerald" className="ml-1">
                      ACTIVE
                    </Badge>
                  )}
                </td>
                <td className="py-2 px-2 align-middle mono text-[11.5px] whitespace-nowrap" title={r.config_hash}>
                  {shortHash(r.config_hash, 10)}
                </td>
                <td className="py-2 px-2 align-middle max-w-[200px] truncate" title={r.summary}>
                  {r.summary}
                </td>
                <td className="py-2 px-2 align-middle mono text-[11.5px] whitespace-nowrap" title={r.source_pr_id ?? undefined}>
                  {r.source_pr_id ? `${r.source_pr_id.slice(0, 8)}…` : '—'}
                </td>
                <td className="py-2 px-2 align-middle mono text-[11.5px] whitespace-nowrap">
                  {r.created_by}
                </td>
                <td className="py-2 px-2 align-middle text-[11.5px] text-slate-500 dark:text-[#8E95A5] whitespace-nowrap">
                  {formatRelativeTime(r.created_at)}
                </td>
                <td className="py-2 px-2 align-middle whitespace-nowrap">
                  <div className="flex items-center gap-1">
                    <Button size="sm" onClick={() => void inspect(r.revision)}>
                      <Eye className="w-3 h-3" /> Inspect
                    </Button>
                    {!r.is_active && can('releases:rollback') && (
                      <Button size="sm" variant="amber" onClick={() => setRollbackTarget(r)}>
                        <RotateCcw className="w-3 h-3" /> Rollback
                      </Button>
                    )}
                  </div>
                </td>
              </tr>
            ))}
          </Table>
        )}
      </Panel>

      <Drawer
        open={Boolean(selected)}
        title={selected ? `Release Revision #${selected.revision}` : ''}
        subtitle={selected ? `SHA-256: ${selected.config_hash}` : undefined}
        onClose={() => setSelected(null)}
        width="max-w-4xl"
      >
        {selected && (
          <div className="space-y-3">
            <TabBar<InspectTab>
              active={inspectTab}
              onChange={setInspectTab}
              tabs={[
                { key: 'domains', label: 'Compiled Domains', icon: Layers },
                { key: 'manifest', label: 'Manifest', icon: FileCode2 },
              ]}
            />
            <pre className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#0D0E12] p-3 text-[11.5px] mono overflow-x-auto max-h-[68vh]">
              {JSON.stringify(
                inspectTab === 'domains' ? selected.domains_json : selected.manifest_json,
                null,
                2,
              )}
            </pre>
          </div>
        )}
      </Drawer>

      <ConfirmDialog
        open={Boolean(rollbackTarget)}
        title={`Rollback to Revision #${rollbackTarget?.revision}?`}
        message="This publishes a NEW monotonically increasing revision with the domain configuration of the target release so velda-sync anti-rollback accepts it cleanly."
        confirmLabel="Publish Rollback"
        danger={false}
        busy={rollingBack}
        onCancel={() => setRollbackTarget(null)}
        onConfirm={() => void confirmRollback()}
      />
    </div>
  );
}
