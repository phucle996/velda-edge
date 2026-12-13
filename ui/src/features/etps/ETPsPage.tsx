import { useEffect, useMemo, useState } from 'react';
import { useNavigate } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import {
  ArrowRight,
  ArrowRightLeft,
  Code2,
  Copy,
  KeyRound,
  Layers,
  Pencil,
  Plug,
  Plus,
  Search,
  Trash2,
} from 'lucide-react';
import { apiRequest, copyToClipboard, formatRelativeTime } from '../../api/client';
import type { ETP, ListResponse, User } from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import { JsonEditor } from '../../components/JsonEditor';
import {
  Badge,
  Button,
  CommitButton,
  ConfirmDialog,
  EmptyState,
  Field,
  Input,
  Modal,
  PageHeader,
  Panel,
  Select,
  TabBar,
  Table,
  sortRows,
  type SortState,
} from '../../components/ui';
import {
  DEFAULT_ETP_POOL,
  ETP_CATALOG,
  ETP_CATEGORIES,
  findEtpProvider,
  summarizeEtpEndpoint,
  type EtpCategory,
} from './catalog';

type HubTab = 'configured' | 'catalog';

function buildJsonTemplate(kind: string): string {
  const spec = findEtpProvider(kind) ?? ETP_CATALOG[0];
  return JSON.stringify(
    {
      id: `${spec.kind.replace(/_/g, '-')}-main`,
      kind: spec.kind,
      security: spec.defaultSecurity,
      pool: { ...DEFAULT_ETP_POOL },
      tls: spec.defaultSecurity === 'plain' ? null : { tls_version: 'auto', insecure_skip_verify: false },
      settings: { ...spec.defaultSettings },
      enabled: true,
    },
    null,
    2,
  );
}

