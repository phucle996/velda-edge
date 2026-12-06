import { useEffect, useMemo, useState } from 'react';
import { toast } from 'sonner';
import { Plus, Pencil, Trash2 } from 'lucide-react';
import { apiRequest, formatRelativeTime } from '../../api/client';
import type { Listener, ListResponse } from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import {
  Badge,
  Button,
  ConfirmDialog,
  EmptyState,
  Input,
  PageHeader,
  Panel,
  Table,
  sortRows,
  type SortState,
} from '../../components/ui';
import { ListenerDrawer } from './ListenerDrawer';
import {
  createDefaultListenerForm,
  hydrateListenerForm,
  type buildListenerPayload,
  type ListenerFormState,
} from './schema';

export function ListenersPage() {
  const { can } = useAuth();
  const canWrite = can('listeners:write');
  const canCommit = can('changes:commit');
  const [items, setItems] = useState<Listener[]>([]);
  const [search, setSearch] = useState('');
  const [sort, setSort] = useState<SortState | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<Listener | null>(null);
  const [drawerOpen, setDrawerOpen] = useState(false);
  const [editing, setEditing] = useState<Listener | null>(null);
  const [form, setForm] = useState<ListenerFormState>(createDefaultListenerForm);
  const [commitMessage, setCommitMessage] = useState('');
  const [saving, setSaving] = useState(false);

  const load = async () => {
    try {
      const res = await apiRequest<ListResponse<Listener>>('/api/v1/listeners?limit=500');
      setItems(res.items);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load listeners');
    }
  };

  useEffect(() => {
    void load();
  }, []);

  const openCreate = () => {
    setEditing(null);
    setForm(createDefaultListenerForm());
    setCommitMessage('');
    setDrawerOpen(true);
  };

  const openEdit = (item: Listener) => {
    setEditing(item);
    setForm(hydrateListenerForm(item));
    setCommitMessage(`listeners: update ${item.id}`);
    setDrawerOpen(true);
  };

  const save = async (payload: ReturnType<typeof buildListenerPayload>) => {
    setSaving(true);
    try {
      const targetId = editing ? editing.id : payload.id || 'listener';
      if (editing) {
        await apiRequest(`/api/v1/listeners/${encodeURIComponent(editing.id)}`, {
          method: 'PUT',
          body: payload,
          etag: `"${editing.version}"`,
        });
      } else {
        await apiRequest('/api/v1/listeners', { method: 'POST', body: payload });
      }
      if (canCommit) {
        const msg = commitMessage.trim() || `listeners: ${editing ? 'update' : 'add'} ${targetId}`;
        await apiRequest('/api/v1/changes/commits', {
          method: 'POST',
          body: { message: msg, mode: 'merge', payload: { listeners: [payload] } },
        });
        toast.success(`Committed listener ${targetId} ("${msg}")`);
      } else {
        toast.success(`${editing ? 'Updated' : 'Created'} draft listener ${targetId}`);
      }
      setDrawerOpen(false);
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to commit listener');
    } finally {
      setSaving(false);
    }
  };

  const confirmRemove = async () => {
    if (!deleteTarget) return;
    try {
      await apiRequest(`/api/v1/listeners/${encodeURIComponent(deleteTarget.id)}`, {
        method: 'DELETE',
      });
      toast.success(`Deleted ${deleteTarget.id}`);
      setDeleteTarget(null);
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete listener');
    }
  };

  const rows = useMemo(() => {
    const q = search.trim().toLowerCase();
    const filtered = items.filter(
      (i) =>
        !q ||
        i.id.toLowerCase().includes(q) ||
        i.address.toLowerCase().includes(q) ||
        i.application_protocol.toLowerCase().includes(q),
    );
    return sortRows(filtered, sort, {
      id: (i) => i.id,
      address: (i) => i.address,
      protocol: (i) => `${i.transport_protocol}/${i.application_protocol}`,
      sampling: (i) => (i.application_protocol === 'raw' ? -1 : (i.telemetry_sampling?.rate ?? -1)),
      streaming: (i) => (i.streaming?.length ? i.streaming.join(',') : ''),
      tls: (i) => i.tls_enabled,
      status: (i) => i.enabled,
      updated: (i) => Date.parse(i.updated_at),
    });
  }, [items, search, sort]);

  return (
    <div className="space-y-4">
      <PageHeader
        title="Listeners"
        subtitle="Explicit ingress protocol bindings with mandatory full-transparency protocol configuration."
        badge={<Badge tone="neutral">{items.length} total</Badge>}
        actions={
          canWrite && (
            <Button variant="primary" onClick={openCreate}>
              <Plus className="w-3.5 h-3.5" /> New Listener
            </Button>
          )
        }
      />

      <Panel
        title="Ingress Listeners"
        actions={
          <Input
            className="w-56"
            placeholder="Filter by ID, address, protocol…"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
        }
      >
        {rows.length === 0 ? (
          <EmptyState
            title="No listeners configured"
            description="Create a listener to bind edge ingress ports with explicit protocol settings."
          />
        ) : (
          <Table
            sort={sort}
            onSort={setSort}
            headers={[
              { label: 'ID', sortKey: 'id' },
              { label: 'Address', sortKey: 'address' },
              { label: 'Transport / App', sortKey: 'protocol' },
              { label: 'Sampling', sortKey: 'sampling' },
              { label: 'Streaming', sortKey: 'streaming' },
              { label: 'TLS', sortKey: 'tls' },
              { label: 'Status', sortKey: 'status' },
              { label: 'Updated', sortKey: 'updated' },
              'Actions',
            ]}
          >
            {rows.map((item) => (
              <tr key={item.id} className="hover:bg-slate-50 dark:hover:bg-[#22252B]/60">
                <td className="py-2.5 px-3 mono font-medium text-slate-900 dark:text-[#f0f2f5]">
                  {item.id}
                </td>
                <td className="py-2.5 px-3 mono">{item.address}</td>
                <td className="py-2.5 px-3 space-x-1">
                  <Badge tone="neutral">{item.transport_protocol.toUpperCase()}</Badge>
                  <Badge tone="blue">{item.application_protocol}</Badge>
                </td>
                <td className="py-2.5 px-3 mono text-[12px]">
                  {item.application_protocol === 'raw'
                    ? '—'
                    : item.telemetry_sampling
                      ? `${Math.round(item.telemetry_sampling.rate * 100)}%`
                      : 'unset'}
                </td>
                <td className="py-2.5 px-3">
                  {item.streaming?.length ? (
                    <div className="flex gap-1">
                      {item.streaming.map((s) => (
                        <Badge key={s} tone="purple">
                          {s}
                        </Badge>
                      ))}
                    </div>
                  ) : (
                    <span className="text-slate-400">buffered</span>
                  )}
                </td>
                <td className="py-2.5 px-3">
                  <Badge tone={item.tls_enabled ? 'green' : 'neutral'}>
                    {item.tls_enabled ? 'TLS' : 'plain'}
                  </Badge>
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

      <ListenerDrawer
        open={drawerOpen}
        editing={editing}
        form={form}
        saving={saving}
        canCommit={canCommit}
        commitMessage={commitMessage}
        onCommitMessageChange={setCommitMessage}
        onChange={(patch) => setForm((prev) => ({ ...prev, ...patch }))}
        onClose={() => setDrawerOpen(false)}
        onSave={(payload) => void save(payload)}
      />

      <ConfirmDialog
        open={Boolean(deleteTarget)}
        title="Delete Draft Listener?"
        message={`Delete listener "${deleteTarget?.id}" (${deleteTarget?.address}) from the Working Draft?`}
        confirmLabel="Delete Listener"
        onCancel={() => setDeleteTarget(null)}
        onConfirm={() => void confirmRemove()}
      />
    </div>
  );
}
