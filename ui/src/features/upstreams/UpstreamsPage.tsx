import { useEffect, useMemo, useState } from 'react';
import { toast } from 'sonner';
import { Code2, GitCommitHorizontal, Plus, Pencil, Sliders, Trash2 } from 'lucide-react';
import { apiRequest, formatRelativeTime } from '../../api/client';
import type { Endpoint, ListResponse, Upstream } from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import {
  Badge,
  Button,
  ConfirmDialog,
  Drawer,
  EmptyState,
  Field,
  Input,
  PageHeader,
  Panel,
  Select,
  Switch,
  TabBar,
  Table,
  Textarea,
  sortRows,
  type SortState,
} from '../../components/ui';

const LB_ALGORITHMS = [
  'round_robin',
  'weighted_round_robin',
  'least_conn',
  'p2c',
  'random',
  'ip_hash',
];

interface TimeoutsForm {
  connect_ms: number;
  idle_ms: number;
  request_ms: number;
}

interface PoolForm {
  concurrency_shards: number;
  max_idle_per_key: number;
  max_concurrent_streams: number;
  idle_timeout_ms: number;
  max_lifetime_ms: number;
}

interface BufferForm {
  proxy_buffering: boolean;
  proxy_buffer_size: number;
  client_body_buffer_size: number;
  max_body_size: number;
  proxy_buffers_count: number;
  proxy_buffers_size: number;
}

interface HealthCheckForm {
  passive_enabled: boolean;
  passive_max_failures: number;
  passive_cooldown_ms: number;
  active_enabled: boolean;
  active_check_type: 'http' | 'tcp';
  active_interval_ms: number;
  active_timeout_ms: number;
  active_unhealthy_threshold: number;
  active_healthy_threshold: number;
  active_path: string;
  active_expected_statuses: string;
}

interface DnsForm {
  host: string;
  port: number;
  resolver_mode: 'system' | 'custom';
  nameservers: string;
  refresh_interval_ms: number;
}

interface UpstreamTlsForm {
  enabled: boolean;
  sni: string;
  tls12: boolean;
  tls13: boolean;
  alpn: string;
  insecure_skip_verify: boolean;
  ca_pem: string;
  client_cert_pem: string;
  client_key_pem: string;
}

const DEFAULT_TIMEOUTS: TimeoutsForm = {
  connect_ms: 2000,
  idle_ms: 60_000,
  request_ms: 30_000,
};

const DEFAULT_POOL: PoolForm = {
  concurrency_shards: 16,
  max_idle_per_key: 64,
  max_concurrent_streams: 256,
  idle_timeout_ms: 60_000,
  max_lifetime_ms: 300_000,
};

const DEFAULT_BUFFER: BufferForm = {
  proxy_buffering: true,
  proxy_buffer_size: 16 * 1024,
  client_body_buffer_size: 64 * 1024,
  max_body_size: 10 * 1024 * 1024,
  proxy_buffers_count: 8,
  proxy_buffers_size: 16 * 1024,
};

const DEFAULT_HEALTH: HealthCheckForm = {
  passive_enabled: true,
  passive_max_failures: 3,
  passive_cooldown_ms: 10_000,
  active_enabled: false,
  active_check_type: 'http',
  active_interval_ms: 5000,
  active_timeout_ms: 2000,
  active_unhealthy_threshold: 3,
  active_healthy_threshold: 2,
  active_path: '/healthz',
  active_expected_statuses: '200, 204',
};

const DEFAULT_DNS: DnsForm = {
  host: 'backend.internal',
  port: 8080,
  resolver_mode: 'system',
  nameservers: '',
  refresh_interval_ms: 5000,
};

const DEFAULT_TLS: UpstreamTlsForm = {
  enabled: false,
  sni: '',
  tls12: true,
  tls13: true,
  alpn: 'h2, http/1.1',
  insecure_skip_verify: false,
  ca_pem: '',
  client_cert_pem: '',
  client_key_pem: '',
};

function num(raw: unknown, fallback: number): number {
  const n = typeof raw === 'number' ? raw : Number(raw);
  return Number.isFinite(n) && n > 0 ? n : fallback;
}

function splitCSV(raw: string): string[] {
  return raw
    .split(',')
    .map((s) => s.trim())
    .filter(Boolean);
}

function parseStatusCodes(raw: string): number[] {
  return raw
    .split(',')
    .map((s) => Number(s.trim()))
    .filter((n) => Number.isInteger(n) && n >= 100 && n <= 599);
}

