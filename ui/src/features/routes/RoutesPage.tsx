import { useEffect, useState } from 'react';
import { toast } from 'sonner';
import { Plus, Pencil, Trash2 } from 'lucide-react';
import { apiRequest, formatRelativeTime } from '../../api/client';
import type { Listener, ListResponse, Plugin, Route, Upstream } from '../../api/types';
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

export function RoutesPage() {
  const { can } = useAuth();
  const canWrite = can('config:write');
  const [items, setItems] = useState<Route[]>([]);
  const [search, setSearch] = useState('');
  const [deleteTarget, setDeleteTarget] = useState<Route | null>(null);
  const [listeners, setListeners] = useState<Listener[]>([]);
  const [upstreams, setUpstreams] = useState<Upstream[]>([]);
  const [plugins, setPlugins] = useState<Plugin[]>([]);

  const [modalOpen, setModalOpen] = useState(false);
  const [editing, setEditing] = useState<Route | null>(null);

  const [id, setId] = useState('');
  const [kind, setKind] = useState<'l7' | 'l4'>('l7');
  const [listenerId, setListenerId] = useState('');
  const [upstreamId, setUpstreamId] = useState('');
  const [host, setHost] = useState('');
  const [path, setPath] = useState('');
  const [pathPrefix, setPathPrefix] = useState('/');
  const [l4Proto, setL4Proto] = useState('tcp');
  const [preRoute, setPreRoute] = useState<string[]>([]);
  const [preUpstream, setPreUpstream] = useState<string[]>([]);
  const [postResponse, setPostResponse] = useState<string[]>([]);
  const [timeoutsJson, setTimeoutsJson] = useState('{}');
  const [affinityJson, setAffinityJson] = useState('');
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
    setTimeoutsJson('{}');
    setAffinityJson('');
    setEnabled(true);
    setModalOpen(true);
  };

  const openEdit = (item: Route) => {
    setEditing(item);
    setId(item.id);
    setKind(item.kind);
    setListenerId(item.listener_id);
    setUpstreamId(item.upstream_id);
    setHost(item.match?.host ?? '');
    setPath(item.match?.path ?? '');
    setPathPrefix(item.match?.path_prefix ?? '');
    setL4Proto(item.match?.protocol ?? 'tcp');
    setPreRoute(item.plugins?.pre_route ?? []);
    setPreUpstream(item.plugins?.pre_upstream ?? []);
    setPostResponse(item.plugins?.post_response ?? []);
    setTimeoutsJson(JSON.stringify(item.timeouts ?? {}, null, 2));
    setAffinityJson(item.session_affinity ? JSON.stringify(item.session_affinity, null, 2) : '');
    setEnabled(item.enabled);
    setModalOpen(true);
  };

  const toggleItem = (list: string[], setList: (v: string[]) => void, val: string) => {
    setList(list.includes(val) ? list.filter((x) => x !== val) : [...list, val]);
  };

  const save = async () => {
    try {
      const match =
        kind === 'l7'
          ? {
              host: host.trim() || null,
              path: path.trim() || null,
              path_prefix: pathPrefix.trim() || null,
            }
          : { protocol: l4Proto };
      const body = {
        id: id.trim(),
        kind,
        listener_id: listenerId,
        upstream_id: upstreamId,
        match,
        timeouts: JSON.parse(timeoutsJson || '{}'),
        session_affinity: kind === 'l4' && affinityJson.trim() ? JSON.parse(affinityJson) : null,
        plugins:
          kind === 'l7'
            ? { pre_route: preRoute, pre_upstream: preUpstream, post_response: postResponse }
            : {},
        enabled,
      };
      if (editing) {
        await apiRequest(`/api/v1/routes/${encodeURIComponent(editing.id)}`, {
          method: 'PUT',
          body,
          etag: `"${editing.version}"`,
        });
        toast.success(`Updated draft route ${editing.id}`);
      } else {
        await apiRequest('/api/v1/routes', { method: 'POST', body });
        toast.success(`Created draft route ${body.id}`);
      }
      setModalOpen(false);
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to save route');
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

  const filtered = items.filter(
    (i) =>
      !search.trim() ||
      i.id.toLowerCase().includes(search.toLowerCase()) ||
      i.listener_id.toLowerCase().includes(search.toLowerCase()) ||
      i.upstream_id.toLowerCase().includes(search.toLowerCase()),
  );

  const byPhase = (phase: Plugin['phase']) => plugins.filter((p) => p.phase === phase);

  return (
    <div className="space-y-4">
      <PageHeader
        title="Routes"
        subtitle="Connect Listeners to Upstreams with L7 path/host matching and 3-phase plugin chains"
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
          <Table headers={['ID', 'Kind', 'Listener → Upstream', 'Match', 'Plugins', 'Status', 'Updated', 'Actions']}>
            {filtered.map((item) => {
              const plugCount =
                (item.plugins?.pre_route?.length ?? 0) +
                (item.plugins?.pre_upstream?.length ?? 0) +
                (item.plugins?.post_response?.length ?? 0);
              return (
                <tr key={item.id} className="hover:bg-slate-50 dark:hover:bg-gf-elevated/60">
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

      <Modal
        open={modalOpen}
        title={editing ? `Edit Route: ${editing.id}` : 'New Route'}
        onClose={() => setModalOpen(false)}
        width="max-w-3xl"
      >
        <div className="space-y-3.5">
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <Field label="Route ID">
              <Input value={id} onChange={(e) => setId(e.target.value)} disabled={Boolean(editing)} placeholder="api-v1" />
            </Field>
            <Field label="Kind">
              <Select value={kind} onChange={(e) => setKind(e.target.value as 'l7' | 'l4')}>
                <option value="l7">l7 (HTTP / gRPC)</option>
                <option value="l4">l4 (Raw TCP / UDP)</option>
              </Select>
            </Field>
            <Field label="Listener">
              <Select value={listenerId} onChange={(e) => setListenerId(e.target.value)}>
                <option value="">Select listener…</option>
                {listeners.map((l) => (
                  <option key={l.id} value={l.id}>
                    {l.id} ({l.address} · {l.application_protocol})
                  </option>
                ))}
              </Select>
            </Field>
            <Field label="Upstream">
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

          {kind === 'l7' ? (
            <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
              <Field label="Host" hint="optional">
                <Input value={host} onChange={(e) => setHost(e.target.value)} placeholder="api.velda.io" />
              </Field>
              <Field label="Exact Path" hint="starts with /">
                <Input value={path} onChange={(e) => setPath(e.target.value)} placeholder="/healthz" />
              </Field>
              <Field label="Path Prefix" hint="starts with /">
                <Input value={pathPrefix} onChange={(e) => setPathPrefix(e.target.value)} placeholder="/v1/" />
              </Field>
            </div>
          ) : (
            <Field label="L4 Protocol">
              <Select value={l4Proto} onChange={(e) => setL4Proto(e.target.value)}>
                <option value="tcp">tcp</option>
                <option value="udp">udp</option>
              </Select>
            </Field>
          )}

          {kind === 'l7' && (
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
                  className="rounded border border-slate-200 dark:border-gf-border p-2.5 space-y-1.5"
                >
                  <div className="text-[11px] font-semibold uppercase tracking-wider text-slate-500 dark:text-[#8e95a5]">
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
          )}

          <JsonEditor label="Timeouts (JSON)" value={timeoutsJson} onChange={setTimeoutsJson} rows={3} />
          {kind === 'l4' && (
            <JsonEditor
              label="UDP Session Affinity (JSON, optional)"
              value={affinityJson}
              onChange={setAffinityJson}
              rows={3}
            />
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
        title="Delete Draft Route?"
        message={`Delete route "${deleteTarget?.id}" (${deleteTarget?.listener_id} → ${deleteTarget?.upstream_id}) from the Working Draft?`}
        confirmLabel="Delete Route"
        onCancel={() => setDeleteTarget(null)}
        onConfirm={() => void confirmRemove()}
      />
    </div>
  );
}
