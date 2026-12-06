import { useEffect, useMemo, useState } from 'react';
import { toast } from 'sonner';
import { Code2, GitCommitHorizontal, Plus, Pencil, Sliders, Trash2 } from 'lucide-react';
import { apiRequest, formatRelativeTime } from '../../api/client';
import type { Listener, ListResponse, Plugin, Route, Upstream } from '../../api/types';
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
  sortRows,
  type SortState,
} from '../../components/ui';

function num(raw: unknown, fallback: number): number {
  const n = typeof raw === 'number' ? raw : Number(raw);
  return Number.isFinite(n) && n > 0 ? n : fallback;
}

function SectionCard({
  title,
  badge,
  description,
  children,
}: {
  title: string;
  badge?: string;
  description?: string;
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
        {badge && <Badge tone="amber">{badge}</Badge>}
      </div>
      {children}
    </div>
  );
}

export function RoutesPage() {
  const { can } = useAuth();
  const canWrite = can('routes:write');
  const canCommit = can('changes:commit');
  const [items, setItems] = useState<Route[]>([]);
  const [commitMessage, setCommitMessage] = useState('');
  const [search, setSearch] = useState('');
  const [sort, setSort] = useState<SortState | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<Route | null>(null);
  const [listeners, setListeners] = useState<Listener[]>([]);
  const [upstreams, setUpstreams] = useState<Upstream[]>([]);
  const [plugins, setPlugins] = useState<Plugin[]>([]);

  const [drawerOpen, setDrawerOpen] = useState(false);
  const [drawerTab, setDrawerTab] = useState<'form' | 'preview'>('form');
  const [editing, setEditing] = useState<Route | null>(null);
  const [saving, setSaving] = useState(false);

  const [id, setId] = useState('');
  const [kind, setKind] = useState<'l7' | 'l4'>('l7');
  const [listenerId, setListenerId] = useState('');
  const [upstreamId, setUpstreamId] = useState('');
  const [host, setHost] = useState('');
  const [path, setPath] = useState('');
  const [pathPrefix, setPathPrefix] = useState('/');
  const [l4Proto, setL4Proto] = useState<'tcp' | 'udp'>('tcp');
  const [preRoute, setPreRoute] = useState<string[]>([]);
  const [preUpstream, setPreUpstream] = useState<string[]>([]);
  const [postResponse, setPostResponse] = useState<string[]>([]);
  const [downstreamIdleMs, setDownstreamIdleMs] = useState(60_000);
  const [affinityType, setAffinityType] = useState<'client_ip' | 'token'>('client_ip');
  const [affinityOffset, setAffinityOffset] = useState(0);
  const [affinityLen, setAffinityLen] = useState(8);
  const [enabled, setEnabled] = useState(true);

  const load = async () => {
    try {
      const [rRes, lRes, uRes, pRes] = await Promise.all([
        apiRequest<ListResponse<Route>>('/api/v1/routes?limit=500'),
        apiRequest<ListResponse<Listener>>('/api/v1/listeners?limit=500'),
        apiRequest<ListResponse<Upstream>>('/api/v1/upstreams?limit=500'),
        apiRequest<ListResponse<Plugin>>('/api/v1/plugins?limit=500'),
      ]);
      setItems(rRes.items);
      setListeners(lRes.items);
      setUpstreams(uRes.items);
      setPlugins(pRes.items);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load routes');
    }
  };

  useEffect(() => {
    void load();
  }, []);

  const openCreate = () => {
    setEditing(null);
    setDrawerTab('form');
    setId('');
    setKind('l7');
    setListenerId(listeners[0]?.id ?? '');
    setUpstreamId(upstreams[0]?.id ?? '');
    setHost('');
    setPath('');
    setPathPrefix('/');
    setL4Proto('tcp');
    setPreRoute([]);
    setPreUpstream([]);
    setPostResponse([]);
    setDownstreamIdleMs(60_000);
    setAffinityType('client_ip');
    setAffinityOffset(0);
    setAffinityLen(8);
    setEnabled(true);
    setDrawerOpen(true);
  };

  const openEdit = (item: Route) => {
    setEditing(item);
    setDrawerTab('form');
    setId(item.id);
    setKind(item.kind);
    setListenerId(item.listener_id);
    setUpstreamId(item.upstream_id);
    setHost(item.match?.host ?? '');
    setPath(item.match?.path ?? '');
    setPathPrefix(item.match?.path_prefix ?? '');
    setL4Proto(item.match?.protocol === 'udp' ? 'udp' : 'tcp');
    setPreRoute(item.plugins?.pre_route ?? []);
    setPreUpstream(item.plugins?.pre_upstream ?? []);
    setPostResponse(item.plugins?.post_response ?? []);

    const to = (item.timeouts ?? {}) as Record<string, unknown>;
    setDownstreamIdleMs(num(to.downstream_idle_ms, 60_000));

    const aff = (item.session_affinity ?? {}) as Record<string, unknown>;
    setAffinityType(aff.type === 'token' ? 'token' : 'client_ip');
    setAffinityOffset(typeof aff.offset === 'number' && aff.offset >= 0 ? aff.offset : 0);
    setAffinityLen(num(aff.len, 8));

    setEnabled(item.enabled);
    setDrawerOpen(true);
  };

  const toggleItem = (list: string[], setList: (v: string[]) => void, val: string) => {
    setList(list.includes(val) ? list.filter((x) => x !== val) : [...list, val]);
  };

  const payload = useMemo(() => {
    const match =
      kind === 'l7'
        ? {
            ...(host.trim() ? { host: host.trim() } : {}),
            ...(path.trim() ? { path: path.trim() } : {}),
            ...(pathPrefix.trim() ? { path_prefix: pathPrefix.trim() } : {}),
          }
        : { protocol: l4Proto };

    return {
      id: id.trim(),
      kind,
      listener_id: listenerId,
      upstream_id: upstreamId,
      match,
      timeouts: {
        downstream_idle_ms: downstreamIdleMs,
      },
      session_affinity:
        kind === 'l4' && l4Proto === 'udp'
          ? {
              type: affinityType,
              offset: affinityType === 'token' ? affinityOffset : 0,
              len: affinityType === 'token' ? affinityLen : 8,
            }
          : null,
      plugins:
        kind === 'l7'
          ? { pre_route: preRoute, pre_upstream: preUpstream, post_response: postResponse }
          : {},
      enabled,
    };
  }, [
    id,
    kind,
    listenerId,
    upstreamId,
    host,
    path,
    pathPrefix,
    l4Proto,
    downstreamIdleMs,
    affinityType,
    affinityOffset,
    affinityLen,
    preRoute,
    preUpstream,
    postResponse,
    enabled,
  ]);

  const save = async () => {
    setSaving(true);
    try {
      const targetId = editing ? editing.id : payload.id || 'route';
      if (editing) {
        await apiRequest(`/api/v1/routes/${encodeURIComponent(editing.id)}`, {
          method: 'PUT',
          body: payload,
          etag: `"${editing.version}"`,
        });
      } else {
        await apiRequest('/api/v1/routes', { method: 'POST', body: payload });
      }
      if (canCommit) {
        const msg = commitMessage.trim() || `routes: ${editing ? 'update' : 'add'} ${targetId}`;
        await apiRequest('/api/v1/changes/commits', {
          method: 'POST',
          body: { message: msg, mode: 'merge', payload: { routes: [payload] } },
        });
        toast.success(`Committed route ${targetId} ("${msg}")`);
      } else {
        toast.success(`${editing ? 'Updated' : 'Created'} draft route ${targetId}`);
      }
      setDrawerOpen(false);
      setCommitMessage('');
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to commit route');
    } finally {
      setSaving(false);
    }
  };

  const confirmRemove = async () => {
    if (!deleteTarget) return;
    try {
      await apiRequest(`/api/v1/routes/${encodeURIComponent(deleteTarget.id)}`, { method: 'DELETE' });
      toast.success(`Deleted ${deleteTarget.id}`);
      setDeleteTarget(null);
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete route');
    }
  };

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    const list = items.filter(
      (i) =>
        !q ||
        i.id.toLowerCase().includes(q) ||
        i.listener_id.toLowerCase().includes(q) ||
        i.upstream_id.toLowerCase().includes(q),
    );
    return sortRows(list, sort, {
      id: (i) => i.id,
      kind: (i) => i.kind,
      binding: (i) => `${i.listener_id}->${i.upstream_id}`,
      match: (i) =>
        i.kind === 'l4'
          ? (i.match?.protocol ?? '')
          : [i.match?.host, i.match?.path, i.match?.path_prefix].filter(Boolean).join(' '),
      idle: (i) => Number((i.timeouts as { downstream_idle_ms?: number })?.downstream_idle_ms ?? 0),
      plugins: (i) =>
        (i.plugins?.pre_route?.length ?? 0) +
        (i.plugins?.pre_upstream?.length ?? 0) +
        (i.plugins?.post_response?.length ?? 0),
      status: (i) => i.enabled,
      updated: (i) => Date.parse(i.updated_at),
    });
  }, [items, search, sort]);

  const byPhase = (phase: Plugin['phase']) => plugins.filter((p) => p.phase === phase);

  return (
    <div className="space-y-4">
      <PageHeader
        title="Routes"
        subtitle="Connect Listeners to Upstreams with explicit match rules, timeouts, UDP affinity, and 3-phase plugin chains."
        badge={<Badge tone="neutral">{items.length} total</Badge>}
        actions={
          canWrite && (
            <Button variant="primary" onClick={openCreate}>
              <Plus className="w-3.5 h-3.5" /> New Route
            </Button>
          )
        }
      />

      <Panel
        title="Routing Table"
        actions={
          <Input
            className="w-56"
            placeholder="Filter by ID, listener, upstream…"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
        }
      >
        {filtered.length === 0 ? (
          <EmptyState title="No routes configured" description="Attach an upstream to a listener via a route." />
        ) : (
          <Table
            sort={sort}
            onSort={setSort}
            headers={[
              { label: 'ID', sortKey: 'id' },
              { label: 'Kind', sortKey: 'kind' },
              { label: 'Listener → Upstream', sortKey: 'binding' },
              { label: 'Match', sortKey: 'match' },
              { label: 'Idle Timeout', sortKey: 'idle' },
              { label: 'Plugins', sortKey: 'plugins' },
              { label: 'Status', sortKey: 'status' },
              { label: 'Updated', sortKey: 'updated' },
              'Actions',
            ]}
          >
            {filtered.map((item) => {
              const plugCount =
                (item.plugins?.pre_route?.length ?? 0) +
                (item.plugins?.pre_upstream?.length ?? 0) +
                (item.plugins?.post_response?.length ?? 0);
              const idleMs = (item.timeouts as { downstream_idle_ms?: number })?.downstream_idle_ms;
              return (
                <tr key={item.id} className="hover:bg-slate-50 dark:hover:bg-[#22252B]/60">
                  <td className="py-2.5 px-3 mono font-medium text-slate-900 dark:text-[#f0f2f5]">
                    {item.id}
                  </td>
                  <td className="py-2.5 px-3">
                    <Badge tone={item.kind === 'l7' ? 'blue' : 'purple'}>{item.kind.toUpperCase()}</Badge>
                  </td>
                  <td className="py-2.5 px-3 mono text-[12px]">
                    {item.listener_id} → {item.upstream_id}
                  </td>
                  <td className="py-2.5 px-3 mono text-[12px]">
                    {item.kind === 'l4'
                      ? `proto=${item.match?.protocol ?? 'tcp'}`
                      : [
                          item.match?.host && `host=${item.match.host}`,
                          item.match?.path && `path=${item.match.path}`,
                          item.match?.path_prefix && `prefix=${item.match.path_prefix}`,
                        ]
                          .filter(Boolean)
                          .join(' ')}
                  </td>
                  <td className="py-2.5 px-3 mono text-[12px]">
                    {idleMs ? `${idleMs} ms` : 'unset'}
                  </td>
                  <td className="py-2.5 px-3">
                    <Badge tone={plugCount > 0 ? 'amber' : 'neutral'}>{plugCount} attached</Badge>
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
              );
            })}
          </Table>
        )}
      </Panel>

      <Drawer
        open={drawerOpen}
        title={editing ? `Edit Route: ${editing.id}` : 'New Route'}
        subtitle="Explicit route bindings, match rules, downstream idle timeout, and phased plugin pipelines."
        width="max-w-3xl"
        onClose={() => setDrawerOpen(false)}
        footer={
          <div className="flex flex-wrap items-center justify-between gap-2 w-full">
            {canCommit ? (
              <Input
                className="flex-1 min-w-[200px] text-xs"
                value={commitMessage}
                onChange={(e) => setCommitMessage(e.target.value)}
                placeholder={`routes: ${editing ? 'update' : 'add'} ${id.trim() || 'route'}`}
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
            <SectionCard title="Route Binding" badge="REQUIRED">
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                <Field label="Route ID" hint="slug" required>
                  <Input
                    value={id}
                    onChange={(e) => setId(e.target.value)}
                    disabled={Boolean(editing)}
                    placeholder="api-v1"
                  />
                </Field>
                <Field label="Kind" required>
                  <Select value={kind} onChange={(e) => setKind(e.target.value as 'l7' | 'l4')}>
                    <option value="l7">l7 (HTTP / gRPC)</option>
                    <option value="l4">l4 (Raw TCP / UDP)</option>
                  </Select>
                </Field>
                <Field label="Listener" required>
                  <Select value={listenerId} onChange={(e) => setListenerId(e.target.value)}>
                    <option value="">Select listener…</option>
                    {listeners.map((l) => (
                      <option key={l.id} value={l.id}>
                        {l.id} ({l.address} · {l.application_protocol})
                      </option>
                    ))}
                  </Select>
                </Field>
                <Field label="Upstream" required>
                  <Select value={upstreamId} onChange={(e) => setUpstreamId(e.target.value)}>
                    <option value="">Select upstream…</option>
                    {upstreams.map((u) => (
                      <option key={u.id} value={u.id}>
                        {u.id} ({u.application_protocol})
                      </option>
                    ))}
                  </Select>
                </Field>
              </div>
              <div className="pt-1 border-t border-[#DCE1E7]/60 dark:border-[#2C3235]">
                <label className="flex items-center gap-2 text-xs text-[#24292E] dark:text-[#CCCCDC]">
                  <Switch checked={enabled} onChange={setEnabled} label="Route Enabled" />
                  <span>Enabled</span>
                </label>
              </div>
            </SectionCard>

            <SectionCard
              title="Match Rules"
              badge="REQUIRED"
              description={
                kind === 'l7'
                  ? 'Declare at least one host, exact path, or path prefix rule.'
                  : 'Explicit L4 transport protocol matching.'
              }
            >
              {kind === 'l7' ? (
                <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                  <Field label="Host" hint="e.g. api.velda.io">
                    <Input
                      className="mono"
                      value={host}
                      onChange={(e) => setHost(e.target.value)}
                      placeholder="api.velda.io"
                    />
                  </Field>
                  <Field label="Exact Path" hint="starts with /">
                    <Input
                      className="mono"
                      value={path}
                      onChange={(e) => setPath(e.target.value)}
                      placeholder="/healthz"
                    />
                  </Field>
                  <Field label="Path Prefix" hint="starts with /">
                    <Input
                      className="mono"
                      value={pathPrefix}
                      onChange={(e) => setPathPrefix(e.target.value)}
                      placeholder="/v1/"
                    />
                  </Field>
                </div>
              ) : (
                <Field label="L4 Protocol" required>
                  <Select
                    value={l4Proto}
                    onChange={(e) => setL4Proto(e.target.value as 'tcp' | 'udp')}
                  >
                    <option value="tcp">tcp</option>
                    <option value="udp">udp</option>
                  </Select>
                </Field>
              )}
            </SectionCard>

            <SectionCard
              title="Route Timeouts"
              badge="REQUIRED"
              description="Explicit downstream idle timeout applied to this route (> 0 ms)."
            >
              <Field label="Downstream Idle Timeout (downstream_idle_ms)" hint="ms" required>
                <Input
                  type="number"
                  className="mono"
                  min={1}
                  value={downstreamIdleMs}
                  onChange={(e) => setDownstreamIdleMs(e.target.value === '' ? 0 : Number(e.target.value))}
                />
              </Field>
            </SectionCard>

            {kind === 'l4' && l4Proto === 'udp' && (
              <SectionCard
                title="UDP Session Affinity"
                badge="REQUIRED"
                description="Explicit datagram session pinning strategy for L4 UDP routes."
              >
                <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                  <Field label="Affinity Type" required>
                    <Select
                      value={affinityType}
                      onChange={(e) => setAffinityType(e.target.value as 'client_ip' | 'token')}
                    >
                      <option value="client_ip">client_ip (5-tuple)</option>
                      <option value="token">token (datagram payload slice)</option>
                    </Select>
                  </Field>
                  {affinityType === 'token' && (
                    <>
                      <Field label="Byte Offset" hint="0–65534" required>
                        <Input
                          type="number"
                          className="mono"
                          min={0}
                          max={65534}
                          value={affinityOffset}
                          onChange={(e) => setAffinityOffset(Number(e.target.value) || 0)}
                        />
                      </Field>
                      <Field label="Token Length" hint="1–16 bytes" required>
                        <Input
                          type="number"
                          className="mono"
                          min={1}
                          max={16}
                          value={affinityLen}
                          onChange={(e) => setAffinityLen(Number(e.target.value) || 0)}
                        />
                      </Field>
                    </>
                  )}
                </div>
              </SectionCard>
            )}

            {kind === 'l7' && (
              <SectionCard
                title="Phased Plugin Pipeline"
                description="Attach ordered L7 plugins to pre_route, pre_upstream, and post_response phases."
              >
                <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                  {(
                    [
                      ['pre_route', preRoute, setPreRoute],
                      ['pre_upstream', preUpstream, setPreUpstream],
                      ['post_response', postResponse, setPostResponse],
                    ] as const
                  ).map(([phase, selected, setter]) => (
                    <div
                      key={phase}
                      className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] p-2.5 space-y-1.5"
                    >
                      <div className="text-[11px] font-semibold uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">
                        {phase}
                      </div>
                      {byPhase(phase).length === 0 ? (
                        <div className="text-[11px] text-slate-400">No {phase} plugins</div>
                      ) : (
                        byPhase(phase).map((p) => (
                          <label key={p.id} className="flex items-center gap-1.5 text-[12px] cursor-pointer">
                            <input
                              type="checkbox"
                              checked={selected.includes(p.id)}
                              onChange={() => toggleItem(selected, setter, p.id)}
                            />
                            <span className="mono truncate">{p.id}</span>
                          </label>
                        ))
                      )}
                    </div>
                  ))}
                </div>
              </SectionCard>
            )}
          </div>
        )}
      </Drawer>

      <ConfirmDialog
        open={Boolean(deleteTarget)}
        title="Delete Draft Route?"
        message={`Delete route "${deleteTarget?.id}" (${deleteTarget?.listener_id} → ${deleteTarget?.upstream_id}) from the Working Draft?`}
        confirmLabel="Delete Route"
        onCancel={() => setDeleteTarget(null)}
        onConfirm={() => void confirmRemove()}
      />
    </div>
  );
}
