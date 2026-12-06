import { useEffect, useMemo, useState } from 'react';
import { toast } from 'sonner';
import { Plus, Pencil, Trash2 } from 'lucide-react';
import { apiRequest, formatRelativeTime } from '../../api/client';
import type { ListResponse, TLSProfile } from '../../api/types';
import { useAuth } from '../auth/AuthContext';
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
  Table,
  Textarea,
  sortRows,
  type SortState,
} from '../../components/ui';

export function TLSPage() {
  const { can } = useAuth();
  const canWrite = can('config:write');
  const [items, setItems] = useState<TLSProfile[]>([]);
  const [sort, setSort] = useState<SortState | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<TLSProfile | null>(null);
  const [modalOpen, setModalOpen] = useState(false);
  const [editing, setEditing] = useState<TLSProfile | null>(null);

  const [id, setId] = useState('');
  const [sniRaw, setSniRaw] = useState('');
  const [certPem, setCertPem] = useState('');
  const [keyPem, setKeyPem] = useState('');
  const [clientCaPem, setClientCaPem] = useState('');
  const [versionsRaw, setVersionsRaw] = useState('tls1.3, tls1.2');
  const [alpnRaw, setAlpnRaw] = useState('h2, http/1.1');
  const [enabled, setEnabled] = useState(true);

  const load = async () => {
    try {
      const res = await apiRequest<ListResponse<TLSProfile>>('/api/v1/tls?limit=500');
      setItems(res.items);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load TLS profiles');
    }
  };

  useEffect(() => {
    void load();
  }, []);

  const openCreate = () => {
    setEditing(null);
    setId('');
    setSniRaw('');
    setCertPem('');
    setKeyPem('');
    setClientCaPem('');
    setVersionsRaw('tls1.3, tls1.2');
    setAlpnRaw('h2, http/1.1');
    setEnabled(true);
    setModalOpen(true);
  };

  const openEdit = (item: TLSProfile) => {
    setEditing(item);
    setId(item.id);
    setSniRaw((item.sni ?? []).join(', '));
    setCertPem(item.cert_pem);
    setKeyPem(item.key_pem);
    setClientCaPem(item.client_ca_pem ?? '');
    setVersionsRaw((item.versions ?? ['tls1.3']).join(', '));
    setAlpnRaw((item.alpn ?? []).join(', '));
    setEnabled(item.enabled);
    setModalOpen(true);
  };

  const splitCsv = (raw: string) =>
    raw
      .split(',')
      .map((s) => s.trim())
      .filter(Boolean);

  const save = async () => {
    try {
      const body = {
        id: id.trim(),
        sni: splitCsv(sniRaw),
        cert_pem: certPem.trim(),
        key_pem: keyPem.trim(),
        client_ca_pem: clientCaPem.trim() || null,
        versions: splitCsv(versionsRaw),
        alpn: splitCsv(alpnRaw),
        enabled,
      };
      if (editing) {
        await apiRequest(`/api/v1/tls/${encodeURIComponent(editing.id)}`, {
          method: 'PUT',
          body,
          etag: `"${editing.version}"`,
        });
        toast.success(`Updated draft TLS profile ${editing.id}`);
      } else {
        await apiRequest('/api/v1/tls', { method: 'POST', body });
        toast.success(`Created draft TLS profile ${body.id}`);
      }
      setModalOpen(false);
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to save TLS profile');
    }
  };

  const confirmRemove = async () => {
    if (!deleteTarget) return;
    try {
      await apiRequest(`/api/v1/tls/${encodeURIComponent(deleteTarget.id)}`, { method: 'DELETE' });
      toast.success(`Deleted ${deleteTarget.id}`);
      setDeleteTarget(null);
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete TLS profile');
    }
  };

  const sorted = useMemo(
    () =>
      sortRows(items, sort, {
        id: (i) => i.id,
        sni: (i) => i.sni.join(','),
        versions: (i) => i.versions.join(','),
        mtls: (i) => Boolean(i.client_ca_pem),
        status: (i) => i.enabled,
        updated: (i) => Date.parse(i.updated_at),
      }),
    [items, sort],
  );

  return (
    <div className="space-y-4">
      <PageHeader
        title="TLS / mTLS Certificates"
        subtitle="X.509 PEM certificates validated at write time with automatic SAN/CN SNI extraction"
        badge={<Badge tone="neutral">{items.length} profiles</Badge>}
        actions={
          canWrite && (
            <Button variant="primary" onClick={openCreate}>
              <Plus className="w-3.5 h-3.5" /> New TLS Profile
            </Button>
          )
        }
      />

      <Panel>
        {items.length === 0 ? (
          <EmptyState title="No TLS profiles configured" description="Upload PEM certificates for SNI routing and optional mTLS." />
        ) : (
          <Table
            sort={sort}
            onSort={setSort}
            headers={[
              { label: 'ID', sortKey: 'id' },
              { label: 'SNI Hosts', sortKey: 'sni' },
              { label: 'Versions / ALPN', sortKey: 'versions' },
              { label: 'mTLS', sortKey: 'mtls' },
              { label: 'Status', sortKey: 'status' },
              { label: 'Updated', sortKey: 'updated' },
              'Actions',
            ]}
          >
            {sorted.map((item) => (
              <tr key={item.id} className="hover:bg-slate-50 dark:hover:bg-gf-elevated/60">
                <td className="py-2.5 px-3 mono font-medium text-slate-900 dark:text-[#f0f2f5]">{item.id}</td>
                <td className="py-2.5 px-3">
                  <div className="flex flex-wrap gap-1">
                    {item.sni.map((h) => (
                      <Badge key={h} tone="blue">{h}</Badge>
                    ))}
                  </div>
                </td>
                <td className="py-2.5 px-3 mono text-[12px]">
                  {item.versions.join(', ')} · {item.alpn.join(', ')}
                </td>
                <td className="py-2.5 px-3">
                  <Badge tone={item.client_ca_pem ? 'purple' : 'neutral'}>
                    {item.client_ca_pem ? 'mTLS' : 'TLS'}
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

      <Modal
        open={modalOpen}
        title={editing ? `Edit TLS Profile: ${editing.id}` : 'New TLS Profile'}
        onClose={() => setModalOpen(false)}
        width="max-w-3xl"
      >
        <div className="space-y-3.5">
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <Field label="Profile ID">
              <Input value={id} onChange={(e) => setId(e.target.value)} disabled={Boolean(editing)} placeholder="edge-wildcard" />
            </Field>
            <Field label="SNI Override" hint="leave blank to auto-extract SAN/CN">
              <Input value={sniRaw} onChange={(e) => setSniRaw(e.target.value)} placeholder="*.velda.io, api.velda.io" />
            </Field>
            <Field label="TLS Versions" hint="comma-separated">
              <Input value={versionsRaw} onChange={(e) => setVersionsRaw(e.target.value)} />
            </Field>
            <Field label="ALPN Protocols" hint="comma-separated">
              <Input value={alpnRaw} onChange={(e) => setAlpnRaw(e.target.value)} />
            </Field>
          </div>

          <Field label="Certificate PEM (fullchain)">
            <Textarea
              rows={5}
              className="font-mono text-[11.5px]"
              value={certPem}
              onChange={(e) => setCertPem(e.target.value)}
              placeholder="-----BEGIN CERTIFICATE-----"
            />
          </Field>
          <Field label="Private Key PEM">
            <Textarea
              rows={5}
              className="font-mono text-[11.5px]"
              value={keyPem}
              onChange={(e) => setKeyPem(e.target.value)}
              placeholder="-----BEGIN PRIVATE KEY-----"
            />
          </Field>
          <Field label="Client CA PEM (optional, enables mTLS)">
            <Textarea
              rows={4}
              className="font-mono text-[11.5px]"
              value={clientCaPem}
              onChange={(e) => setClientCaPem(e.target.value)}
              placeholder="-----BEGIN CERTIFICATE-----"
            />
          </Field>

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
        title="Delete TLS Profile?"
        message={`Delete TLS profile "${deleteTarget?.id}" from the Working Draft?`}
        confirmLabel="Delete TLS Profile"
        onCancel={() => setDeleteTarget(null)}
        onConfirm={() => void confirmRemove()}
      />
    </div>
  );
}
