import { useEffect, useMemo, useState } from 'react';
import { toast } from 'sonner';
import { Plus, Pencil, Trash2, Zap } from 'lucide-react';
import { apiRequest } from '../../../api/client';
import type { ListResponse, ObsConnection } from '../../../api/types';
import { useAuth } from '../../../auth/AuthContext';
import { JsonEditor } from '../../../components/JsonEditor';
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
} from '../../../components/ui';

export function ConnectionsPage() {
  const { can } = useAuth();
  const canWrite = can('observability:connections:write');
  const [items, setItems] = useState<ObsConnection[]>([]);
  const [sort, setSort] = useState<SortState | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<ObsConnection | null>(null);
  const [modalOpen, setModalOpen] = useState(false);
  const [editing, setEditing] = useState<ObsConnection | null>(null);

  const [name, setName] = useState('');
  const [signal, setSignal] = useState<'metrics' | 'logs' | 'traces'>('metrics');
  const [provider, setProvider] = useState<'prometheus' | 'loki' | 'tempo' | 'clickhouse'>('prometheus');
  const [endpoint, setEndpoint] = useState('http://127.0.0.1:9090');
  const [authJson, setAuthJson] = useState('{}');
  const [tlsJson, setTlsJson] = useState('{}');
  const [isDefault, setIsDefault] = useState(true);

  const load = async () => {
    try {
      const res = await apiRequest<ListResponse<ObsConnection>>('/api/v1/obs/connections');
      setItems(res.items);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load data sources');
    }
  };

  useEffect(() => {
    void load();
  }, []);

  const openCreate = () => {
    setEditing(null);
    setName('');
    setSignal('metrics');
    setProvider('prometheus');
    setEndpoint('http://127.0.0.1:9090');
    setAuthJson('{}');
    setTlsJson('{}');
    setIsDefault(true);
    setModalOpen(true);
  };

  const openEdit = (item: ObsConnection) => {
    setEditing(item);
    setName(item.name);
    setSignal(item.signal);
    setProvider(item.provider);
    setEndpoint(item.endpoint);
    setAuthJson(JSON.stringify(item.auth ?? {}, null, 2));
    setTlsJson(JSON.stringify(item.tls ?? {}, null, 2));
    setIsDefault(item.is_default);
    setModalOpen(true);
  };

  const save = async () => {
    try {
      const body = {
        name: name.trim(),
        signal,
        provider,
        endpoint: endpoint.trim(),
        auth: JSON.parse(authJson || '{}'),
        tls: JSON.parse(tlsJson || '{}'),
        is_default: isDefault,
      };
      if (editing) {
        await apiRequest(`/api/v1/obs/connections/${encodeURIComponent(editing.id)}`, {
          method: 'PUT',
          body,
        });
        toast.success(`Updated ${body.name}`);
      } else {
        await apiRequest('/api/v1/obs/connections', { method: 'POST', body });
        toast.success(`Added ${body.name}`);
      }
      setModalOpen(false);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to save data source');
    }
  };

  const testConn = async (item: ObsConnection) => {
    try {
      const res = await apiRequest<{ ok: boolean; status_code?: number; latency_ms: number; error?: string }>(
        `/api/v1/obs/connections/${encodeURIComponent(item.id)}/test`,
        { method: 'POST' }
      );
      if (res.ok) {
        toast.success(`${item.name} reachable (${res.status_code}, ${res.latency_ms}ms)`);
      } else {
        toast.error(`${item.name} probe failed: ${res.error ?? `HTTP ${res.status_code}`}`);
      }
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Connection test failed');
    }
  };

  const confirmRemove = async () => {
    if (!deleteTarget) return;
    try {
      await apiRequest(`/api/v1/obs/connections/${encodeURIComponent(deleteTarget.id)}`, { method: 'DELETE' });
      toast.success(`Deleted ${deleteTarget.name}`);
      setDeleteTarget(null);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete');
    }
  };

  const sorted = useMemo(
    () =>
      sortRows(items, sort, {
        name: (i) => i.name,
        signal: (i) => i.signal,
        provider: (i) => i.provider,
        endpoint: (i) => i.endpoint,
        default: (i) => i.is_default,
      }),
    [items, sort],
  );

  return (
    <div className="space-y-4">
      <PageHeader
        title="Observability Data Sources"
        subtitle="Configure Prometheus, Loki, Tempo, and ClickHouse backends proxied by the Control Plane"
        actions={
          canWrite && (
            <Button variant="primary" onClick={openCreate}>
              <Plus className="w-3.5 h-3.5" /> Add Data Source
            </Button>
          )
        }
      />

      <Panel>
        {items.length === 0 ? (
          <EmptyState title="No data sources configured" description="Add Prometheus, Loki, or Tempo endpoints." />
        ) : (
          <Table
            sort={sort}
            onSort={setSort}
            headers={[
              { label: 'Name', sortKey: 'name' },
              { label: 'Signal', sortKey: 'signal' },
              { label: 'Provider', sortKey: 'provider' },
              { label: 'Endpoint', sortKey: 'endpoint' },
              { label: 'Default', sortKey: 'default' },
              'Actions',
            ]}
          >
            {sorted.map((item) => (
              <tr key={item.id} className="hover:bg-slate-50 dark:hover:bg-gf-elevated/60">
                <td className="py-2.5 px-3 font-medium text-slate-900 dark:text-[#f0f2f5]">{item.name}</td>
                <td className="py-2.5 px-3">
                  <Badge tone="blue">{item.signal}</Badge>
                </td>
                <td className="py-2.5 px-3 mono">{item.provider}</td>
                <td className="py-2.5 px-3 mono text-[12px]">{item.endpoint}</td>
                <td className="py-2.5 px-3">
                  {item.is_default ? <Badge tone="green">default</Badge> : '—'}
                </td>
                <td className="py-2.5 px-3 flex items-center gap-1.5">
                  <Button size="sm" onClick={() => void testConn(item)}>
                    <Zap className="w-3 h-3" /> Test
                  </Button>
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
        title={editing ? `Edit Data Source: ${editing.name}` : 'Add Data Source'}
        onClose={() => setModalOpen(false)}
      >
        <div className="space-y-3.5">
          <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
            <Field label="Name">
              <Input value={name} onChange={(e) => setName(e.target.value)} placeholder="Prometheus Prod" />
            </Field>
            <Field label="Signal">
              <Select value={signal} onChange={(e) => setSignal(e.target.value as typeof signal)}>
                <option value="metrics">metrics</option>
                <option value="logs">logs</option>
                <option value="traces">traces</option>
              </Select>
            </Field>
            <Field label="Provider">
              <Select value={provider} onChange={(e) => setProvider(e.target.value as typeof provider)}>
                <option value="prometheus">prometheus</option>
                <option value="loki">loki</option>
                <option value="tempo">tempo</option>
                <option value="clickhouse">clickhouse</option>
              </Select>
            </Field>
          </div>
          <Field label="Endpoint URL">
            <Input value={endpoint} onChange={(e) => setEndpoint(e.target.value)} placeholder="http://prometheus:9090" />
          </Field>
          <JsonEditor
            label="Auth (JSON)"
            hint='{"type":"bearer","token":"..."} or {"type":"basic","username":"...","password":"..."}'
            value={authJson}
            onChange={setAuthJson}
            rows={4}
          />
          <JsonEditor
            label="TLS / mTLS (JSON)"
            hint='{"insecure_skip_verify":false,"ca_pem":"","client_cert_pem":"","client_key_pem":""}'
            value={tlsJson}
            onChange={setTlsJson}
            rows={4}
          />
          <label className="flex items-center gap-2 text-[12px]">
            <input type="checkbox" checked={isDefault} onChange={(e) => setIsDefault(e.target.checked)} />
            <span>Set as default for this signal</span>
          </label>
          <div className="flex justify-end gap-2 pt-2">
            <Button onClick={() => setModalOpen(false)}>Cancel</Button>
            <Button variant="primary" onClick={() => void save()}>
              Save Data Source
            </Button>
          </div>
        </div>
      </Modal>

      <ConfirmDialog
        open={Boolean(deleteTarget)}
        title="Delete Observability Data Source?"
        message={`Delete connection "${deleteTarget?.name}" (${deleteTarget?.endpoint})?`}
        confirmLabel="Delete Connection"
        onCancel={() => setDeleteTarget(null)}
        onConfirm={() => void confirmRemove()}
      />
    </div>
  );
}
