import { useEffect, useState } from 'react';
import { toast } from 'sonner';
import { Plus, Pencil, Trash2 } from 'lucide-react';
import { apiRequest, formatRelativeTime } from '../../api/client';
import type { Endpoint, ListResponse, Upstream } from '../../api/types';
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

const LB_ALGORITHMS = [
  'round_robin',
  'weighted_round_robin',
  'least_conn',
  'p2c',
  'maglev',
  'ring_hash',
  'peak_ewma',
  'random',
  'weighted_random',
  'ip_hash',
];

export function UpstreamsPage() {
  const { can } = useAuth();
  const canWrite = can('config:write');
  const [items, setItems] = useState<Upstream[]>([]);
  const [search, setSearch] = useState('');
  const [deleteTarget, setDeleteTarget] = useState<Upstream | null>(null);
  const [modalOpen, setModalOpen] = useState(false);
  const [editing, setEditing] = useState<Upstream | null>(null);

  const [id, setId] = useState('');
  const [mode, setMode] = useState<'endpoints' | 'dns' | 'rdma'>('endpoints');
  const [transport, setTransport] = useState<'tcp' | 'udp' | 'rdma'>('tcp');
  const [appProto, setAppProto] = useState<'http1' | 'http2' | 'http3' | 'grpc' | 'raw'>('http1');
  const [streamClient, setStreamClient] = useState(false);
  const [streamServer, setStreamServer] = useState(false);
  const [lbAlgo, setLbAlgo] = useState('round_robin');
  const [endpoints, setEndpoints] = useState<Endpoint[]>([{ address: '127.0.0.1:9000', weight: 1 }]);
  const [timeoutsJson, setTimeoutsJson] = useState('{\n  "connect_ms": 2000,\n  "request_ms": 30000\n}');
  const [extraJson, setExtraJson] = useState('{\n  "target": null,\n  "resolver": null,\n  "health_check": null,\n  "tls": null,\n  "pool": null\n}');
  const [enabled, setEnabled] = useState(true);

  const load = async () => {
    try {
      const res = await apiRequest<ListResponse<Upstream>>('/api/v1/upstreams?limit=500');
      setItems(res.items);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load upstreams');
    }
  };

  useEffect(() => {
    void load();
  }, []);

  const openCreate = () => {
    setEditing(null);
    setId('');
    setMode('endpoints');
    setTransport('tcp');
    setAppProto('http1');
    setStreamClient(false);
    setStreamServer(false);
    setLbAlgo('round_robin');
    setEndpoints([{ address: '127.0.0.1:9000', weight: 1 }]);
    setTimeoutsJson('{\n  "connect_ms": 2000,\n  "request_ms": 30000\n}');
    setExtraJson('{\n  "target": null,\n  "resolver": null,\n  "health_check": null,\n  "tls": null,\n  "pool": null\n}');
    setEnabled(true);
    setModalOpen(true);
  };

  const openEdit = (item: Upstream) => {
    setEditing(item);
    setId(item.id);
    setMode(item.mode);
    setTransport(item.transport_protocol);
    setAppProto(item.application_protocol);
    setStreamClient(item.streaming?.includes('client') ?? false);
    setStreamServer(item.streaming?.includes('server') ?? false);
    setLbAlgo(String((item.load_balancer as { algorithm?: string })?.algorithm ?? 'round_robin'));
    setEndpoints(item.endpoints?.length ? item.endpoints : [{ address: '127.0.0.1:9000', weight: 1 }]);
    setTimeoutsJson(JSON.stringify(item.timeouts ?? {}, null, 2));
    setExtraJson(
      JSON.stringify(
        {
          target: item.target ?? null,
          resolver: item.resolver ?? null,
          health_check: item.health_check ?? null,
          tls: item.tls ?? null,
          pool: item.pool ?? null,
        },
        null,
        2
      )
    );
    setEnabled(item.enabled);
    setModalOpen(true);
  };

  const save = async () => {
    try {
      const extra = JSON.parse(extraJson || '{}');
      const streaming: string[] = [];
      if (streamClient) streaming.push('client');
      if (streamServer) streaming.push('server');
      const body = {
        id: id.trim(),
        mode,
        transport_protocol: transport,
        application_protocol: appProto,
        streaming,
        endpoints: mode === 'endpoints' ? endpoints.filter((e) => e.address.trim()) : [],
        load_balancer: { algorithm: lbAlgo },
        timeouts: JSON.parse(timeoutsJson || '{}'),
        target: extra.target ?? null,
        resolver: extra.resolver ?? null,
        health_check: extra.health_check ?? null,
        tls: extra.tls ?? null,
        pool: extra.pool ?? null,
        enabled,
      };
      if (editing) {
        await apiRequest(`/api/v1/upstreams/${encodeURIComponent(editing.id)}`, {
          method: 'PUT',
          body,
          etag: `"${editing.version}"`,
        });
        toast.success(`Updated draft upstream ${editing.id}`);
      } else {
        await apiRequest('/api/v1/upstreams', { method: 'POST', body });
        toast.success(`Created draft upstream ${body.id}`);
      }
      setModalOpen(false);
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to save upstream');
    }
  };

  const confirmRemove = async () => {
    if (!deleteTarget) return;
    try {
      await apiRequest(`/api/v1/upstreams/${encodeURIComponent(deleteTarget.id)}`, { method: 'DELETE' });
      toast.success(`Deleted ${deleteTarget.id}`);
      setDeleteTarget(null);
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete upstream');
    }
  };

  const filtered = items.filter(
    (i) =>
      !search.trim() ||
      i.id.toLowerCase().includes(search.toLowerCase()) ||
      i.application_protocol.toLowerCase().includes(search.toLowerCase()),
  );

  return (
    <div className="space-y-4">
      <PageHeader
        title="Upstreams"
        subtitle="Backend endpoint clusters, DNS/RDMA discovery, load balancing, and streaming capabilities"
        badge={<Badge tone="neutral">{items.length} total</Badge>}
        actions={
          canWrite && (
            <Button variant="primary" onClick={openCreate}>
              <Plus className="w-3.5 h-3.5" /> New Upstream
            </Button>
          )
        }
      />

      <Panel
        title="Backend Upstreams"
        actions={
          <Input
            className="w-56"
            placeholder="Filter by ID or protocol…"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
        }
      >
        {filtered.length === 0 ? (
          <EmptyState title="No upstreams configured" description="Add backend endpoint pools or DNS targets." />
        ) : (
          <Table headers={['ID', 'Mode / Protocol', 'LB Algorithm', 'Endpoints', 'Status', 'Updated', 'Actions']}>
            {filtered.map((item) => (
              <tr key={item.id} className="hover:bg-slate-50 dark:hover:bg-gf-elevated/60">
                <td className="py-2.5 px-3 mono font-medium text-slate-900 dark:text-[#f0f2f5]">{item.id}</td>
                <td className="py-2.5 px-3 space-x-1">
                  <Badge tone="neutral">{item.mode}</Badge>
                  <Badge tone="blue">{item.application_protocol}</Badge>
                </td>
                <td className="py-2.5 px-3 mono text-[12px]">
                  {String((item.load_balancer as { algorithm?: string })?.algorithm ?? 'round_robin')}
                </td>
                <td className="py-2.5 px-3 mono text-[12px]">
                  {item.mode === 'endpoints'
                    ? `${item.endpoints?.length ?? 0} targets`
                    : JSON.stringify(item.target ?? {})}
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
        title={editing ? `Edit Upstream: ${editing.id}` : 'New Upstream'}
        onClose={() => setModalOpen(false)}
        width="max-w-3xl"
      >
        <div className="space-y-3.5">
          <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
            <Field label="Upstream ID">
              <Input
                value={id}
                onChange={(e) => setId(e.target.value)}
                disabled={Boolean(editing)}
                placeholder="api-backend"
              />
            </Field>
            <Field label="Discovery Mode">
              <Select value={mode} onChange={(e) => setMode(e.target.value as typeof mode)}>
                <option value="endpoints">endpoints (static)</option>
                <option value="dns">dns</option>
                <option value="rdma">rdma</option>
              </Select>
            </Field>
            <Field label="Load Balancer">
              <Select value={lbAlgo} onChange={(e) => setLbAlgo(e.target.value)}>
                {LB_ALGORITHMS.map((a) => (
                  <option key={a} value={a}>
                    {a}
                  </option>
                ))}
              </Select>
            </Field>
            <Field label="Transport">
              <Select value={transport} onChange={(e) => setTransport(e.target.value as typeof transport)}>
                <option value="tcp">tcp</option>
                <option value="udp">udp</option>
                <option value="rdma">rdma</option>
              </Select>
            </Field>
            <Field label="Application Protocol" hint="explicit">
              <Select value={appProto} onChange={(e) => setAppProto(e.target.value as typeof appProto)}>
                <option value="http1">http1</option>
                <option value="http2">http2</option>
                <option value="http3">http3</option>
                <option value="grpc">grpc</option>
                <option value="raw">raw</option>
              </Select>
            </Field>
            <div className="flex items-end gap-4 pb-1.5">
              <label className="flex items-center gap-1.5 text-[12px]">
                <input type="checkbox" checked={streamClient} onChange={(e) => setStreamClient(e.target.checked)} />
                <span>client</span>
              </label>
              <label className="flex items-center gap-1.5 text-[12px]">
                <input type="checkbox" checked={streamServer} onChange={(e) => setStreamServer(e.target.checked)} />
                <span>server</span>
              </label>
              <label className="flex items-center gap-1.5 text-[12px]">
                <input type="checkbox" checked={enabled} onChange={(e) => setEnabled(e.target.checked)} />
                <span>enabled</span>
              </label>
            </div>
          </div>

          {mode === 'endpoints' && (
            <div className="space-y-2">
              <div className="flex items-center justify-between">
                <span className="text-[11.5px] font-medium text-slate-700 dark:text-[#c7d0d9]">
                  Physical Endpoints
                </span>
                <Button
                  type="button"
                  size="sm"
                  onClick={() => setEndpoints((prev) => [...prev, { address: '', weight: 1 }])}
                >
                  <Plus className="w-3 h-3" /> Add Endpoint
                </Button>
              </div>
              <div className="space-y-2">
                {endpoints.map((ep, idx) => (
                  <div key={idx} className="flex items-center gap-2">
                    <Input
                      value={ep.address}
                      placeholder="10.0.1.10:8080"
                      onChange={(e) =>
                        setEndpoints((prev) =>
                          prev.map((x, i) => (i === idx ? { ...x, address: e.target.value } : x))
                        )
                      }
                    />
                    <Input
                      type="number"
                      className="w-24"
                      min={1}
                      value={ep.weight}
                      onChange={(e) =>
                        setEndpoints((prev) =>
                          prev.map((x, i) => (i === idx ? { ...x, weight: Number(e.target.value) || 1 } : x))
                        )
                      }
                    />
                    {endpoints.length > 1 && (
                      <Button
                        type="button"
                        size="sm"
                        variant="danger"
                        onClick={() => setEndpoints((prev) => prev.filter((_, i) => i !== idx))}
                      >
                        <Trash2 className="w-3 h-3" />
                      </Button>
                    )}
                  </div>
                ))}
              </div>
            </div>
          )}

          <JsonEditor label="Timeouts (JSON)" value={timeoutsJson} onChange={setTimeoutsJson} rows={4} />
          <JsonEditor
            label="Advanced (target / resolver / health_check / tls / pool)"
            value={extraJson}
            onChange={setExtraJson}
            rows={7}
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
        title="Delete Draft Upstream?"
        message={`Delete upstream "${deleteTarget?.id}" from the Working Draft?`}
        confirmLabel="Delete Upstream"
        onCancel={() => setDeleteTarget(null)}
        onConfirm={() => void confirmRemove()}
      />
    </div>
  );
}
