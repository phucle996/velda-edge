import { useEffect, useState } from 'react';
import { useNavigate } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import {
  Activity,
  FileText,
  GitBranch,
  GitPullRequest,
  CheckCircle2,
  AlertTriangle,
  ShieldCheck,
  ShieldAlert,
  Server,
  RefreshCw,
} from 'lucide-react';
import { apiRequest, formatRelativeTime, shortHash } from '../../api/client';
import type {
  ChangeRequest,
  EdgeNodeStatus,
  FleetSummary,
  ListResponse,
  ObsConnection,
  Release,
  SyncStatus,
  TLSProfile,
} from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import { Badge, Button, PageHeader, Panel, StatCard, Table } from '../../components/ui';

interface DomainCounts {
  listeners: number;
  upstreams: number;
  routes: number;
  plugins: number;
  etps: number;
  tls: number;
}

export function OverviewPage() {
  const navigate = useNavigate();
  const { can } = useAuth();
  const { t } = useTranslation();
  const [counts, setCounts] = useState<DomainCounts>({
    listeners: 0,
    upstreams: 0,
    routes: 0,
    plugins: 0,
    etps: 0,
    tls: 0,
  });
  const [syncStatus, setSyncStatus] = useState<SyncStatus | null>(null);
  const [fleetNodes, setFleetNodes] = useState<EdgeNodeStatus[]>([]);
  const [fleetSummary, setFleetSummary] = useState<FleetSummary | null>(null);
  const [expiringCerts, setExpiringCerts] = useState<TLSProfile[]>([]);
  const [releases, setReleases] = useState<Release[]>([]);
  const [prs, setPRs] = useState<ChangeRequest[]>([]);
  const [validating, setValidating] = useState(false);
  const [liveTelemetry, setLiveTelemetry] = useState<{
    sourceName: string;
    rps: number;
    p95Ms: number;
    activeStreams: number;
    poolHitRate: number;
  } | null>(null);

  const loadLiveTelemetry = async () => {
    if (!can('observability:metrics:read')) return;
    try {
      const res = await apiRequest<ListResponse<ObsConnection>>('/api/v1/obs/connections?signal=metrics');
      const list = res.items ?? [];
      if (list.length === 0) return;
      const def = list.find((c) => c.is_default) ?? list[0];
      const end = Math.floor(Date.now() / 1000);
      const start = end - 300;
      const queryOne = async (expr: string) => {
        const r = await apiRequest<{ data?: { result?: { values: [number, string][] }[] } }>('/api/v1/obs/metrics/query', {
          method: 'POST',
          body: { connection_id: def.id, query: expr, start: String(start), end: String(end), step: '30s' },
        });
        const series = r.data?.result ?? [];
        let sum = 0;
        for (const s of series) {
          const last = s.values?.[s.values.length - 1];
          const v = last ? Number(last[1]) : 0;
          if (Number.isFinite(v)) sum += v;
        }
        return sum;
      };
      const [rps, p95Sec, streams, hits, misses] = await Promise.all([
        queryOne('sum(rate(velda_requests_total[2m]))').catch(() => 0),
        queryOne('histogram_quantile(0.95, sum by (le) (rate(velda_request_duration_seconds_bucket[2m])))').catch(() => 0),
        queryOne('sum(velda_active_streams)').catch(() => 0),
        queryOne('sum(rate(velda_pool_lease_hits_total[2m]))').catch(() => 0),
        queryOne('sum(rate(velda_pool_lease_misses_total[2m]))').catch(() => 0),
      ]);
      const hitRate = hits + misses > 0 ? (hits / (hits + misses)) * 100 : 0;
      setLiveTelemetry({
        sourceName: def.name,
        rps,
        p95Ms: p95Sec * 1000,
        activeStreams: streams,
        poolHitRate: hitRate,
      });
    } catch {
      // Optional live telemetry widget; silent when no Prometheus reachable
    }
  };

  const load = async () => {
    const emptyList = { items: [], total: 0 };
    try {
      const [lsn, ups, rts, plg, etps, tls, st, nodesRes, rels, prList] = await Promise.all([
        can('listeners:read') ? apiRequest<ListResponse<unknown>>('/api/v1/listeners?limit=1').catch(() => emptyList) : Promise.resolve(emptyList),
        can('upstreams:read') ? apiRequest<ListResponse<unknown>>('/api/v1/upstreams?limit=1').catch(() => emptyList) : Promise.resolve(emptyList),
        can('routes:read') ? apiRequest<ListResponse<unknown>>('/api/v1/routes?limit=1').catch(() => emptyList) : Promise.resolve(emptyList),
        can('plugins:read') ? apiRequest<ListResponse<unknown>>('/api/v1/plugins?limit=1').catch(() => emptyList) : Promise.resolve(emptyList),
        can('etp:read') ? apiRequest<ListResponse<unknown>>('/api/v1/etps?limit=1').catch(() => emptyList) : Promise.resolve(emptyList),
        can('tls:read') ? apiRequest<ListResponse<TLSProfile>>('/api/v1/tls?limit=200').catch(() => ({ items: [] as TLSProfile[], total: 0 })) : Promise.resolve({ items: [] as TLSProfile[], total: 0 }),
        can('releases:read') ? apiRequest<SyncStatus>('/api/v1/sync/status').catch(() => null) : Promise.resolve(null),
        can('releases:read')
          ? apiRequest<{ items: EdgeNodeStatus[]; summary: FleetSummary }>('/api/v1/sync/nodes').catch(() => null)
          : Promise.resolve(null),
        can('releases:read') ? apiRequest<ListResponse<Release>>('/api/v1/releases?limit=6').catch(() => ({ items: [] as Release[], total: 0 })) : Promise.resolve({ items: [] as Release[], total: 0 }),
        can('changes:read') ? apiRequest<ListResponse<ChangeRequest>>('/api/v1/changes/prs').catch(() => ({ items: [] as ChangeRequest[], total: 0 })) : Promise.resolve({ items: [] as ChangeRequest[], total: 0 }),
      ]);
      setCounts({
        listeners: lsn.total,
        upstreams: ups.total,
        routes: rts.total,
        plugins: plg.total,
        etps: etps.total,
        tls: tls.total,
      });
      setExpiringCerts(
        (tls.items ?? []).filter(
          (p) => p.enabled && p.cert_info && p.cert_info.status !== 'valid',
        ),
      );
      setSyncStatus(st);
      setFleetNodes(nodesRes?.items ?? []);
      setFleetSummary(nodesRes?.summary ?? st?.fleet ?? null);
      setReleases(rels.items);
      setPRs(prList.items.slice(0, 6));
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load dashboard');
    }
  };

  useEffect(() => {
    void load();
    void loadLiveTelemetry();
  }, []);

  const validateDraft = async () => {
    setValidating(true);
    try {
      const res = await apiRequest<{ valid: boolean; summary: string; config_hash: string }>(
        '/api/v1/sync/validate',
        { method: 'POST' }
      );
      toast.success(`Working draft valid (${res.summary})`);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Draft validation failed');
    } finally {
      setValidating(false);
    }
  };

  return (
    <div className="space-y-4">
      <PageHeader
        title={t('pages.overview.title')}
        subtitle={t('pages.overview.subtitle')}
        actions={
          <>
            <Button onClick={() => void load()}>
              <RefreshCw className="w-3.5 h-3.5" /> {t('common.refresh')}
            </Button>
            {can('config:validate') && (
              <Button onClick={() => void validateDraft()} disabled={validating}>
                <ShieldCheck className="w-3.5 h-3.5" /> Validate Draft
              </Button>
            )}
            {can('changes:read') && (
              <Button
                variant={syncStatus?.has_unpublished_changes ? 'primary' : 'secondary'}
                onClick={() =>
                  navigate(syncStatus?.has_unpublished_changes ? '/changes?openPr=1' : '/changes')
                }
              >
                <GitPullRequest className="w-3.5 h-3.5" />{' '}
                {syncStatus?.has_unpublished_changes ? t('pages.overview.openPr') : t('nav.changes')}
              </Button>
            )}
          </>
        }
      />

      {syncStatus?.has_unpublished_changes && (
        <div className="rounded-md border border-amber-500/35 bg-amber-500/10 px-4 py-3 flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-start gap-2.5">
            <AlertTriangle className="w-4 h-4 text-ember-400 shrink-0 mt-0.5" />
            <div>
              <div className="text-[13px] font-medium text-amber-900 dark:text-ember-400">
                Working Draft has unpublished changes
              </div>
              <div className="text-[12px] text-slate-600 dark:text-[#a6adc8]">
                {syncStatus.draft_validation_error
                  ? `Validation warning: ${syncStatus.draft_validation_error}`
                  : 'Edits are stored in the Working Draft only. Create, approve, and merge a PR to publish a new snapshot to velda-sync.'}
              </div>
            </div>
          </div>
          <Button variant="primary" size="sm" onClick={() => navigate('/changes?openPr=1')}>
            {t('pages.overview.reviewPublish')}
          </Button>
        </div>
      )}

      {expiringCerts.length > 0 && (
        <div
          className={`rounded-md border px-4 py-3 flex flex-wrap items-center justify-between gap-3 ${
            expiringCerts.some((c) => c.cert_info?.status === 'expired' || c.cert_info?.status === 'critical')
              ? 'border-rose-500/40 bg-rose-500/10'
              : 'border-amber-500/35 bg-amber-500/10'
          }`}
        >
          <div className="flex items-start gap-2.5">
            <ShieldAlert
              className={`w-4 h-4 shrink-0 mt-0.5 ${
                expiringCerts.some((c) => c.cert_info?.status === 'expired' || c.cert_info?.status === 'critical')
                  ? 'text-rose-500'
                  : 'text-ember-400'
              }`}
            />
            <div>
              <div className="text-[13px] font-medium text-slate-900 dark:text-[#f0f2f5]">
                TLS certificate expiry attention required ({expiringCerts.length})
              </div>
              <div className="text-[12px] text-slate-600 dark:text-[#a6adc8]">
                {expiringCerts
                  .map((c) =>
                    c.cert_info?.status === 'expired'
                      ? `${c.id} (expired)`
                      : `${c.id} (${c.cert_info?.days_remaining}d left)`,
                  )
                  .join(', ')}
              </div>
            </div>
          </div>
          <Button size="sm" onClick={() => navigate('/tls')}>
            Manage TLS
          </Button>
        </div>
      )}

      <div className="grid grid-cols-2 sm:grid-cols-3 lg:grid-cols-6 gap-3">
        <StatCard label="Listeners" value={counts.listeners} tone="blue" />
        <StatCard label="Upstreams" value={counts.upstreams} tone="blue" />
        <StatCard label="Routes" value={counts.routes} tone="green" />
        <StatCard label="Plugins" value={counts.plugins} tone="amber" />
        <StatCard label="ETPs" value={counts.etps} tone="neutral" />
        <StatCard label="TLS Profiles" value={counts.tls} tone="neutral" />
      </div>

      {liveTelemetry && (
        <Panel
          title={t('pages.overview.liveTelemetry')}
          subtitle={t('pages.overview.liveTelemetrySub', { source: liveTelemetry.sourceName })}
          actions={
            <div className="flex items-center gap-1.5">
              <Button size="sm" variant="ghost" onClick={() => navigate('/obs/metrics')}>
                <Activity className="w-3.5 h-3.5" /> {t('nav.metrics')}
              </Button>
              <Button size="sm" variant="ghost" onClick={() => navigate('/obs/logs')}>
                <FileText className="w-3.5 h-3.5" /> {t('nav.logs')}
              </Button>
              <Button size="sm" variant="ghost" onClick={() => navigate('/obs/tracing')}>
                <GitBranch className="w-3.5 h-3.5" /> {t('nav.tracing')}
              </Button>
            </div>
          }
        >
          <div className="grid grid-cols-2 lg:grid-cols-4 gap-3">
            <StatCard label="Edge RPS" value={`${liveTelemetry.rps.toFixed(1)} req/s`} tone="blue" />
            <StatCard
              label="P95 Latency"
              value={liveTelemetry.p95Ms > 0 ? `${liveTelemetry.p95Ms.toFixed(2)} ms` : '—'}
              tone="amber"
            />
            <StatCard label="Active Streams" value={Math.round(liveTelemetry.activeStreams)} tone="green" />
            <StatCard
              label="Pool Hit Rate"
              value={liveTelemetry.poolHitRate > 0 ? `${liveTelemetry.poolHitRate.toFixed(1)}%` : '—'}
              tone="neutral"
            />
          </div>
        </Panel>
      )}

      <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
        <Panel
          title="Active Published Release"
          subtitle="Served statelessly on dedicated Sync port via pre-compressed zstd/gzip + X-Velda-Config-Hash"
          actions={
            <Button size="sm" onClick={() => navigate('/releases')}>
              All Releases
            </Button>
          }
        >
          {syncStatus?.active_release ? (
            <div className="space-y-3">
              <div className="flex items-center justify-between">
                <div className="flex items-center gap-2">
                  <CheckCircle2 className="w-4 h-4 text-emerald-500" />
                  <span className="text-base font-semibold text-slate-900 dark:text-[#f0f2f5]">
                    Revision #{syncStatus.active_release.revision}
                  </span>
                  <Badge tone="green">ACTIVE</Badge>
                </div>
                <span className="text-[12px] text-slate-500 dark:text-[#8e95a5]">
                  {formatRelativeTime(syncStatus.active_release.created_at)}
                </span>
              </div>
              <div className="grid grid-cols-2 gap-2 text-[12px] bg-slate-50 dark:bg-[#111217] rounded p-3 border border-slate-200 dark:border-gf-border">
                <div>
                  <div className="text-[11px] text-slate-500 dark:text-[#8e95a5]">Config Hash</div>
                  <div className="mono text-slate-800 dark:text-[#f0f2f5]">
                    {shortHash(syncStatus.active_release.config_hash, 20)}
                  </div>
                </div>
                <div>
                  <div className="text-[11px] text-slate-500 dark:text-[#8e95a5]">Published By</div>
                  <div className="mono text-slate-800 dark:text-[#f0f2f5]">
                    {syncStatus.active_release.created_by}
                  </div>
                </div>
                <div className="col-span-2">
                  <div className="text-[11px] text-slate-500 dark:text-[#8e95a5]">Summary</div>
                  <div className="text-slate-800 dark:text-[#f0f2f5]">
                    {syncStatus.active_release.summary}
                  </div>
                </div>
              </div>
            </div>
          ) : (
            <div className="py-6 text-center text-slate-500 dark:text-[#8e95a5] text-[12.5px]">
              No release published yet. Configure your 6 domains and merge a Change Request.
            </div>
          )}
        </Panel>

        <Panel
          title="Recent Change Requests (PRs)"
          subtitle="All production releases pass through PR review & merge"
          actions={
            <Button size="sm" onClick={() => navigate('/changes')}>
              Manage PRs
            </Button>
          }
        >
          {prs.length === 0 ? (
            <div className="py-6 text-center text-slate-500 dark:text-[#8e95a5] text-[12.5px]">
              No change requests opened yet.
            </div>
          ) : (
            <Table headers={['Title', 'Status', 'Author', 'When']}>
              {prs.map((pr) => (
                <tr key={pr.id} className="hover:bg-slate-50 dark:hover:bg-gf-elevated/60">
                  <td className="py-2 px-3 font-medium text-slate-900 dark:text-[#f0f2f5]">
                    {pr.title}
                  </td>
                  <td className="py-2 px-3">
                    <Badge
                      tone={
                        pr.status === 'merged'
                          ? 'green'
                          : pr.status === 'approved'
                            ? 'blue'
                            : pr.status === 'rejected'
                              ? 'red'
                              : 'amber'
                      }
                    >
                      {pr.status}
                    </Badge>
                  </td>
                  <td className="py-2 px-3 mono text-[12px]">{pr.author_name}</td>
                  <td className="py-2 px-3 text-slate-500 dark:text-[#8e95a5]">
                    {formatRelativeTime(pr.created_at)}
                  </td>
                </tr>
              ))}
            </Table>
          )}
        </Panel>
      </div>

      {can('releases:read') && (
        <Panel
          title="Connected Edge Nodes (Fleet)"
          subtitle="Live Data Plane convergence reported by velda-sync polls"
          actions={
            fleetSummary ? (
              <div className="flex flex-wrap items-center gap-1.5">
                <Badge tone="green">{fleetSummary.synced} synced</Badge>
                {fleetSummary.drifted > 0 && <Badge tone="amber">{fleetSummary.drifted} drifted</Badge>}
                {fleetSummary.errored > 0 && <Badge tone="red">{fleetSummary.errored} error</Badge>}
                {fleetSummary.stale > 0 && <Badge tone="neutral">{fleetSummary.stale} stale</Badge>}
              </div>
            ) : undefined
          }
        >
          {fleetNodes.length === 0 ? (
            <div className="py-5 text-center text-slate-500 dark:text-[#8e95a5] text-[12.5px] flex items-center justify-center gap-2">
              <Server className="w-4 h-4 opacity-60" />
              No velda-sync nodes have polled this Control Plane yet.
            </div>
          ) : (
            <Table headers={['Node ID', 'Remote IP', 'Applied / Target', 'State', 'Last Seen', 'Last Error']}>
              {fleetNodes.map((node) => (
                <tr key={node.node_id} className="hover:bg-slate-50 dark:hover:bg-gf-elevated/60">
                  <td className="py-2 px-3 mono font-medium text-slate-900 dark:text-[#f0f2f5]">
                    {node.node_id}
                  </td>
                  <td className="py-2 px-3 mono text-[12px] text-slate-600 dark:text-[#a6adc8]">
                    {node.remote_ip}
                  </td>
                  <td className="py-2 px-3 mono text-[12px]">
                    #{node.applied_revision} / #{node.target_revision}
                  </td>
                  <td className="py-2 px-3">
                    <Badge
                      tone={
                        node.state === 'synced'
                          ? 'green'
                          : node.state === 'drifted'
                            ? 'amber'
                            : node.state === 'error'
                              ? 'red'
                              : 'neutral'
                      }
                    >
                      {node.state}
                    </Badge>
                  </td>
                  <td className="py-2 px-3 text-slate-500 dark:text-[#8e95a5]">
                    {formatRelativeTime(node.last_seen_at)}
                  </td>
                  <td
                    className="py-2 px-3 text-[12px] text-rose-600 dark:text-rose-400 max-w-xs truncate"
                    title={node.last_error || undefined}
                  >
                    {node.last_error || <span className="text-slate-400">—</span>}
                  </td>
                </tr>
              ))}
            </Table>
          )}
        </Panel>
      )}

      <Panel title="Recent Releases">
        {releases.length === 0 ? (
          <div className="py-6 text-center text-slate-500 dark:text-[#8e95a5] text-[12.5px]">
            No releases recorded yet.
          </div>
        ) : (
          <Table headers={['Revision', 'Config Hash', 'Summary', 'Published By', 'Created']}>
            {releases.map((r) => (
              <tr key={r.revision} className="hover:bg-slate-50 dark:hover:bg-gf-elevated/60">
                <td className="py-2 px-3 mono font-medium">
                  #{r.revision}{' '}
                  {r.is_active && (
                    <Badge tone="green" className="ml-1">
                      active
                    </Badge>
                  )}
                </td>
                <td className="py-2 px-3 mono text-[12px]">{shortHash(r.config_hash, 16)}</td>
                <td className="py-2 px-3">{r.summary}</td>
                <td className="py-2 px-3 mono text-[12px]">{r.created_by}</td>
                <td className="py-2 px-3 text-slate-500 dark:text-[#8e95a5]">
                  {formatRelativeTime(r.created_at)}
                </td>
              </tr>
            ))}
          </Table>
        )}
      </Panel>
    </div>
  );
}
