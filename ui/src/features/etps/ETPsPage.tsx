import { useEffect, useMemo, useState } from 'react';
import { toast } from 'sonner';
import { Plus, Pencil, Trash2 } from 'lucide-react';
import { apiRequest, formatRelativeTime } from '../../api/client';
import type { ETP, ETPCatalogEntry, ListResponse } from '../../api/types';
import { useAuth } from '../auth/AuthContext';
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
  Table,
  sortRows,
  type SortState,
} from '../../components/ui';

export function ETPsPage() {
  const { can } = useAuth();
  const canWrite = can('config:write');
  const [items, setItems] = useState<ETP[]>([]);
  const [search, setSearch] = useState('');
  const [sort, setSort] = useState<SortState | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<ETP | null>(null);
  const [catalog, setCatalog] = useState<ETPCatalogEntry[]>([]);

  const [modalOpen, setModalOpen] = useState(false);
  const [editing, setEditing] = useState<ETP | null>(null);
  const [id, setId] = useState('');
  const [kind, setKind] = useState('redis');
  const [security, setSecurity] = useState<'plain' | 'tls' | 'mtls'>('plain');
  const [poolJson, setPoolJson] = useState('{\n  "max_connections": 16\n}');
  const [tlsJson, setTlsJson] = useState('');
  const [settingsJson, setSettingsJson] = useState('{}');
  const [enabled, setEnabled] = useState(true);

  const load = async () => {
    try {
      const [eRes, cRes] = await Promise.all([
        apiRequest<ListResponse<ETP>>('/api/v1/etps?limit=500'),
        apiRequest<{ items: ETPCatalogEntry[] }>('/api/v1/etps/catalog'),
      ]);
      setItems(eRes.items);
      setCatalog(cRes.items);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load ETPs');
    }
  };

  useEffect(() => {
    void load();
  }, []);

  const openCreate = () => {
    const first = catalog[0];
    setEditing(null);
    setId('');
    setKind(first?.kind ?? 'redis');
    setSecurity('plain');
    setPoolJson('{\n  "max_connections": 16\n}');
    setTlsJson('');
    setSettingsJson(JSON.stringify(first?.default_settings ?? {}, null, 2));
    setEnabled(true);
    setModalOpen(true);
  };

  const openEdit = (item: ETP) => {
    setEditing(item);
    setId(item.id);
    setKind(item.kind);
    setSecurity(item.security);
    setPoolJson(JSON.stringify(item.pool ?? {}, null, 2));
    setTlsJson(item.tls ? JSON.stringify(item.tls, null, 2) : '');
    setSettingsJson(JSON.stringify(item.settings ?? {}, null, 2));
    setEnabled(item.enabled);
    setModalOpen(true);
  };

  const onSelectKind = (nextKind: string) => {
    setKind(nextKind);
    if (!editing) {
      const entry = catalog.find((c) => c.kind === nextKind);
      if (entry) setSettingsJson(JSON.stringify(entry.default_settings, null, 2));
    }
  };

  const save = async () => {
    try {
      const body = {
        id: id.trim(),
        kind,
        security,
        pool: JSON.parse(poolJson || '{}'),
        tls: tlsJson.trim() ? JSON.parse(tlsJson) : null,
        settings: JSON.parse(settingsJson || '{}'),
        enabled,
      };
      if (editing) {
        await apiRequest(`/api/v1/etps/${encodeURIComponent(editing.id)}`, {
          method: 'PUT',
          body,
          etag: `"${editing.version}"`,
        });
        toast.success(`Updated draft ETP ${editing.id}`);
      } else {
        await apiRequest('/api/v1/etps', { method: 'POST', body });
        toast.success(`Created draft ETP ${body.id}`);
      }
      setModalOpen(false);
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to save ETP');
    }
  };

  const confirmRemove = async () => {
    if (!deleteTarget) return;
    try {
      await apiRequest(`/api/v1/etps/${encodeURIComponent(deleteTarget.id)}`, { method: 'DELETE' });
      toast.success(`Deleted ${deleteTarget.id}`);
      setDeleteTarget(null);
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete ETP');
    }
  };

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    const list = items.filter(
      (i) => !q || i.id.toLowerCase().includes(q) || i.kind.toLowerCase().includes(q),
    );
    return sortRows(list, sort, {
      id: (i) => i.id,
      kind: (i) => i.kind,
      security: (i) => i.security,
      status: (i) => i.enabled,
      updated: (i) => Date.parse(i.updated_at),
    });
  }, [items, search, sort]);

  const selectedMeta = catalog.find((c) => c.kind === kind);

  return (
    <div className="space-y-4">
      <PageHeader
        title="ETP Transports"
        subtitle="External Transport Providers for Redis/Valkey, OTLP, Loki, Kafka, Vault, Keycloak, S3, and more"
        badge={<Badge tone="neutral">{items.length} configured</Badge>}
        actions={
          canWrite && (
            <Button variant="primary" onClick={openCreate}>
              <Plus className="w-3.5 h-3.5" /> New ETP
            </Button>
          )
        }
      />

      <Panel
        title="External Transport Providers"
        actions={
          <Input
            className="w-56"
            placeholder="Filter by ID or kind…"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
        }
      >
        {filtered.length === 0 ? (
          <EmptyState title="No ETP connections" description="Define external backends used by plugins and exporters." />
        ) : (
          <Table
            sort={sort}
            onSort={setSort}
            headers={[
              { label: 'ID', sortKey: 'id' },
              { label: 'Kind', sortKey: 'kind' },
              { label: 'Security', sortKey: 'security' },
              { label: 'Status', sortKey: 'status' },
              { label: 'Updated', sortKey: 'updated' },
              'Actions',
            ]}
          >
            {filtered.map((item) => (
              <tr key={item.id} className="hover:bg-slate-50 dark:hover:bg-gf-elevated/60">
                <td className="py-2.5 px-3 mono font-medium text-slate-900 dark:text-[#f0f2f5]">{item.id}</td>
                <td className="py-2.5 px-3 mono">{item.kind}</td>
                <td className="py-2.5 px-3">
                  <Badge tone={item.security === 'plain' ? 'neutral' : 'green'}>{item.security}</Badge>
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
        title={editing ? `Edit ETP: ${editing.id}` : 'New ETP Transport'}
        subtitle={selectedMeta?.description}
        onClose={() => setModalOpen(false)}
      >
        <div className="space-y-3.5">
          <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
            <Field label="ETP ID">
              <Input value={id} onChange={(e) => setId(e.target.value)} disabled={Boolean(editing)} placeholder="redis-main" />
            </Field>
            <Field label="Kind">
              <Select value={kind} onChange={(e) => onSelectKind(e.target.value)}>
                {catalog.map((c) => (
                  <option key={c.kind} value={c.kind}>
                    {c.kind} ({c.category})
                  </option>
                ))}
              </Select>
            </Field>
            <Field label="Security">
              <Select value={security} onChange={(e) => setSecurity(e.target.value as typeof security)}>
                <option value="plain">plain</option>
                <option value="tls">tls</option>
                <option value="mtls">mtls</option>
              </Select>
            </Field>
          </div>

          <JsonEditor label="Settings (JSON)" value={settingsJson} onChange={setSettingsJson} rows={7} />
          <JsonEditor label="Pool Config (JSON)" value={poolJson} onChange={setPoolJson} rows={4} />
          {security !== 'plain' && (
            <JsonEditor label="TLS Config (JSON)" value={tlsJson} onChange={setTlsJson} rows={4} />
          )}

          <label className="flex items-center gap-2 text-[12px]">
            <input type="checkbox" checked={enabled} onChange={(e) => setEnabled(e.target.checked)} />
            <span>Enabled</span>
          </label>

          <div className="flex justify-end gap-2 pt-2">
            <Button onClick={() => setModalOpen(false)}>Cancel</Button>
            <Button variant="primary" onClick={() => void save()}>
              Save to Draft
            </Button>
          </div>
        </div>
      </Modal>

      <ConfirmDialog
        open={Boolean(deleteTarget)}
        title="Delete Draft ETP?"
        message={`Delete ETP "${deleteTarget?.id}" (${deleteTarget?.kind}) from the Working Draft?`}
        confirmLabel="Delete ETP"
        onCancel={() => setDeleteTarget(null)}
        onConfirm={() => void confirmRemove()}
      />
    </div>
  );
}
