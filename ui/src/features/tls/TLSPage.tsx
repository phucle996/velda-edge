import { useEffect, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import { Plus, Pencil, Trash2 } from 'lucide-react';
import { apiRequest, formatRelativeTime } from '../../api/client';
import type { ListResponse, TLSProfile } from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import {
  Badge,
  Button,
  CommitButton,
  ConfirmDialog,
  EmptyState,
  Field,
  Input,
  Modal,
  MultiSelect,
  PageHeader,
  Panel,
  Table,
  Textarea,
  sortRows,
  type MultiSelectOption,
  type SortState,
} from '../../components/ui';

const TLS_VERSION_OPTIONS: MultiSelectOption[] = [
  { value: 'tls1.3', label: 'TLS 1.3', description: 'Modern cipher suites, 1-RTT / 0-RTT handshake (Recommended)' },
  { value: 'tls1.2', label: 'TLS 1.2', description: 'Backward compatibility for legacy TLS clients' },
];

const ALPN_OPTIONS: MultiSelectOption[] = [
  { value: 'h3', label: 'h3 — HTTP/3 (QUIC)', description: 'UDP / QUIC multiplexed edge transport' },
  { value: 'h2', label: 'h2 — HTTP/2', description: 'Multiplexed binary framing over TCP/TLS' },
  { value: 'http/1.1', label: 'http/1.1 — HTTP/1.1', description: 'Classic HTTP/1.1 keep-alive fallback' },
];

export function TLSPage() {
  const { can } = useAuth();
  const { t } = useTranslation();
  const canWrite = can('tls:write');
  const canCommit = can('changes:commit');
  const [items, setItems] = useState<TLSProfile[]>([]);
  const [sort, setSort] = useState<SortState | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<TLSProfile | null>(null);
  const [modalOpen, setModalOpen] = useState(false);
  const [editing, setEditing] = useState<TLSProfile | null>(null);
  const [saving, setSaving] = useState(false);

  const [id, setId] = useState('');
  const [sniRaw, setSniRaw] = useState('');
  const [certPem, setCertPem] = useState('');
  const [keyPem, setKeyPem] = useState('');
  const [clientCaPem, setClientCaPem] = useState('');
  const [versions, setVersions] = useState<string[]>(['tls1.3', 'tls1.2']);
  const [alpn, setAlpn] = useState<string[]>(['h2', 'http/1.1']);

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
    setVersions(['tls1.3', 'tls1.2']);
    setAlpn(['h2', 'http/1.1']);
    setModalOpen(true);
  };

  const openEdit = (item: TLSProfile) => {
    setEditing(item);
    setId(item.id);
    setSniRaw((item.sni ?? []).join(', '));
    setCertPem(item.cert_pem);
    setKeyPem(item.key_pem);
    setClientCaPem(item.client_ca_pem ?? '');
    setVersions(item.versions?.length ? item.versions : ['tls1.3']);
    setAlpn(item.alpn?.length ? item.alpn : ['h2', 'http/1.1']);
    setModalOpen(true);
  };

  const splitCsv = (raw: string) =>
    raw
      .split(',')
      .map((s) => s.trim())
      .filter(Boolean);

  const commit = async (message: string) => {
    const profileId = id.trim();
    if (!profileId) {
      toast.error('Profile ID is required');
      return;
    }
    if (versions.length === 0) {
      toast.error('Select at least one TLS version');
      return;
    }
    if (alpn.length === 0) {
      toast.error('Select at least one ALPN protocol');
      return;
    }
    setSaving(true);
    try {
      const body = {
        id: profileId,
        sni: splitCsv(sniRaw),
        cert_pem: certPem.trim(),
        key_pem: keyPem.trim(),
        client_ca_pem: clientCaPem.trim() || null,
        versions,
        alpn,
        enabled: true,
      };
      const saved = editing
        ? await apiRequest<TLSProfile>(`/api/v1/tls/${encodeURIComponent(editing.id)}`, {
            method: 'PUT',
            body,
            etag: `"${editing.version}"`,
          })
        : await apiRequest<TLSProfile>('/api/v1/tls', { method: 'POST', body });

      if (canCommit) {
        const msg = message.trim() || `tls: ${editing ? 'update' : 'add'} ${saved.id}`;
        await apiRequest('/api/v1/changes/commits', {
          method: 'POST',
          body: {
            message: msg,
            mode: 'merge',
            payload: {
              tls: [
                {
                  id: saved.id,
                  sni: saved.sni,
                  cert_pem: saved.cert_pem,
                  key_pem: saved.key_pem,
                  client_ca_pem: saved.client_ca_pem ?? null,
                  versions: saved.versions,
                  alpn: saved.alpn,
                  enabled: true,
                },
              ],
            },
          },
        });
        toast.success(`Committed TLS profile ${saved.id} ("${msg}")`);
      } else {
        toast.success(`${editing ? 'Updated' : 'Created'} draft TLS profile ${saved.id}`);
      }
      setModalOpen(false);
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to commit TLS profile');
    } finally {
      setSaving(false);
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
        expiry: (i) => (i.cert_info ? Date.parse(i.cert_info.not_after) : Number.MAX_SAFE_INTEGER),
        updated: (i) => Date.parse(i.updated_at),
      }),
    [items, sort],
  );

  return (
    <div className="space-y-4">
      <PageHeader
        title={t('pages.tls.title')}
        subtitle={t('pages.tls.subtitle')}
        badge={<Badge tone="neutral">{t('common.profiles', { count: items.length })}</Badge>}
        actions={
          canWrite && (
            <Button variant="primary" onClick={openCreate}>
              <Plus className="w-3.5 h-3.5" /> {t('pages.tls.newBtn')}
            </Button>
          )
        }
      />

      <Panel>
        {items.length === 0 ? (
          <EmptyState
            title="No TLS profiles configured"
            description="Upload PEM certificates for SNI routing and optional mTLS."
          />
        ) : (
          <Table
            sort={sort}
            onSort={setSort}
            headers={[
              { label: 'ID', sortKey: 'id' },
              { label: 'SNI Hosts', sortKey: 'sni' },
              { label: 'Versions / ALPN', sortKey: 'versions' },
              { label: 'mTLS', sortKey: 'mtls' },
              { label: 'Expiry', sortKey: 'expiry' },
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
                      <Badge key={h} tone="blue">
                        {h}
                      </Badge>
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
                <td className="py-2.5 px-3 whitespace-nowrap">
                  {item.cert_info ? (
                    <span
                      title={`Expires ${item.cert_info.not_after}${item.cert_info.issuer ? ` · Issuer: ${item.cert_info.issuer}` : ''}`}
                    >
                      <Badge
                        tone={
                          item.cert_info.status === 'expired' || item.cert_info.status === 'critical'
                            ? 'red'
                            : item.cert_info.status === 'expiring_soon'
                              ? 'amber'
                              : 'green'
                        }
                      >
                        {item.cert_info.status === 'expired'
                          ? 'Expired'
                          : `${item.cert_info.days_remaining}d`}
                      </Badge>
                    </span>
                  ) : (
                    <span className="text-slate-400">—</span>
                  )}
                </td>
                <td className="py-2.5 px-3 text-slate-500 dark:text-[#8e95a5]">
                  {formatRelativeTime(item.updated_at)}
                </td>
                <td className="py-2.5 px-2.5 align-middle whitespace-nowrap">
                  {canWrite && (
                    <div className="flex items-center gap-1.5">
                      <Button
                        size="sm"
                        title="Edit TLS profile"
                        aria-label={`Edit ${item.id}`}
                        onClick={() => openEdit(item)}
                      >
                        <Pencil className="w-3 h-3" />
                      </Button>
                      <Button
                        size="sm"
                        variant="danger"
                        title="Delete TLS profile"
                        aria-label={`Delete ${item.id}`}
                        onClick={() => setDeleteTarget(item)}
                      >
                        <Trash2 className="w-3 h-3" />
                      </Button>
                    </div>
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
              <Input
                value={id}
                onChange={(e) => setId(e.target.value)}
                disabled={Boolean(editing)}
                placeholder="edge-wildcard"
              />
            </Field>
            <Field label="SNI Override" hint="leave blank to auto-extract SAN/CN">
              <Input
                value={sniRaw}
                onChange={(e) => setSniRaw(e.target.value)}
                placeholder="*.velda.io, api.velda.io"
              />
            </Field>
            <Field label="TLS Versions" hint="select one or more">
              <MultiSelect
                options={TLS_VERSION_OPTIONS}
                value={versions}
                onChange={setVersions}
                minSelected={1}
                placeholder="Select TLS versions…"
              />
            </Field>
            <Field label="ALPN Protocols" hint="priority order: h3 → h2 → http/1.1">
              <MultiSelect
                options={ALPN_OPTIONS}
                value={alpn}
                onChange={setAlpn}
                minSelected={1}
                placeholder="Select ALPN protocols…"
              />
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
          <Field
            label="Private Key PEM"
            hint={editing ? 'leave •••••••• to keep existing private key' : undefined}
          >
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

          <div className="flex justify-end gap-2 pt-2">
            <Button onClick={() => setModalOpen(false)}>Cancel</Button>
            <CommitButton
              canCommit={canCommit}
              loading={saving}
              defaultMessage={`tls: ${editing ? 'update' : 'add'} ${id.trim() || 'edge-wildcard'}`}
              onCommit={(msg) => void commit(msg)}
            />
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
