import { useEffect, useMemo, useState } from 'react';
import { toast } from 'sonner';
import { GitCommitHorizontal, Plus, Pencil, Trash2 } from 'lucide-react';
import { apiRequest, formatRelativeTime } from '../../api/client';
import type { ListResponse, Plugin, PluginCatalogEntry } from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import { JsonEditor } from '../../components/JsonEditor';
import {
  Badge,
  Button,
  ConfirmDialog,
  EmptyState,
  Field,
  Input,
  Modal,
  PageHeader,
  Panel,
  Select,
  TabBar,
  Table,
  sortRows,
  type SortState,
} from '../../components/ui';

const PHASES = ['all', 'pre_route', 'pre_upstream', 'post_response', 'background'] as const;

export function PluginsPage() {
  const { can } = useAuth();
  const canWrite = can('plugins:write');
  const canCommit = can('changes:commit');
  const [items, setItems] = useState<Plugin[]>([]);
  const [search, setSearch] = useState('');
  const [sort, setSort] = useState<SortState | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<Plugin | null>(null);
  const [catalog, setCatalog] = useState<PluginCatalogEntry[]>([]);
  const [phaseFilter, setPhaseFilter] = useState<(typeof PHASES)[number]>('all');

  const [modalOpen, setModalOpen] = useState(false);
  const [editing, setEditing] = useState<Plugin | null>(null);
  const [commitMessage, setCommitMessage] = useState('');
  const [saving, setSaving] = useState(false);
  const [id, setId] = useState('');
  const [kind, setKind] = useState('');
  const [configJson, setConfigJson] = useState('{}');
  const [enabled, setEnabled] = useState(true);

  const load = async () => {
    try {
      const [pRes, cRes] = await Promise.all([
        apiRequest<ListResponse<Plugin>>('/api/v1/plugins?limit=500'),
        apiRequest<{ items: PluginCatalogEntry[] }>('/api/v1/plugins/catalog'),
      ]);
      setItems(pRes.items);
      setCatalog(cRes.items);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load plugins');
    }
  };

  useEffect(() => {
    void load();
  }, []);

  const openCreate = () => {
    const first = catalog[0];
    setEditing(null);
    setId('');
    setKind(first?.kind ?? 'rate_limit');
    setConfigJson(JSON.stringify(first?.default_config ?? {}, null, 2));
    setEnabled(true);
    setModalOpen(true);
  };

  const openEdit = (item: Plugin) => {
    setEditing(item);
    setId(item.id);
    setKind(item.kind);
    setConfigJson(JSON.stringify(item.config ?? {}, null, 2));
    setEnabled(item.enabled);
    setModalOpen(true);
  };

  const onSelectKind = (nextKind: string) => {
    setKind(nextKind);
    if (!editing) {
      const entry = catalog.find((c) => c.kind === nextKind);
      if (entry) {
        setConfigJson(JSON.stringify(entry.default_config, null, 2));
      }
    }
  };

  const save = async () => {
    try {
      const body = {
        id: id.trim(),
        kind,
        config: JSON.parse(configJson || '{}'),
        enabled,
      };
      setSaving(true);
      const targetId = editing ? editing.id : body.id;
      if (editing) {
        await apiRequest(`/api/v1/plugins/${encodeURIComponent(editing.id)}`, {
          method: 'PUT',
          body,
          etag: `"${editing.version}"`,
        });
      } else {
        await apiRequest('/api/v1/plugins', { method: 'POST', body });
      }
      if (canCommit) {
        const msg = commitMessage.trim() || `plugins: ${editing ? 'update' : 'add'} ${targetId}`;
        await apiRequest('/api/v1/changes/commits', {
          method: 'POST',
          body: { message: msg, mode: 'merge', payload: { plugins: [body] } },
        });
        toast.success(`Committed plugin ${targetId} ("${msg}")`);
      } else {
        toast.success(`${editing ? 'Updated' : 'Created'} draft plugin ${targetId}`);
      }
      setModalOpen(false);
      setCommitMessage('');
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to commit plugin');
    } finally {
      setSaving(false);
    }
  };

  const confirmRemove = async () => {
    if (!deleteTarget) return;
    try {
      await apiRequest(`/api/v1/plugins/${encodeURIComponent(deleteTarget.id)}`, { method: 'DELETE' });
      toast.success(`Deleted ${deleteTarget.id}`);
      setDeleteTarget(null);
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete plugin');
    }
  };

  const visible = useMemo(() => {
    const q = search.trim().toLowerCase();
    const list = (phaseFilter === 'all' ? items : items.filter((i) => i.phase === phaseFilter)).filter(
      (i) => !q || i.id.toLowerCase().includes(q) || i.kind.toLowerCase().includes(q),
    );
    return sortRows(list, sort, {
      id: (i) => i.id,
      kind: (i) => i.kind,
      phase: (i) => i.phase,
      status: (i) => i.enabled,
      updated: (i) => Date.parse(i.updated_at),
    });
  }, [items, phaseFilter, search, sort]);
  const selectedMeta = catalog.find((c) => c.kind === kind);

  const phaseTone = (phase: string) =>
    phase === 'pre_route'
      ? 'blue'
      : phase === 'pre_upstream'
        ? 'amber'
        : phase === 'post_response'
          ? 'green'
          : 'purple';

  return (
    <div className="space-y-4">
      <PageHeader
        title="Plugins"
        subtitle="32 built-in Velda Edge plugins across pre_route, pre_upstream, post_response, and background phases"
        badge={<Badge tone="neutral">{items.length} configured</Badge>}
        actions={
          canWrite && (
            <Button variant="primary" onClick={openCreate}>
              <Plus className="w-3.5 h-3.5" /> New Plugin
            </Button>
          )
        }
      />

      <TabBar<(typeof PHASES)[number]>
        active={phaseFilter}
        onChange={setPhaseFilter}
        tabs={PHASES.map((p) => ({
          key: p,
          label: p === 'all' ? 'All Phases' : p,
          count: p === 'all' ? items.length : items.filter((i) => i.phase === p).length,
        }))}
      />

      <Panel
        title="Plugin Instances"
        actions={
          <Input
            className="w-56"
            placeholder="Filter by ID or kind…"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
        }
      >
        {visible.length === 0 ? (
          <EmptyState title="No plugins in this phase" description="Create a plugin instance from the Velda catalog." />
        ) : (
          <Table
            sort={sort}
            onSort={setSort}
            headers={[
              { label: 'ID', sortKey: 'id' },
              { label: 'Kind', sortKey: 'kind' },
              { label: 'Phase', sortKey: 'phase' },
              { label: 'Status', sortKey: 'status' },
              { label: 'Updated', sortKey: 'updated' },
              'Actions',
            ]}
          >
            {visible.map((item) => (
              <tr key={item.id} className="hover:bg-slate-50 dark:hover:bg-gf-elevated/60">
                <td className="py-2.5 px-3 mono font-medium text-slate-900 dark:text-[#f0f2f5]">{item.id}</td>
                <td className="py-2.5 px-3 mono">{item.kind}</td>
                <td className="py-2.5 px-3">
                  <Badge tone={phaseTone(item.phase)}>{item.phase}</Badge>
                </td>
                <td className="py-2.5 px-3">
                  <Badge tone={item.enabled ? 'green' : 'red'}>
                    {item.enabled ? 'enabled' : 'disabled'}
                  </Badge>
                </td>
                <td className="py-2.5 px-3 text-slate-500 dark:text-[#8e95a5]">
                  {formatRelativeTime(item.updated_at)}
                </td>
                <td className="py-2.5 px-3 flex items-center gap-1.5">
                  {canWrite && (
                    <>
                      <Button size="sm" onClick={() => openEdit(item)}>
                        <Pencil className="w-3 h-3" />
                      </Button>
                      <Button size="sm" variant="danger" onClick={() => setDeleteTarget(item)}>
                        <Trash2 className="w-3 h-3" />
                      </Button>
                    </>
                  )}
                </td>
              </tr>
            ))}
          </Table>
        )}
      </Panel>

      <Modal
        open={modalOpen}
        title={editing ? `Edit Plugin: ${editing.id}` : 'New Plugin'}
        subtitle={selectedMeta ? `[${selectedMeta.phase}] ${selectedMeta.description}` : undefined}
        onClose={() => setModalOpen(false)}
        width="max-w-2xl"
      >
        <div className="space-y-3.5">
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <Field label="Plugin ID">
              <Input
                value={id}
                onChange={(e) => setId(e.target.value)}
                disabled={Boolean(editing)}
                placeholder="api-rate-limit"
              />
            </Field>
            <Field label="Plugin Kind">
              <Select value={kind} onChange={(e) => onSelectKind(e.target.value)}>
                {(['pre_route', 'pre_upstream', 'post_response', 'background'] as const).map((ph) => (
                  <optgroup key={ph} label={ph}>
                    {catalog
                      .filter((c) => c.phase === ph)
                      .map((c) => (
                        <option key={c.kind} value={c.kind}>
                          {c.kind} — {c.category}
                        </option>
                      ))}
                  </optgroup>
                ))}
              </Select>
            </Field>
          </div>

          <JsonEditor label="Plugin Config (JSON)" value={configJson} onChange={setConfigJson} rows={12} />

          <label className="flex items-center gap-2 text-[12px]">
            <input type="checkbox" checked={enabled} onChange={(e) => setEnabled(e.target.checked)} />
            <span>Enabled</span>
          </label>

          {canCommit && (
            <Field label="Commit Message" hint="optional — auto-generated if left blank">
              <Input
                value={commitMessage}
                onChange={(e) => setCommitMessage(e.target.value)}
                placeholder={`plugins: ${editing ? 'update' : 'add'} ${id.trim() || 'api-rate-limit'}`}
              />
            </Field>
          )}

          <div className="flex justify-end gap-2 pt-2">
            <Button onClick={() => setModalOpen(false)} disabled={saving}>
              Cancel
            </Button>
            <Button variant="primary" onClick={() => void save()} disabled={saving}>
              <GitCommitHorizontal className="w-3.5 h-3.5" />
              {saving ? 'Committing…' : 'Commit'}
            </Button>
          </div>
        </div>
      </Modal>

      <ConfirmDialog
        open={Boolean(deleteTarget)}
        title="Delete Draft Plugin?"
        message={`Delete plugin "${deleteTarget?.id}" (${deleteTarget?.kind}) from the Working Draft?`}
        confirmLabel="Delete Plugin"
        onCancel={() => setDeleteTarget(null)}
        onConfirm={() => void confirmRemove()}
      />
    </div>
  );
}
