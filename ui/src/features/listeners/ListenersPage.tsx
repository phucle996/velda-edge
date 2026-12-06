import { useEffect, useState } from 'react';
import { toast } from 'sonner';
import { Plus, Pencil, Trash2 } from 'lucide-react';
import { apiRequest, formatRelativeTime } from '../../api/client';
import type { Listener, ListResponse } from '../../api/types';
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
} from '../../components/ui';

export function ListenersPage() {
  const { can } = useAuth();
  const canWrite = can('config:write');
  const [items, setItems] = useState<Listener[]>([]);
  const [search, setSearch] = useState('');
  const [deleteTarget, setDeleteTarget] = useState<Listener | null>(null);
  const [modalOpen, setModalOpen] = useState(false);
  const [editing, setEditing] = useState<Listener | null>(null);

  const [id, setId] = useState('');
  const [address, setAddress] = useState('0.0.0.0:8080');
  const [transport, setTransport] = useState<'tcp' | 'udp'>('tcp');
  const [appProto, setAppProto] = useState<'http' | 'http1' | 'http2' | 'http3' | 'grpc' | 'raw'>('http');
  const [appVersion, setAppVersion] = useState('');
  const [streamClient, setStreamClient] = useState(false);
  const [streamServer, setStreamServer] = useState(false);
  const [tlsEnabled, setTlsEnabled] = useState(false);
  const [enabled, setEnabled] = useState(true);
  const [samplingJson, setSamplingJson] = useState('{\n  "rate": 1.0\n}');
  const [protoConfigJson, setProtoConfigJson] = useState('{}');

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
    setId('');
    setAddress('0.0.0.0:8080');
    setTransport('tcp');
    setAppProto('http');
    setAppVersion('');
    setStreamClient(false);
    setStreamServer(false);
    setTlsEnabled(false);
    setEnabled(true);
    setSamplingJson('{\n  "rate": 1.0\n}');
    setProtoConfigJson('{}');
    setModalOpen(true);
  };

  const openEdit = (item: Listener) => {
    setEditing(item);
    setId(item.id);
    setAddress(item.address);
    setTransport(item.transport_protocol);
    setAppProto(item.application_protocol);
    setAppVersion(item.application_version ?? '');
    setStreamClient(item.streaming?.includes('client') ?? false);
    setStreamServer(item.streaming?.includes('server') ?? false);
    setTlsEnabled(item.tls_enabled);
    setEnabled(item.enabled);
    setSamplingJson(JSON.stringify(item.telemetry_sampling ?? { rate: 1.0 }, null, 2));
    setProtoConfigJson(JSON.stringify(item.protocol_config ?? {}, null, 2));
    setModalOpen(true);
  };

  const save = async () => {
    try {
      const streaming: string[] = [];
      if (appProto !== 'raw') {
        if (streamClient) streaming.push('client');
        if (streamServer) streaming.push('server');
      }
      const body = {
        id: id.trim(),
        address: address.trim(),
        transport_protocol: transport,
        application_protocol: appProto,
        application_version: appVersion.trim() ? appVersion.trim() : null,
        streaming,
        tls_enabled: tlsEnabled,
        telemetry_sampling: appProto === 'raw' ? null : JSON.parse(samplingJson || '{"rate":1.0}'),
        protocol_config: JSON.parse(protoConfigJson || '{}'),
        enabled,
      };
      if (editing) {
        await apiRequest(`/api/v1/listeners/${encodeURIComponent(editing.id)}`, {
          method: 'PUT',
          body,
          etag: `"${editing.version}"`,
        });
        toast.success(`Updated draft listener ${editing.id}`);
      } else {
        await apiRequest('/api/v1/listeners', { method: 'POST', body });
        toast.success(`Created draft listener ${body.id}`);
      }
      setModalOpen(false);
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to save listener');
    }
  };

  const confirmRemove = async () => {
    if (!deleteTarget) return;
    try {
      await apiRequest(`/api/v1/listeners/${encodeURIComponent(deleteTarget.id)}`, { method: 'DELETE' });
      toast.success(`Deleted ${deleteTarget.id}`);
      setDeleteTarget(null);
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete listener');
    }
  };

  const filtered = items.filter(
    (i) =>
      !search.trim() ||
      i.id.toLowerCase().includes(search.toLowerCase()) ||
      i.address.toLowerCase().includes(search.toLowerCase()) ||
      i.application_protocol.toLowerCase().includes(search.toLowerCase()),
  );

  return (
    <div className="space-y-4">
      <PageHeader
        title="Listeners"
        subtitle="Explicit ingress protocol bindings (HTTP, gRPC, HTTP/3, Raw L4). Edits update Working Draft only."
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
        {filtered.length === 0 ? (
          <EmptyState title="No listeners configured" description="Create a listener to bind edge ingress ports." />
        ) : (
          <Table headers={['ID', 'Address', 'Transport / App', 'Streaming', 'TLS', 'Status', 'Updated', 'Actions']}>
            {filtered.map((item) => (
              <tr key={item.id} className="hover:bg-slate-50 dark:hover:bg-gf-elevated/60">
                <td className="py-2.5 px-3 mono font-medium text-slate-900 dark:text-[#f0f2f5]">{item.id}</td>
                <td className="py-2.5 px-3 mono">{item.address}</td>
                <td className="py-2.5 px-3 space-x-1">
                  <Badge tone="neutral">{item.transport_protocol.toUpperCase()}</Badge>
                  <Badge tone="blue">{item.application_protocol}</Badge>
                </td>
                <td className="py-2.5 px-3">
                  {item.streaming?.length ? (
                    <div className="flex gap-1">
                      {item.streaming.map((s) => (
                        <Badge key={s} tone="purple">{s}</Badge>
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

      <Modal
        open={modalOpen}
        title={editing ? `Edit Listener: ${editing.id}` : 'New Listener'}
        subtitle="Changes are saved to Working Draft and require a Change Request PR to publish."
        onClose={() => setModalOpen(false)}
      >
        <div className="space-y-3.5">
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <Field label="Listener ID" hint="slug">
              <Input
                value={id}
                onChange={(e) => setId(e.target.value)}
                disabled={Boolean(editing)}
                placeholder="http-edge-8080"
              />
            </Field>
            <Field label="Bind Address" hint="host:port">
              <Input value={address} onChange={(e) => setAddress(e.target.value)} placeholder="0.0.0.0:8080" />
            </Field>
            <Field label="Transport Protocol">
              <Select
                value={transport}
                onChange={(e) => setTransport(e.target.value as 'tcp' | 'udp')}
              >
                <option value="tcp">tcp</option>
                <option value="udp">udp</option>
              </Select>
            </Field>
            <Field label="Application Protocol">
              <Select
                value={appProto}
                onChange={(e) => {
                  const v = e.target.value as typeof appProto;
                  setAppProto(v);
                  if (v === 'http3') setTransport('udp');
                }}
              >
                <option value="http">http (auto H1/H2)</option>
                <option value="http1">http1</option>
                <option value="http2">http2</option>
                <option value="http3">http3 (QUIC/UDP)</option>
                <option value="grpc">grpc</option>
                <option value="raw">raw (L4)</option>
              </Select>
            </Field>
            <Field label="Application Version" hint="optional">
              <Input value={appVersion} onChange={(e) => setAppVersion(e.target.value)} placeholder="e.g. h2" />
            </Field>
            <div className="flex items-end gap-4 pb-1.5">
              <label className="flex items-center gap-2 text-[12px]">
                <input type="checkbox" checked={tlsEnabled} onChange={(e) => setTlsEnabled(e.target.checked)} />
                <span>TLS Enabled</span>
              </label>
              <label className="flex items-center gap-2 text-[12px]">
                <input type="checkbox" checked={enabled} onChange={(e) => setEnabled(e.target.checked)} />
                <span>Enabled</span>
              </label>
            </div>
          </div>

          {appProto !== 'raw' && (
            <div className="flex items-center gap-5 pt-1">
              <span className="text-[11.5px] font-medium text-slate-700 dark:text-[#c7d0d9]">Streaming Policy:</span>
              <label className="flex items-center gap-1.5 text-[12px]">
                <input type="checkbox" checked={streamClient} onChange={(e) => setStreamClient(e.target.checked)} />
                <span>client</span>
              </label>
              <label className="flex items-center gap-1.5 text-[12px]">
                <input type="checkbox" checked={streamServer} onChange={(e) => setStreamServer(e.target.checked)} />
                <span>server</span>
              </label>
            </div>
          )}

          {appProto !== 'raw' && (
            <JsonEditor
              label="Telemetry Sampling (JSON)"
              value={samplingJson}
              onChange={setSamplingJson}
              rows={4}
            />
          )}

          <JsonEditor
            label="Protocol Config (JSON)"
            value={protoConfigJson}
            onChange={setProtoConfigJson}
            rows={5}
            hint="e.g. max_concurrent_streams, idle_timeout_ms"
          />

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
        title="Delete Draft Listener?"
        message={`Delete listener "${deleteTarget?.id}" (${deleteTarget?.address}) from the Working Draft?`}
        confirmLabel="Delete Listener"
        onCancel={() => setDeleteTarget(null)}
        onConfirm={() => void confirmRemove()}
      />
    </div>
  );
}