function SectionCard({
  title,
  badge,
  badgeTone = 'amber',
  description,
  actions,
  children,
}: {
  title: string;
  badge?: string;
  badgeTone?: 'amber' | 'neutral' | 'blue';
  description?: string;
  actions?: React.ReactNode;
  children: React.ReactNode;
}) {
  return (
    <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/60 dark:bg-[#111217]/60 p-3.5 space-y-3">
      <div className="flex items-start justify-between gap-2 border-b border-[#DCE1E7]/70 dark:border-[#2C3235] pb-2">
        <div>
          <h3 className="text-[12.5px] font-semibold text-[#24292E] dark:text-[#F0F2F5]">{title}</h3>
          {description && (
            <p className="text-[11px] text-slate-500 dark:text-[#8E95A5] mt-0.5">{description}</p>
          )}
        </div>
        <div className="flex items-center gap-2 shrink-0">
          {actions}
          {badge && <Badge tone={badgeTone}>{badge}</Badge>}
        </div>
      </div>
      {children}
    </div>
  );
}

function NumInput({
  value,
  min = 1,
  max,
  onChange,
}: {
  value: number;
  min?: number;
  max?: number;
  onChange: (n: number) => void;
}) {
  return (
    <Input
      type="number"
      className="mono"
      min={min}
      max={max}
      value={Number.isFinite(value) ? value : 0}
      onChange={(e) => onChange(e.target.value === '' ? 0 : Number(e.target.value))}
    />
  );
}

export function UpstreamsPage() {
  const { can } = useAuth();
  const canWrite = can('upstreams:write');
  const canCommit = can('changes:commit');
  const [items, setItems] = useState<Upstream[]>([]);
  const [commitMessage, setCommitMessage] = useState('');
  const [search, setSearch] = useState('');
  const [sort, setSort] = useState<SortState | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<Upstream | null>(null);
  const [drawerOpen, setDrawerOpen] = useState(false);
  const [drawerTab, setDrawerTab] = useState<'form' | 'preview'>('form');
  const [editing, setEditing] = useState<Upstream | null>(null);
  const [saving, setSaving] = useState(false);

  const [id, setId] = useState('');
  const [mode, setMode] = useState<'endpoints' | 'dns'>('endpoints');
  const [transport, setTransport] = useState<'tcp' | 'udp' | 'quic' | 'rdma'>('tcp');
  const [appProto, setAppProto] = useState<Upstream['application_protocol']>('http1');
  const [streamClient, setStreamClient] = useState(false);
  const [streamServer, setStreamServer] = useState(false);
  const [lbAlgo, setLbAlgo] = useState('round_robin');
  const [endpoints, setEndpoints] = useState<Endpoint[]>([{ address: '127.0.0.1:9000', weight: 100 }]);
  const [dns, setDns] = useState<DnsForm>({ ...DEFAULT_DNS });
  const [timeouts, setTimeouts] = useState<TimeoutsForm>({ ...DEFAULT_TIMEOUTS });
  const [pool, setPool] = useState<PoolForm>({ ...DEFAULT_POOL });
  const [buffer, setBuffer] = useState<BufferForm>({ ...DEFAULT_BUFFER });
  const [health, setHealth] = useState<HealthCheckForm>({ ...DEFAULT_HEALTH });
  const [tls, setTls] = useState<UpstreamTlsForm>({ ...DEFAULT_TLS });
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
    setDrawerTab('form');
    setId('');
    setMode('endpoints');
    setTransport('tcp');
    setAppProto('http1');
    setStreamClient(false);
    setStreamServer(false);
    setLbAlgo('round_robin');
    setEndpoints([{ address: '127.0.0.1:9000', weight: 100 }]);
    setDns({ ...DEFAULT_DNS });
    setTimeouts({ ...DEFAULT_TIMEOUTS });
    setPool({ ...DEFAULT_POOL });
    setBuffer({ ...DEFAULT_BUFFER });
    setHealth({ ...DEFAULT_HEALTH });
    setTls({ ...DEFAULT_TLS });
    setEnabled(true);
    setDrawerOpen(true);
  };

  const openEdit = (item: Upstream) => {
    setEditing(item);
    setDrawerTab('form');
    setId(item.id);
    setMode(item.mode === 'dns' ? 'dns' : 'endpoints');
    setTransport(item.transport_protocol);
    setAppProto(item.application_protocol);
    setStreamClient(item.streaming?.includes('client') ?? false);
    setStreamServer(item.streaming?.includes('server') ?? false);
    setLbAlgo(String((item.load_balancer as { algorithm?: string })?.algorithm ?? 'round_robin'));
    setEndpoints(
      item.endpoints?.length ? item.endpoints : [{ address: '127.0.0.1:9000', weight: 100 }],
    );

    const tgt = (item.target ?? {}) as Record<string, unknown>;
    const res = (item.resolver ?? {}) as Record<string, unknown>;
    setDns({
      host: typeof tgt.host === 'string' && tgt.host ? tgt.host : DEFAULT_DNS.host,
      port: num(tgt.port, DEFAULT_DNS.port),
      resolver_mode: res.mode === 'custom' ? 'custom' : 'system',
      nameservers: Array.isArray(res.nameservers) ? res.nameservers.join(', ') : '',
      refresh_interval_ms: num(res.refresh_interval_ms, DEFAULT_DNS.refresh_interval_ms),
    });

    const to = (item.timeouts ?? {}) as Record<string, unknown>;
    setTimeouts({
      connect_ms: num(to.connect_ms, DEFAULT_TIMEOUTS.connect_ms),
      idle_ms: num(to.idle_ms, DEFAULT_TIMEOUTS.idle_ms),
      request_ms: num(to.request_ms, DEFAULT_TIMEOUTS.request_ms),
    });

    const pl = (item.pool ?? {}) as Record<string, unknown>;
    setPool({
      concurrency_shards: num(pl.concurrency_shards, DEFAULT_POOL.concurrency_shards),
      max_idle_per_key: num(pl.max_idle_per_key, DEFAULT_POOL.max_idle_per_key),
      max_concurrent_streams: num(pl.max_concurrent_streams, DEFAULT_POOL.max_concurrent_streams),
      idle_timeout_ms: num(pl.idle_timeout_ms, DEFAULT_POOL.idle_timeout_ms),
      max_lifetime_ms: num(pl.max_lifetime_ms, DEFAULT_POOL.max_lifetime_ms),
    });

    const bf = (item.buffer ?? {}) as Record<string, unknown>;
    setBuffer({
      proxy_buffering:
        typeof bf.proxy_buffering === 'boolean' ? bf.proxy_buffering : DEFAULT_BUFFER.proxy_buffering,
      proxy_buffer_size: num(bf.proxy_buffer_size, DEFAULT_BUFFER.proxy_buffer_size),
      client_body_buffer_size: num(bf.client_body_buffer_size, DEFAULT_BUFFER.client_body_buffer_size),
      max_body_size: num(bf.max_body_size, DEFAULT_BUFFER.max_body_size),
      proxy_buffers_count: num(bf.proxy_buffers_count, DEFAULT_BUFFER.proxy_buffers_count),
      proxy_buffers_size: num(bf.proxy_buffers_size, DEFAULT_BUFFER.proxy_buffers_size),
    });

    const hc = (item.health_check ?? {}) as Record<string, unknown>;
    const passive = (hc.passive ?? {}) as Record<string, unknown>;
    const active = (hc.active ?? {}) as Record<string, unknown>;
    setHealth({
      passive_enabled:
        typeof passive.enabled === 'boolean' ? passive.enabled : DEFAULT_HEALTH.passive_enabled,
      passive_max_failures: num(
        passive.max_consecutive_failures,
        DEFAULT_HEALTH.passive_max_failures,
      ),
      passive_cooldown_ms: num(passive.cooldown_ms, DEFAULT_HEALTH.passive_cooldown_ms),
      active_enabled:
        typeof active.enabled === 'boolean' ? active.enabled : DEFAULT_HEALTH.active_enabled,
      active_check_type: active.check_type === 'tcp' ? 'tcp' : 'http',
      active_interval_ms: num(active.interval_ms, DEFAULT_HEALTH.active_interval_ms),
      active_timeout_ms: num(active.timeout_ms, DEFAULT_HEALTH.active_timeout_ms),
      active_unhealthy_threshold: num(
        active.unhealthy_threshold,
        DEFAULT_HEALTH.active_unhealthy_threshold,
      ),
      active_healthy_threshold: num(
        active.healthy_threshold,
        DEFAULT_HEALTH.active_healthy_threshold,
      ),
      active_path:
        typeof active.path === 'string' && active.path ? active.path : DEFAULT_HEALTH.active_path,
      active_expected_statuses:
        Array.isArray(active.expected_statuses) && active.expected_statuses.length > 0
          ? active.expected_statuses.join(', ')
          : DEFAULT_HEALTH.active_expected_statuses,
    });

    if (item.tls && typeof item.tls === 'object') {
      const t = item.tls as Record<string, unknown>;
      const versions = Array.isArray(t.versions) ? t.versions.map(String) : ['tls1.2', 'tls1.3'];
      setTls({
        enabled: true,
        sni: Array.isArray(t.sni) ? t.sni.join(', ') : '',
        tls12: versions.includes('tls1.2'),
        tls13: versions.includes('tls1.3'),
        alpn: Array.isArray(t.alpn) ? t.alpn.join(', ') : 'h2, http/1.1',
        insecure_skip_verify: Boolean(t.insecure_skip_verify),
        ca_pem: typeof t.ca_pem === 'string' ? t.ca_pem : '',
        client_cert_pem: typeof t.client_cert_pem === 'string' ? t.client_cert_pem : '',
        client_key_pem: typeof t.client_key_pem === 'string' ? t.client_key_pem : '',
      });
    } else {
      setTls({ ...DEFAULT_TLS });
    }

    setEnabled(item.enabled);
    setDrawerOpen(true);
  };

  const payload = useMemo(() => {
    const streaming: string[] = [];
    if (appProto !== 'raw') {
      if (streamClient) streaming.push('client');
      if (streamServer) streaming.push('server');
    }

    const activeCheck: Record<string, unknown> = {
      enabled: health.active_enabled,
      interval_ms: health.active_interval_ms,
      timeout_ms: health.active_timeout_ms,
      unhealthy_threshold: health.active_unhealthy_threshold,
      healthy_threshold: health.active_healthy_threshold,
      check_type: health.active_check_type,
    };
    if (health.active_check_type === 'http') {
      activeCheck.path = health.active_path.trim();
      activeCheck.expected_statuses = parseStatusCodes(health.active_expected_statuses);
    }

    let tlsPayload: Record<string, unknown> | null = null;
    if (tls.enabled) {
      const versions: string[] = [];
      if (tls.tls12) versions.push('tls1.2');
      if (tls.tls13) versions.push('tls1.3');
      tlsPayload = {
        sni: splitCSV(tls.sni),
        versions,
        alpn: splitCSV(tls.alpn),
        insecure_skip_verify: tls.insecure_skip_verify,
        ...(tls.ca_pem.trim() ? { ca_pem: tls.ca_pem.trim() } : {}),
        ...(tls.client_cert_pem.trim() ? { client_cert_pem: tls.client_cert_pem.trim() } : {}),
        ...(tls.client_key_pem.trim() ? { client_key_pem: tls.client_key_pem.trim() } : {}),
      };
    }

    return {
      id: id.trim(),
      mode,
      transport_protocol: transport,
      application_protocol: appProto,
      streaming,
      endpoints: mode === 'endpoints' ? endpoints.filter((e) => e.address.trim()) : [],
      target: mode === 'dns' ? { host: dns.host.trim(), port: dns.port } : null,
      resolver:
        mode === 'dns'
          ? {
              mode: dns.resolver_mode,
              nameservers: dns.resolver_mode === 'custom' ? splitCSV(dns.nameservers) : [],
              refresh_interval_ms: dns.refresh_interval_ms,
            }
          : null,
      load_balancer: { algorithm: lbAlgo },
      timeouts: { ...timeouts },
      pool: { ...pool },
      buffer: appProto === 'raw' ? null : { ...buffer },
      health_check: {
        passive: {
          enabled: health.passive_enabled,
          max_consecutive_failures: health.passive_max_failures,
          cooldown_ms: health.passive_cooldown_ms,
        },
        active: activeCheck,
      },
      tls: tlsPayload,
      enabled,
    };
  }, [
    id,
    mode,
    transport,
    appProto,
    streamClient,
    streamServer,
    endpoints,
    dns,
    lbAlgo,
    timeouts,
    pool,
    buffer,
    health,
    tls,
    enabled,
  ]);

  const save = async () => {
    setSaving(true);
    try {
      const targetId = editing ? editing.id : payload.id || 'upstream';
      if (editing) {
        await apiRequest(`/api/v1/upstreams/${encodeURIComponent(editing.id)}`, {
          method: 'PUT',
          body: payload,
          etag: `"${editing.version}"`,
        });
      } else {
        await apiRequest('/api/v1/upstreams', { method: 'POST', body: payload });
      }
      if (canCommit) {
        const msg = commitMessage.trim() || `upstreams: ${editing ? 'update' : 'add'} ${targetId}`;
        await apiRequest('/api/v1/changes/commits', {
          method: 'POST',
          body: { message: msg, mode: 'merge', payload: { upstreams: [payload] } },
        });
        toast.success(`Committed upstream ${targetId} ("${msg}")`);
      } else {
        toast.success(`${editing ? 'Updated' : 'Created'} draft upstream ${targetId}`);
      }
      setDrawerOpen(false);
      setCommitMessage('');
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to commit upstream');
    } finally {
      setSaving(false);
    }
  };

  const confirmRemove = async () => {
    if (!deleteTarget) return;
    try {
      await apiRequest(`/api/v1/upstreams/${encodeURIComponent(deleteTarget.id)}`, {
        method: 'DELETE',
      });
      toast.success(`Deleted ${deleteTarget.id}`);
      setDeleteTarget(null);
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete upstream');
    }
  };

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    const list = items.filter(
      (i) =>
        !q ||
        i.id.toLowerCase().includes(q) ||
        i.application_protocol.toLowerCase().includes(q),
    );
    return sortRows(list, sort, {
      id: (i) => i.id,
      protocol: (i) => `${i.mode}/${i.transport_protocol}/${i.application_protocol}`,
      lb: (i) => String((i.load_balancer as { algorithm?: string })?.algorithm ?? ''),
      targets: (i) => (i.mode === 'endpoints' ? (i.endpoints?.length ?? 0) : String((i.target as { host?: string })?.host ?? '')),
      tls: (i) => Boolean(i.tls),
      status: (i) => i.enabled,
      updated: (i) => Date.parse(i.updated_at),
    });
  }, [items, search, sort]);

  return (
    <div className="space-y-4">
      <PageHeader
        title="Upstreams"
        subtitle="Backend endpoint clusters with explicit timeouts, pooling, buffering, health checks, and upstream TLS."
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
          <EmptyState
            title="No upstreams configured"
            description="Add backend endpoint pools or DNS targets with explicit operational policies."
          />
        ) : (
          <Table
            sort={sort}
            onSort={setSort}
            headers={[
              { label: 'ID', sortKey: 'id' },
              { label: 'Mode / Protocol', sortKey: 'protocol' },
              { label: 'LB Algorithm', sortKey: 'lb' },
              { label: 'Targets', sortKey: 'targets' },
              { label: 'TLS', sortKey: 'tls' },
              { label: 'Status', sortKey: 'status' },
              { label: 'Updated', sortKey: 'updated' },
              'Actions',
            ]}
          >
            {filtered.map((item) => (
              <tr key={item.id} className="hover:bg-slate-50 dark:hover:bg-[#22252B]/60">
                <td className="py-2.5 px-3 mono font-medium text-slate-900 dark:text-[#f0f2f5]">
                  {item.id}
                </td>
                <td className="py-2.5 px-3 space-x-1">
                  <Badge tone="neutral">{item.mode}</Badge>
                  <Badge tone="neutral">{item.transport_protocol.toUpperCase()}</Badge>
                  <Badge tone="blue">{item.application_protocol}</Badge>
                </td>
                <td className="py-2.5 px-3 mono text-[12px]">
                  {String((item.load_balancer as { algorithm?: string })?.algorithm ?? 'round_robin')}
                </td>
                <td className="py-2.5 px-3 mono text-[12px]">
                  {item.mode === 'endpoints'
                    ? `${item.endpoints?.length ?? 0} endpoint(s)`
                    : `${String((item.target as { host?: string })?.host ?? '')}:${String((item.target as { port?: number })?.port ?? '')}`}
                </td>
                <td className="py-2.5 px-3">
                  <Badge tone={item.tls ? 'green' : 'neutral'}>{item.tls ? 'TLS' : 'plain'}</Badge>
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

      <Drawer
        open={drawerOpen}
        title={editing ? `Edit Upstream: ${editing.id}` : 'New Upstream'}
        subtitle="Every timeout, connection pool limit, buffer capacity, and health check policy must be declared explicitly."
        width="max-w-3xl"
        onClose={() => setDrawerOpen(false)}
        footer={
          <div className="flex flex-wrap items-center justify-between gap-2 w-full">
            {canCommit ? (
              <Input
                className="flex-1 min-w-[200px] text-xs"
                value={commitMessage}
                onChange={(e) => setCommitMessage(e.target.value)}
                placeholder={`upstreams: ${editing ? 'update' : 'add'} ${id.trim() || 'upstream'}`}
              />
            ) : (
              <div />
            )}
            <div className="flex items-center gap-2 shrink-0">
              <Button onClick={() => setDrawerOpen(false)} disabled={saving}>
                Cancel
              </Button>
              <Button variant="primary" onClick={() => void save()} disabled={saving}>
                <GitCommitHorizontal className="w-3.5 h-3.5" />
                {saving ? 'Committing…' : 'Commit'}
              </Button>
            </div>
          </div>
        }
      >
        <TabBar
          active={drawerTab}
          onChange={setDrawerTab}
          tabs={[
            { key: 'form', label: 'Explicit Configuration', icon: Sliders },
            { key: 'preview', label: 'Compiled JSON Preview', icon: Code2 },
          ]}
        />

        {drawerTab === 'preview' ? (
          <pre className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-[#111217] text-[#CCCCDC] p-3.5 text-[12px] mono overflow-x-auto leading-relaxed">
            {JSON.stringify(payload, null, 2)}
          </pre>
        ) : (
          <div className="space-y-4">
            <SectionCard title="Core & Protocol" badge="REQUIRED">
              <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                <Field label="Upstream ID" hint="slug" required>
                  <Input
                    value={id}
                    onChange={(e) => setId(e.target.value)}
                    disabled={Boolean(editing)}
                    placeholder="api-backend"
                  />
                </Field>
                <Field label="Discovery Mode" required>
                  <Select value={mode} onChange={(e) => setMode(e.target.value as 'endpoints' | 'dns')}>
                    <option value="endpoints">endpoints (static)</option>
                    <option value="dns">dns (dynamic)</option>
                  </Select>
                </Field>
                <Field label="Load Balancer" required>
                  <Select value={lbAlgo} onChange={(e) => setLbAlgo(e.target.value)}>
                    {LB_ALGORITHMS.map((a) => (
                      <option key={a} value={a}>
                        {a}
                      </option>
                    ))}
                  </Select>
                </Field>
                <Field label="Transport Protocol" required>
                  <Select
                    value={transport}
                    onChange={(e) => setTransport(e.target.value as typeof transport)}
                  >
                    <option value="tcp">tcp</option>
                    <option value="udp">udp</option>
                    <option value="quic">quic</option>
                    <option value="rdma">rdma</option>
                  </Select>
                </Field>
                <Field label="Application Protocol" required>
                  <Select
                    value={appProto}
                    onChange={(e) => {
                      const next = e.target.value as typeof appProto;
                      setAppProto(next);
                      if (next === 'http1' || next === 'http2') setTransport('tcp');
                      if (next === 'http3') setTransport('quic');
                    }}
                  >
                    <option value="http1">http1</option>
                    <option value="http2">http2</option>
                    <option value="http3">http3</option>
                    <option value="grpc">grpc</option>
                    <option value="raw">raw</option>
                  </Select>
                </Field>
                <div className="flex items-end pb-1.5">
                  <label className="flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC]">
                    <Switch checked={enabled} onChange={setEnabled} label="Upstream Enabled" />
                    <span>Enabled</span>
                  </label>
                </div>
              </div>

              {appProto !== 'raw' && (
                <div className="flex items-center gap-4 pt-1 border-t border-[#DCE1E7]/60 dark:border-[#2C3235]">
                  <span className="text-[11.5px] font-medium text-slate-500 dark:text-[#8E95A5]">
                    Upstream Streaming:
                  </span>
                  <label className="flex items-center gap-1.5 text-xs">
                    <input
                      type="checkbox"
                      checked={streamClient}
                      onChange={(e) => setStreamClient(e.target.checked)}
                    />
                    <span>client</span>
                  </label>
                  <label className="flex items-center gap-1.5 text-xs">
                    <input
                      type="checkbox"
                      checked={streamServer}
                      onChange={(e) => setStreamServer(e.target.checked)}
                    />
                    <span>server</span>
                  </label>
                </div>
              )}
            </SectionCard>

            {mode === 'endpoints' ? (
              <SectionCard
                title="Physical Endpoints"
                badge="REQUIRED"
                description="Explicit backend socket addresses and positive routing weights."
                actions={
                  <Button
                    type="button"
                    size="sm"
                    onClick={() => setEndpoints((prev) => [...prev, { address: '', weight: 100 }])}
                  >
                    <Plus className="w-3 h-3" /> Add Endpoint
                  </Button>
                }
              >
                <div className="space-y-2">
                  {endpoints.map((ep, idx) => (
                    <div key={idx} className="grid grid-cols-[1fr_110px_auto] gap-2 items-center">
                      <Input
                        className="mono"
                        value={ep.address}
                        placeholder="10.0.1.10:8080"
                        onChange={(e) =>
                          setEndpoints((prev) =>
                            prev.map((x, i) => (i === idx ? { ...x, address: e.target.value } : x)),
                          )
                        }
                      />
                      <Input
                        type="number"
                        className="mono"
                        min={1}
                        value={ep.weight}
                        placeholder="weight"
                        onChange={(e) =>
                          setEndpoints((prev) =>
                            prev.map((x, i) =>
                              i === idx ? { ...x, weight: Number(e.target.value) || 0 } : x,
                            ),
                          )
                        }
                      />
                      {endpoints.length > 1 ? (
                        <Button
                          type="button"
                          size="sm"
                          variant="danger"
                          onClick={() => setEndpoints((prev) => prev.filter((_, i) => i !== idx))}
                        >
                          <Trash2 className="w-3 h-3" />
                        </Button>
                      ) : (
                        <span className="w-7" />
                      )}
                    </div>
                  ))}
                </div>
              </SectionCard>
            ) : (
              <SectionCard
                title="DNS Target & Resolver"
                badge="REQUIRED"
                description="Explicit DNS hostname, port, resolver mode, and refresh interval."
              >
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                  <Field label="Target Host" required>
                    <Input
                      className="mono"
                      value={dns.host}
                      onChange={(e) => setDns((p) => ({ ...p, host: e.target.value }))}
                      placeholder="api.internal.svc"
                    />
                  </Field>
                  <Field label="Target Port" hint="1–65535" required>
                    <NumInput
                      value={dns.port}
                      min={1}
                      max={65535}
                      onChange={(port) => setDns((p) => ({ ...p, port }))}
                    />
                  </Field>
                  <Field label="Resolver Mode" required>
                    <Select
                      value={dns.resolver_mode}
                      onChange={(e) =>
                        setDns((p) => ({ ...p, resolver_mode: e.target.value as 'system' | 'custom' }))
                      }
                    >
                      <option value="system">system (/etc/resolv.conf)</option>
                      <option value="custom">custom nameservers</option>
                    </Select>
                  </Field>
                  <Field label="Refresh Interval" hint="ms" required>
                    <NumInput
                      value={dns.refresh_interval_ms}
                      onChange={(refresh_interval_ms) =>
                        setDns((p) => ({ ...p, refresh_interval_ms }))
                      }
                    />
                  </Field>
                </div>
                {dns.resolver_mode === 'custom' && (
                  <Field label="Custom Nameservers" hint="comma-separated host:port" required>
                    <Input
                      className="mono"
                      value={dns.nameservers}
                      onChange={(e) => setDns((p) => ({ ...p, nameservers: e.target.value }))}
                      placeholder="1.1.1.1:53, 8.8.8.8:53"
                    />
                  </Field>
                )}
              </SectionCard>
            )}

            <SectionCard
              title="Timeouts"
              badge="REQUIRED"
              description="All three upstream timeouts are mandatory (> 0 ms, zero silent fallbacks)."
            >
              <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                <Field label="Connect Timeout" hint="ms" required>
                  <NumInput
                    value={timeouts.connect_ms}
                    onChange={(connect_ms) => setTimeouts((p) => ({ ...p, connect_ms }))}
                  />
                </Field>
                <Field label="Idle Timeout" hint="ms" required>
                  <NumInput
                    value={timeouts.idle_ms}
                    onChange={(idle_ms) => setTimeouts((p) => ({ ...p, idle_ms }))}
                  />
                </Field>
                <Field label="Request Timeout" hint="ms" required>
                  <NumInput
                    value={timeouts.request_ms}
                    onChange={(request_ms) => setTimeouts((p) => ({ ...p, request_ms }))}
                  />
                </Field>
              </div>
            </SectionCard>

            <SectionCard
              title="Connection Pool"
              badge="REQUIRED"
              description="Sharded lock-free upstream pool sizing and connection lifecycle boundaries."
            >
              <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                <Field label="Concurrency Shards" hint="shards" required>
                  <NumInput
                    value={pool.concurrency_shards}
                    onChange={(concurrency_shards) => setPool((p) => ({ ...p, concurrency_shards }))}
                  />
                </Field>
                <Field label="Max Idle Per Key" hint="conns" required>
                  <NumInput
                    value={pool.max_idle_per_key}
                    onChange={(max_idle_per_key) => setPool((p) => ({ ...p, max_idle_per_key }))}
                  />
                </Field>
                <Field label="Max Concurrent Streams" hint="H2/H3" required>
                  <NumInput
                    value={pool.max_concurrent_streams}
                    onChange={(max_concurrent_streams) =>
                      setPool((p) => ({ ...p, max_concurrent_streams }))
                    }
                  />
                </Field>
                <Field label="Pool Idle Timeout" hint="ms" required>
                  <NumInput
                    value={pool.idle_timeout_ms}
                    onChange={(idle_timeout_ms) => setPool((p) => ({ ...p, idle_timeout_ms }))}
                  />
                </Field>
                <Field label="Max Connection Lifetime" hint="ms" required>
                  <NumInput
                    value={pool.max_lifetime_ms}
                    onChange={(max_lifetime_ms) => setPool((p) => ({ ...p, max_lifetime_ms }))}
                  />
                </Field>
              </div>
            </SectionCard>

            {appProto !== 'raw' && (
              <SectionCard
                title="Proxy Buffering"
                badge="REQUIRED"
                description="Explicit request/response buffer limits for L7 upstream forwarding."
              >
                <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                  <div className="flex items-end pb-1.5">
                    <label className="flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC]">
                      <Switch
                        checked={buffer.proxy_buffering}
                        onChange={(proxy_buffering) => setBuffer((p) => ({ ...p, proxy_buffering }))}
                        label="Proxy Buffering"
                      />
                      <span>Proxy Buffering</span>
                    </label>
                  </div>
                  <Field label="Proxy Buffer Size" hint="bytes" required>
                    <NumInput
                      value={buffer.proxy_buffer_size}
                      onChange={(proxy_buffer_size) =>
                        setBuffer((p) => ({ ...p, proxy_buffer_size }))
                      }
                    />
                  </Field>
                  <Field label="Client Body Buffer Size" hint="bytes" required>
                    <NumInput
                      value={buffer.client_body_buffer_size}
                      onChange={(client_body_buffer_size) =>
                        setBuffer((p) => ({ ...p, client_body_buffer_size }))
                      }
                    />
                  </Field>
                  <Field label="Max Body Size" hint="bytes" required>
                    <NumInput
                      value={buffer.max_body_size}
                      onChange={(max_body_size) => setBuffer((p) => ({ ...p, max_body_size }))}
                    />
                  </Field>
                  <Field label="Proxy Buffers Count" hint="buffers" required>
                    <NumInput
                      value={buffer.proxy_buffers_count}
                      onChange={(proxy_buffers_count) =>
                        setBuffer((p) => ({ ...p, proxy_buffers_count }))
                      }
                    />
                  </Field>
                  <Field label="Proxy Buffers Size" hint="bytes" required>
                    <NumInput
                      value={buffer.proxy_buffers_size}
                      onChange={(proxy_buffers_size) =>
                        setBuffer((p) => ({ ...p, proxy_buffers_size }))
                      }
                    />
                  </Field>
                </div>
              </SectionCard>
            )}

            <SectionCard
              title="Health Checks (Passive & Active)"
              badge="REQUIRED"
              description="Both passive ejection and active probe policies must be explicitly declared."
            >
              <div className="space-y-3">
                <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] p-3 space-y-2.5">
                  <div className="flex items-center justify-between">
                    <span className="text-xs font-semibold text-[#24292E] dark:text-[#F0F2F5]">
                      Passive Health Tracking (Circuit Breaker)
                    </span>
                    <Switch
                      checked={health.passive_enabled}
                      onChange={(passive_enabled) => setHealth((p) => ({ ...p, passive_enabled }))}
                      label="Enable Passive Health Check"
                    />
                  </div>
                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                    <Field label="Max Consecutive Failures" hint="count" required>
                      <NumInput
                        value={health.passive_max_failures}
                        onChange={(passive_max_failures) =>
                          setHealth((p) => ({ ...p, passive_max_failures }))
                        }
                      />
                    </Field>
                    <Field label="Ejection Cooldown" hint="ms" required>
                      <NumInput
                        value={health.passive_cooldown_ms}
                        onChange={(passive_cooldown_ms) =>
                          setHealth((p) => ({ ...p, passive_cooldown_ms }))
                        }
                      />
                    </Field>
                  </div>
                </div>

                <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] p-3 space-y-2.5">
                  <div className="flex items-center justify-between">
                    <span className="text-xs font-semibold text-[#24292E] dark:text-[#F0F2F5]">
                      Active Health Probing
                    </span>
                    <Switch
                      checked={health.active_enabled}
                      onChange={(active_enabled) => setHealth((p) => ({ ...p, active_enabled }))}
                      label="Enable Active Health Check"
                    />
                  </div>
                  <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                    <Field label="Check Type" required>
                      <Select
                        value={health.active_check_type}
                        onChange={(e) =>
                          setHealth((p) => ({
                            ...p,
                            active_check_type: e.target.value as 'http' | 'tcp',
                          }))
                        }
                      >
                        <option value="http">http</option>
                        <option value="tcp">tcp</option>
                      </Select>
                    </Field>
                    <Field label="Probe Interval" hint="ms" required>
                      <NumInput
                        value={health.active_interval_ms}
                        onChange={(active_interval_ms) =>
                          setHealth((p) => ({ ...p, active_interval_ms }))
                        }
                      />
                    </Field>
                    <Field label="Probe Timeout" hint="ms" required>
                      <NumInput
                        value={health.active_timeout_ms}
                        onChange={(active_timeout_ms) =>
                          setHealth((p) => ({ ...p, active_timeout_ms }))
                        }
                      />
                    </Field>
                    <Field label="Unhealthy Threshold" hint="fails" required>
                      <NumInput
                        value={health.active_unhealthy_threshold}
                        onChange={(active_unhealthy_threshold) =>
                          setHealth((p) => ({ ...p, active_unhealthy_threshold }))
                        }
                      />
                    </Field>
                    <Field label="Healthy Threshold" hint="passes" required>
                      <NumInput
                        value={health.active_healthy_threshold}
                        onChange={(active_healthy_threshold) =>
                          setHealth((p) => ({ ...p, active_healthy_threshold }))
                        }
                      />
                    </Field>
                    {health.active_check_type === 'http' && (
                      <>
                        <Field label="Probe Path" hint="starts with /" required>
                          <Input
                            className="mono"
                            value={health.active_path}
                            onChange={(e) => setHealth((p) => ({ ...p, active_path: e.target.value }))}
                            placeholder="/healthz"
                          />
                        </Field>
                        <div className="sm:col-span-3">
                          <Field label="Expected HTTP Statuses" hint="comma-separated" required>
                            <Input
                              className="mono"
                              value={health.active_expected_statuses}
                              onChange={(e) =>
                                setHealth((p) => ({
                                  ...p,
                                  active_expected_statuses: e.target.value,
                                }))
                              }
                              placeholder="200, 204"
                            />
                          </Field>
                        </div>
                      </>
                    )}
                  </div>
                </div>
              </div>
            </SectionCard>

            <SectionCard
              title="Upstream TLS / mTLS"
              badge={tls.enabled ? 'ENABLED' : 'PLAIN'}
              badgeTone={tls.enabled ? 'blue' : 'neutral'}
              description="Enable TLS encryption and optional client-certificate mTLS towards backend endpoints."
              actions={
                <Switch
                  checked={tls.enabled}
                  onChange={(en) => setTls((p) => ({ ...p, enabled: en }))}
                  label="Enable Upstream TLS"
                />
              }
            >
              {tls.enabled && (
                <div className="space-y-3">
                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                    <Field label="SNI Hostnames" hint="comma-separated" required>
                      <Input
                        className="mono"
                        value={tls.sni}
                        onChange={(e) => setTls((p) => ({ ...p, sni: e.target.value }))}
                        placeholder="backend.internal.local"
                      />
                    </Field>
                    <Field label="ALPN Protocols" hint="comma-separated" required>
                      <Input
                        className="mono"
                        value={tls.alpn}
                        onChange={(e) => setTls((p) => ({ ...p, alpn: e.target.value }))}
                        placeholder="h2, http/1.1"
                      />
                    </Field>
                  </div>
                  <div className="flex flex-wrap items-center gap-5">
                    <span className="text-xs font-medium text-slate-500 dark:text-[#8E95A5]">
                      TLS Versions:
                    </span>
                    <label className="flex items-center gap-1.5 text-xs">
                      <input
                        type="checkbox"
                        checked={tls.tls12}
                        onChange={(e) => setTls((p) => ({ ...p, tls12: e.target.checked }))}
                      />
                      <span>tls1.2</span>
                    </label>
                    <label className="flex items-center gap-1.5 text-xs">
                      <input
                        type="checkbox"
                        checked={tls.tls13}
                        onChange={(e) => setTls((p) => ({ ...p, tls13: e.target.checked }))}
                      />
                      <span>tls1.3</span>
                    </label>
                    <label className="flex items-center gap-2 text-xs ml-auto">
                      <Switch
                        checked={tls.insecure_skip_verify}
                        onChange={(insecure_skip_verify) =>
                          setTls((p) => ({ ...p, insecure_skip_verify }))
                        }
                        label="Insecure Skip Verify"
                      />
                      <span>Insecure Skip Verify</span>
                    </label>
                  </div>
                  <Field label="CA Bundle PEM" hint="optional">
                    <Textarea
                      rows={3}
                      className="mono text-[11.5px]"
                      value={tls.ca_pem}
                      onChange={(e) => setTls((p) => ({ ...p, ca_pem: e.target.value }))}
                      placeholder="-----BEGIN CERTIFICATE-----"
                    />
                  </Field>
                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                    <Field label="mTLS Client Cert PEM" hint="optional">
                      <Textarea
                        rows={3}
                        className="mono text-[11.5px]"
                        value={tls.client_cert_pem}
                        onChange={(e) => setTls((p) => ({ ...p, client_cert_pem: e.target.value }))}
                        placeholder="-----BEGIN CERTIFICATE-----"
                      />
                    </Field>
                    <Field label="mTLS Client Key PEM" hint="optional">
                      <Textarea
                        rows={3}
                        className="mono text-[11.5px]"
                        value={tls.client_key_pem}
                        onChange={(e) => setTls((p) => ({ ...p, client_key_pem: e.target.value }))}
                        placeholder="-----BEGIN PRIVATE KEY-----"
                      />
                    </Field>
                  </div>
                </div>
              )}
            </SectionCard>
          </div>
        )}
      </Drawer>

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