export function ETPsPage() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const { user, can } = useAuth();
  const canWrite = can('etp:write');
  const canCommit = can('changes:commit');
  const canReadUsers = can('users:read');

  const [tab, setTab] = useState<HubTab>('configured');
  const [items, setItems] = useState<ETP[]>([]);
  const [visibleUsers, setVisibleUsers] = useState<User[]>([]);
  const [search, setSearch] = useState('');
  const [catalogSearch, setCatalogSearch] = useState('');
  const [categoryFilter, setCategoryFilter] = useState<'all' | EtpCategory>('all');
  const [sort, setSort] = useState<SortState | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<ETP | null>(null);
  const [transferTarget, setTransferTarget] = useState<ETP | null>(null);
  const [transferOwnerId, setTransferOwnerId] = useState('');
  const [transferring, setTransferring] = useState(false);
  const [rotatedCreds, setRotatedCreds] = useState<{
    id: string;
    connection_key: string;
    connection_secret: string;
  } | null>(null);
  const [rotatingId, setRotatingId] = useState<string | null>(null);
  const [rotateConfirmTarget, setRotateConfirmTarget] = useState<ETP | null>(null);

  // Create from JSON modal state
  const [jsonModalOpen, setJsonModalOpen] = useState(false);
  const [jsonTemplateKind, setJsonTemplateKind] = useState('redis');
  const [rawJson, setRawJson] = useState(() => buildJsonTemplate('redis'));
  const [jsonSaving, setJsonSaving] = useState(false);

  const load = async () => {
    try {
      const res = await apiRequest<ListResponse<ETP>>('/api/v1/etps?limit=500');
      setItems(res.items ?? []);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load ETP transports');
    }
  };

  useEffect(() => {
    void load();
    if (canReadUsers) {
      apiRequest<ListResponse<User>>('/api/v1/users')
        .then((res) => setVisibleUsers(res.items ?? []))
        .catch(() => {});
    }
  }, [canReadUsers]);

  const userNameById = useMemo(() => {
    const m = new Map<string, string>();
    for (const u of visibleUsers) {
      m.set(u.id, u.username);
    }
    return m;
  }, [visibleUsers]);

  const transferableUsers = useMemo(() => {
    const list = visibleUsers.filter((u) => u.id === user?.id || u.manageable);
    if (user && !list.some((u) => u.id === user.id)) {
      list.unshift({
        id: user.id,
        username: user.username,
        role: user.role,
        enabled: true,
        manageable: false,
      } as User);
    }
    return list;
  }, [visibleUsers, user]);

  const ownerLabel = (ownerId?: string) => {
    if (!ownerId) return 'system';
    if (user && ownerId === user.id) return `${user.username} (you)`;
    return userNameById.get(ownerId) ?? `${ownerId.slice(0, 8)}…`;
  };

  const confirmRemove = async () => {
    if (!deleteTarget) return;
    try {
      await apiRequest(`/api/v1/etps/${encodeURIComponent(deleteTarget.id)}`, { method: 'DELETE' });
      toast.success(`Deleted ETP ${deleteTarget.id}`);
      setDeleteTarget(null);
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete ETP');
    }
  };

  const rotateKey = async (item: ETP) => {
    setRotatingId(item.id);
    try {
      const res = await apiRequest<{
        id: string;
        connection_key: string;
        connection_secret: string;
      }>(`/api/v1/etps/${encodeURIComponent(item.id)}/rotate-key`, { method: 'POST' });
      setRotateConfirmTarget(null);
      setRotatedCreds(res);
      toast.success(`Rotated ETP credentials for ${item.id}`);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to rotate ETP credentials');
    } finally {
      setRotatingId(null);
    }
  };

  const submitTransfer = async () => {
    if (!transferTarget || !transferOwnerId) return;
    setTransferring(true);
    try {
      await apiRequest(`/api/v1/etps/${encodeURIComponent(transferTarget.id)}/transfer`, {
        method: 'POST',
        body: { owner_id: transferOwnerId },
      });
      toast.success(`Transferred ownership of ${transferTarget.id}`);
      setTransferTarget(null);
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to transfer ownership');
    } finally {
      setTransferring(false);
    }
  };

  const commitFromJson = async (message: string) => {
    let parsed: Record<string, unknown>;
    try {
      parsed = JSON.parse(rawJson) as Record<string, unknown>;
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Invalid JSON syntax');
      return;
    }
    const id = typeof parsed.id === 'string' ? parsed.id.trim() : '';
    const kind = typeof parsed.kind === 'string' ? parsed.kind.trim() : '';
    if (!id || !kind) {
      toast.error('JSON must include non-empty "id" and "kind" fields');
      return;
    }

    setJsonSaving(true);
    try {
      const existing = items.find((i) => i.id === id);
      const msg = message.trim() || `etp: ${existing ? 'update' : 'add'} ${id}`;
      const headers = { 'X-Commit-Message': msg };
      if (existing) {
        await apiRequest(`/api/v1/etps/${encodeURIComponent(id)}`, {
          method: 'PUT',
          body: parsed,
          etag: `"${existing.version}"`,
          headers,
        });
        toast.success(`Committed ETP ${id} ("${msg}")`);
      } else {
        const created = await apiRequest<{
          id?: string;
          connection_key?: string;
          connection_secret?: string;
        }>('/api/v1/etps', { method: 'POST', body: parsed, headers });
        toast.success(`Committed ETP ${id} ("${msg}")`);
        if (created?.connection_key && created?.connection_secret) {
          setRotatedCreds({
            id: created.id || id,
            connection_key: created.connection_key,
            connection_secret: created.connection_secret,
          });
        }
      }
      setJsonModalOpen(false);
      window.dispatchEvent(new Event('velda:draft-changed'));
      await load();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to commit ETP from JSON');
    } finally {
      setJsonSaving(false);
    }
  };

  const filteredConfigured = useMemo(() => {
    const q = search.trim().toLowerCase();
    const list = items.filter((i) => {
      if (!q) return true;
      const spec = findEtpProvider(i.kind);
      return (
        i.id.toLowerCase().includes(q) ||
        i.kind.toLowerCase().includes(q) ||
        (spec?.name.toLowerCase().includes(q) ?? false) ||
        (spec?.category.toLowerCase().includes(q) ?? false) ||
        summarizeEtpEndpoint(i.kind, i.settings).toLowerCase().includes(q)
      );
    });
    return sortRows(list, sort, {
      id: (i) => i.id,
      kind: (i) => i.kind,
      security: (i) => i.security,
      status: (i) => i.enabled,
      updated: (i) => Date.parse(i.updated_at),
    });
  }, [items, search, sort]);

  const filteredCatalog = useMemo(() => {
    const q = catalogSearch.trim().toLowerCase();
    return ETP_CATALOG.filter((p) => {
      if (categoryFilter !== 'all' && p.category !== categoryFilter) return false;
      if (!q) return true;
      return (
        p.name.toLowerCase().includes(q) ||
        p.kind.toLowerCase().includes(q) ||
        p.tagline.toLowerCase().includes(q) ||
        p.tags.some((t) => t.toLowerCase().includes(q))
      );
    });
  }, [catalogSearch, categoryFilter]);

  return (
    <div className="space-y-4">
      <PageHeader
        title={t('pages.etps.title')}
        subtitle={t('pages.etps.subtitle')}
        badge={<Badge tone="neutral">{t('common.configured', { count: items.length })}</Badge>}
        actions={
          canWrite && (
            <Button
              variant="secondary"
              onClick={() => {
                setRawJson(buildJsonTemplate(jsonTemplateKind));
                setJsonModalOpen(true);
              }}
            >
              <Code2 className="w-3.5 h-3.5" /> Create from JSON
            </Button>
          )
        }
      />

      <TabBar<HubTab>
        active={tab}
        onChange={setTab}
        tabs={[
          { key: 'configured', label: 'Configured Transports', icon: Plug, count: items.length },
          { key: 'catalog', label: 'Add New Transport', icon: Layers, count: ETP_CATALOG.length },
        ]}
      />

      {tab === 'configured' ? (
        <Panel
          title="Data Plane Transports"
          subtitle="Click any transport to inspect or edit its dedicated provider settings, pool, TLS, or raw JSON"
          actions={
            <div className="relative">
              <Search className="w-3.5 h-3.5 text-slate-400 absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
              <Input
                className="w-60 pl-8"
                placeholder="Filter by ID, provider, host…"
                value={search}
                onChange={(e) => setSearch(e.target.value)}
              />
            </div>
          }
        >
          {filteredConfigured.length === 0 ? (
            <EmptyState
              icon={<Plug className="w-5 h-5" />}
              title="No ETP transports configured"
              description={`Add a transport from the ${ETP_CATALOG.length}-provider catalog or paste a raw ETP JSON definition.`}
              action={
                canWrite && (
                  <Button variant="primary" onClick={() => setTab('catalog')}>
                    <Plus className="w-3.5 h-3.5" /> Browse Provider Catalog
                  </Button>
                )
              }
            />
          ) : (
            <Table
              sort={sort}
              onSort={setSort}
              headers={[
                { label: 'Transport', sortKey: 'id' },
                { label: 'Provider', sortKey: 'kind' },
                'Endpoint',
                'Owner',
                { label: 'Security', sortKey: 'security' },
                'Pool',
                { label: 'Status', sortKey: 'status' },
                { label: 'Updated', sortKey: 'updated' },
                'Actions',
              ]}
            >
              {filteredConfigured.map((item) => {
                const spec = findEtpProvider(item.kind);
                const prewarm = item.pool?.prewarm ?? DEFAULT_ETP_POOL.prewarm;
                return (
                  <tr
                    key={item.id}
                    onClick={() => navigate(`/etps/${encodeURIComponent(item.id)}`)}
                    className="hover:bg-slate-50 dark:hover:bg-gf-elevated/60 cursor-pointer"
                  >
                    <td className="py-2.5 px-2.5 align-middle">
                      <div className="flex items-center gap-2">
                        <div className="w-7 h-7 rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#1E222A] p-1 flex items-center justify-center shrink-0">
                          {spec ? (
                            <img src={spec.iconUrl} alt={spec.name} className="w-full h-full object-contain" />
                          ) : (
                            <Plug className="w-3.5 h-3.5 text-slate-400" />
                          )}
                        </div>
                        <span className="mono font-medium text-slate-900 dark:text-[#f0f2f5] max-w-[150px] truncate" title={item.id}>
                          {item.id}
                        </span>
                      </div>
                    </td>
                    <td className="py-2.5 px-2.5 align-middle">
                      <div className="flex flex-col max-w-[160px]">
                        <span className="text-[12.5px] font-medium text-[#24292E] dark:text-[#E6E9F0] truncate">
                          {spec?.name ?? item.kind}
                        </span>
                        <span className="text-[10.5px] text-slate-400 dark:text-[#7D8596] mono truncate">
                          {item.kind} · {spec?.category ?? 'External'}
                        </span>
                      </div>
                    </td>
                    <td
                      className="py-2 px-2 align-middle mono text-[11.5px] text-slate-600 dark:text-[#A5AEBE] max-w-[140px] truncate"
                      title={summarizeEtpEndpoint(item.kind, item.settings)}
                    >
                      {summarizeEtpEndpoint(item.kind, item.settings)}
                    </td>
                    <td className="py-2 px-2 align-middle whitespace-nowrap">
                      <Badge tone={user && item.owner_id === user.id ? 'blue' : 'neutral'}>
                        {ownerLabel(item.owner_id)}
                      </Badge>
                    </td>
                    <td className="py-2 px-2 align-middle whitespace-nowrap">
                      <Badge
                        tone={
                          item.security === 'mtls'
                            ? 'purple'
                            : item.security === 'tls' || item.security === 'start_tls'
                              ? 'green'
                              : 'neutral'
                        }
                      >
                        {item.security}
                      </Badge>
                    </td>
                    <td
                      className="py-2 px-2 align-middle mono text-[11.5px] text-slate-500 dark:text-[#8E95A5] whitespace-nowrap"
                      title={`64 keep-alive slots per L3 lane (⌈cores/8⌉/L3) · ${prewarm} prewarmed/lane`}
                    >
                      64/L · w{String(prewarm)}
                    </td>
                    <td className="py-2 px-2 align-middle whitespace-nowrap">
                      <div className="flex items-center gap-1">
                        <Badge tone={item.enabled ? 'green' : 'red'}>
                          {item.enabled ? 'enabled' : 'disabled'}
                        </Badge>
                        {item.staged && <Badge tone="amber">staged</Badge>}
                      </div>
                    </td>
                    <td className="py-2 px-2 align-middle text-[11.5px] text-slate-500 dark:text-[#8e95a5] whitespace-nowrap">
                      {formatRelativeTime(item.updated_at)}
                    </td>
                    <td
                      className="py-2 px-2 align-middle whitespace-nowrap"
                      onClick={(e) => e.stopPropagation()}
                    >
                      {canWrite && (
                        <div className="flex items-center gap-1">
                          <Button
                            size="sm"
                            onClick={() => setRotateConfirmTarget(item)}
                            disabled={Boolean(item.staged) || rotatingId === item.id}
                            title={
                              item.staged
                                ? 'Merge PR to publish this ETP before rotating credentials'
                                : item.connection_key
                                  ? `Rotate connection key (${item.connection_key})`
                                  : 'Generate & rotate connection key'
                            }
                            aria-label={`Rotate key ${item.id}`}
                          >
                            <KeyRound className="w-3 h-3" />
                          </Button>
                          {transferableUsers.some((u) => u.id !== item.owner_id) && (
                            <Button
                              size="sm"
                              disabled={Boolean(item.staged)}
                              onClick={() => {
                                setTransferTarget(item);
                                setTransferOwnerId(item.owner_id || user?.id || transferableUsers[0]?.id || '');
                              }}
                              title={
                                item.staged
                                  ? 'Merge PR to publish this ETP before transferring ownership'
                                  : 'Transfer ownership'
                              }
                              aria-label={`Transfer ${item.id}`}
                            >
                              <ArrowRightLeft className="w-3 h-3" />
                            </Button>
                          )}
                          <Button
                            size="sm"
                            onClick={() => navigate(`/etps/${encodeURIComponent(item.id)}`)}
                            title="Configure transport"
                            aria-label={`Configure ${item.id}`}
                          >
                            <Pencil className="w-3 h-3" />
                          </Button>
                          <Button
                            size="sm"
                            variant="danger"
                            onClick={() => setDeleteTarget(item)}
                            title="Delete transport"
                            aria-label={`Delete ${item.id}`}
                          >
                            <Trash2 className="w-3 h-3" />
                          </Button>
                        </div>
                      )}
                    </td>
                  </tr>
                );
              })}
            </Table>
          )}
        </Panel>
      ) : (
        <div className="space-y-4">
          {/* Catalog Search + Category Filter Bar */}
          <div className="flex flex-wrap items-center justify-between gap-3 rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] p-3">
            <div className="flex flex-wrap items-center gap-1.5">
              <button
                type="button"
                onClick={() => setCategoryFilter('all')}
                className={`px-2.5 py-1 rounded text-xs font-medium transition-colors cursor-pointer ${
                  categoryFilter === 'all'
                    ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white'
                    : 'bg-slate-100 dark:bg-[#141619] text-slate-600 dark:text-[#8E95A5] hover:text-slate-900 dark:hover:text-[#F0F2F5]'
                }`}
              >
                All ({ETP_CATALOG.length})
              </button>
              {ETP_CATEGORIES.map((cat) => {
                const count = ETP_CATALOG.filter((p) => p.category === cat).length;
                return (
                  <button
                    key={cat}
                    type="button"
                    onClick={() => setCategoryFilter(cat)}
                    className={`px-2.5 py-1 rounded text-xs font-medium transition-colors cursor-pointer ${
                      categoryFilter === cat
                        ? 'bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] text-white'
                        : 'bg-slate-100 dark:bg-[#141619] text-slate-600 dark:text-[#8E95A5] hover:text-slate-900 dark:hover:text-[#F0F2F5]'
                    }`}
                  >
                    {cat} ({count})
                  </button>
                );
              })}
            </div>

            <div className="relative">
              <Search className="w-3.5 h-3.5 text-slate-400 absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
              <Input
                className="w-60 pl-8"
                placeholder={`Search ${ETP_CATALOG.length} providers…`}
                value={catalogSearch}
                onChange={(e) => setCatalogSearch(e.target.value)}
              />
            </div>
          </div>

          {/* Grafana-style Provider Card Grid */}
          <div className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-3.5">
            {filteredCatalog.map((p) => (
              <button
                key={p.kind}
                type="button"
                onClick={() => navigate(`/etps/new/${encodeURIComponent(p.kind)}`)}
                className="group text-left rounded-lg border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] hover:border-[var(--velda-accent)] dark:hover:border-[var(--velda-accent-dark)] p-4 transition-all cursor-pointer flex flex-col justify-between gap-3"
              >
                <div className="space-y-2.5">
                  <div className="flex items-start justify-between gap-3">
                    <div className="flex items-center gap-3 min-w-0">
                      <div className="w-10 h-10 rounded-lg border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#1E222A] p-2 flex items-center justify-center shrink-0">
                        <img src={p.iconUrl} alt={p.name} className="w-full h-full object-contain" />
                      </div>
                      <div className="min-w-0">
                        <div className="text-[14px] font-semibold text-[#24292E] dark:text-[#F0F2F5] group-hover:text-[var(--velda-accent)] dark:group-hover:text-[var(--velda-accent-dark)] transition-colors truncate">
                          {p.name}
                        </div>
                        <div className="text-[11px] mono text-slate-400 dark:text-[#7D8596]">{p.category}</div>
                      </div>
                    </div>
                    <ArrowRight className="w-4 h-4 text-slate-300 dark:text-[#464D5B] group-hover:text-[var(--velda-accent)] dark:group-hover:text-[var(--velda-accent-dark)] group-hover:translate-x-0.5 transition-all shrink-0 mt-1" />
                  </div>
                  <p className="text-xs text-slate-600 dark:text-[#9DA5B4] leading-relaxed line-clamp-2">
                    {p.description}
                  </p>
                </div>

                <div className="flex flex-wrap items-center gap-1.5 pt-2 border-t border-slate-100 dark:border-[#242830]">
                  <Badge tone="blue">{p.kind}</Badge>
                  {p.tags.map((t) => (
                    <Badge key={t} tone="neutral">
                      {t}
                    </Badge>
                  ))}
                </div>
              </button>
            ))}
          </div>
        </div>
      )}

      {/* Create ETP from JSON Modal */}
      <Modal
        open={jsonModalOpen}
        title="Create ETP from JSON"
        subtitle="Paste or customize a complete ETP JSON object and commit directly"
        onClose={() => setJsonModalOpen(false)}
        width="max-w-3xl"
      >
        <div className="space-y-3.5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <Field label="Load Provider Starter Template">
              <Select
                className="w-64"
                value={jsonTemplateKind}
                onChange={(e) => {
                  const k = e.target.value;
                  setJsonTemplateKind(k);
                  setRawJson(buildJsonTemplate(k));
                }}
              >
                {ETP_CATALOG.map((p) => (
                  <option key={p.kind} value={p.kind}>
                    {p.name} — {p.kind}
                  </option>
                ))}
              </Select>
            </Field>
          </div>

          <JsonEditor label="ETP JSON Payload" value={rawJson} onChange={setRawJson} rows={16} />

          <div className="flex justify-end gap-2 pt-2">
            <Button onClick={() => setJsonModalOpen(false)} disabled={jsonSaving}>
              Cancel
            </Button>
            <CommitButton
              canCommit={canCommit}
              loading={jsonSaving}
              defaultMessage={`etp: add ${jsonTemplateKind.replace(/_/g, '-')}-main`}
              onCommit={(msg) => void commitFromJson(msg)}
            />
          </div>
        </div>
      </Modal>

      <Modal
        open={Boolean(rotatedCreds)}
        onClose={() => setRotatedCreds(null)}
        title={`ETP Connection Credentials — ${rotatedCreds?.id ?? ''}`}
      >
        {rotatedCreds && (
          <div className="space-y-3 text-xs">
            <p className="text-slate-600 dark:text-[#A5AEBE]">
              Copy <span className="mono font-medium">connection_secret</span> now — it is shown once and used to
              authenticate &amp; unseal this ETP for standalone / dev runs.
            </p>
            <Field label="Connection Key (public ID)">
              <div className="flex items-center gap-2">
                <Input readOnly value={rotatedCreds.connection_key} className="mono" />
                <Button
                  size="sm"
                  onClick={async () => {
                    const ok = await copyToClipboard(rotatedCreds.connection_key);
                    if (ok) toast.success('Copied connection_key');
                    else toast.error('Copy failed — select and copy manually');
                  }}
                >
                  <Copy className="w-3.5 h-3.5" />
                </Button>
              </div>
            </Field>
            <Field label="Connection Secret (shown once)">
              <div className="flex items-center gap-2">
                <Input readOnly value={rotatedCreds.connection_secret} className="mono" />
                <Button
                  size="sm"
                  onClick={async () => {
                    const ok = await copyToClipboard(rotatedCreds.connection_secret);
                    if (ok) toast.success('Copied connection_secret');
                    else toast.error('Copy failed — select and copy manually');
                  }}
                >
                  <Copy className="w-3.5 h-3.5" />
                </Button>
              </div>
            </Field>
            <Field label="velda-pack Link Command (replace host:port with your ETP Listener)">
              <div className="flex items-center gap-2">
                <Input
                  readOnly
                  value={`velda-pack link "velda://${rotatedCreds.connection_key}:${rotatedCreds.connection_secret}@${window.location.hostname}:9443/${rotatedCreds.id}"`}
                  className="mono"
                />
                <Button
                  size="sm"
                  onClick={async () => {
                    const cmd = `velda-pack link "velda://${rotatedCreds.connection_key}:${rotatedCreds.connection_secret}@${window.location.hostname}:9443/${rotatedCreds.id}"`;
                    const ok = await copyToClipboard(cmd);
                    if (ok) toast.success('Copied velda-pack link command');
                    else toast.error('Copy failed — select and copy manually');
                  }}
                >
                  <Copy className="w-3.5 h-3.5" />
                </Button>
              </div>
            </Field>
            <div className="flex justify-end pt-2">
              <Button variant="primary" onClick={() => setRotatedCreds(null)}>
                Done
              </Button>
            </div>
          </div>
        )}
      </Modal>

      <Modal
        open={Boolean(transferTarget)}
        onClose={() => setTransferTarget(null)}
        title={`Transfer Ownership — ${transferTarget?.id ?? ''}`}
        subtitle="Assign this ETP to yourself or a subordinate team member. Peers and superiors remain isolated."
      >
        {transferTarget && (
          <div className="space-y-3.5 text-xs">
            <Field label="New Owner">
              <Select
                value={transferOwnerId}
                onChange={(e) => setTransferOwnerId(e.target.value)}
              >
                {transferableUsers.map((u) => (
                  <option key={u.id} value={u.id}>
                    {u.username}
                    {u.id === user?.id ? ' (you)' : ''}
                    {u.role ? ` — ${u.role}` : ''}
                  </option>
                ))}
              </Select>
            </Field>
            <div className="flex justify-end gap-2 pt-2">
              <Button onClick={() => setTransferTarget(null)} disabled={transferring}>
                Cancel
              </Button>
              <Button
                variant="primary"
                onClick={() => void submitTransfer()}
                disabled={transferring || !transferOwnerId || transferOwnerId === transferTarget.owner_id}
              >
                {transferring ? 'Transferring…' : 'Transfer Ownership'}
              </Button>
            </div>
          </div>
        )}
      </Modal>

      <ConfirmDialog
        open={Boolean(rotateConfirmTarget)}
        title={`Rotate Credentials — ${rotateConfirmTarget?.id ?? ''}?`}
        message={`This immediately invalidates the active connection key & secret for "${rotateConfirmTarget?.id}" and publishes a new live Release to Data Plane nodes. Any standalone clients using the old secret will lose access until updated.`}
        confirmLabel="Rotate & Publish"
        danger={false}
        busy={Boolean(rotateConfirmTarget && rotatingId === rotateConfirmTarget.id)}
        onCancel={() => setRotateConfirmTarget(null)}
        onConfirm={() => {
          if (rotateConfirmTarget) void rotateKey(rotateConfirmTarget);
        }}
      />

      <ConfirmDialog
        open={Boolean(deleteTarget)}
        title="Delete ETP Transport?"
        message={`Delete ETP "${deleteTarget?.id}" (${deleteTarget?.kind}) from the Working Draft?`}
        confirmLabel="Delete ETP"
        onCancel={() => setDeleteTarget(null)}
        onConfirm={() => void confirmRemove()}
      />
    </div>
  );
}
