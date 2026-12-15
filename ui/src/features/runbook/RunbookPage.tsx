import { useEffect, useMemo, useState } from 'react';
import { useNavigate, useSearchParams } from 'react-router-dom';
import { toast } from 'sonner';
import {
  Activity,
  AlertTriangle,
  Check,
  CheckSquare,
  ChevronDown,
  ChevronRight,
  Copy,
  ExternalLink,
  KeyRound,
  Search,
  ShieldCheck,
  Square,
} from 'lucide-react';
import compilePublishGraphImg from '../../assets/runbook/compile-publish-graph.webp';
import requestPipelineImg from '../../assets/runbook/request-pipeline.webp';
import { apiRequest, copyToClipboard } from '../../api/client';
import type { ListResponse, PluginCatalogEntry } from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import { Badge, Button, PageHeader, Panel, TabBar, Table } from '../../components/ui';
import { ETP_CATALOG, ETP_CATEGORIES, type EtpCategory } from '../etps/catalog';
import { phaseTone, type PluginPhase } from '../plugins/catalog/types';
import {
  DOMAIN_SCHEMAS,
  ENV_VARS_CP,
  ENV_VARS_EDGE,
  ENV_VARS_SYNC,
  INCIDENT_PLAYBOOKS,
  LB_ALGORITHMS,
  PLUGIN_INVARIANTS,
  PROD_CHECKLIST,
  PROMETHEUS_METRICS,
  SYSTEM_ROLES,
  type EnvVarDoc,
} from './data';
import {
  EXAMPLE_E2E_BUNDLE,
  LISTENER_EXAMPLES,
  ROUTE_EXAMPLE_L4,
  ROUTE_EXAMPLE_L7,
  TLS_EXAMPLE_MTLS,
  UPSTREAM_EXAMPLES,
  buildEtpExample,
  buildPluginGuide,
} from './examples';

type RunbookTab =
  | 'overview'
  | 'ingress'
  | 'routing'
  | 'plugins'
  | 'etps'
  | 'governance'
  | 'operations';

const VALID_TABS: RunbookTab[] = [
  'overview',
  'ingress',
  'routing',
  'plugins',
  'etps',
  'governance',
  'operations',
];

function CodeBlock({ title, code }: { title?: string; code: string }) {
  const [copied, setCopied] = useState(false);
  const handleCopy = async () => {
    const ok = await copyToClipboard(code);
    if (ok) {
      setCopied(true);
      toast.success('Copied to clipboard');
      setTimeout(() => setCopied(false), 1500);
    }
  };
  return (
    <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-[#F8FAFC] dark:bg-[#0D0E12] overflow-hidden">
      {title && (
        <div className="flex items-center justify-between gap-2 px-3 py-1.5 border-b border-[#DCE1E7] dark:border-[#2C3235] bg-slate-100/80 dark:bg-[#141619]">
          <span className="text-[11px] font-medium mono text-slate-600 dark:text-[#8E95A5] truncate">{title}</span>
          <button
            type="button"
            onClick={() => void handleCopy()}
            className="inline-flex items-center gap-1 text-[11px] text-slate-500 hover:text-slate-900 dark:text-[#8E95A5] dark:hover:text-[#F0F2F5] shrink-0 cursor-pointer"
          >
            {copied ? <Check className="w-3 h-3 text-emerald-500" /> : <Copy className="w-3 h-3" />}
            {copied ? 'Copied' : 'Copy'}
          </button>
        </div>
      )}
      <pre className="p-3 text-[11.5px] leading-relaxed mono text-slate-800 dark:text-[#D8DEE9] overflow-x-auto">
        {code}
      </pre>
    </div>
  );
}

function EnvTable({ rows, filter }: { rows: EnvVarDoc[]; filter: string }) {
  const q = filter.trim().toLowerCase();
  const visible = q
    ? rows.filter(
        (r) =>
          r.name.toLowerCase().includes(q) ||
          r.description.toLowerCase().includes(q) ||
          r.defaultVal.toLowerCase().includes(q),
      )
    : rows;
  if (visible.length === 0) {
    return <div className="py-6 text-center text-xs text-slate-500">No matching environment variables.</div>;
  }
  return (
    <Table headers={['Variable', 'Default', 'Description']}>
      {visible.map((row) => (
        <tr key={row.name} className="hover:bg-slate-50 dark:hover:bg-gf-elevated/50">
          <td className="py-2 px-3 mono text-[12px] font-medium text-slate-900 dark:text-[#F0F2F5] whitespace-nowrap">
            {row.name}
            {row.required && (
              <Badge tone="amber" className="ml-1.5 text-[10px]">
                req
              </Badge>
            )}
          </td>
          <td className="py-2 px-3 mono text-[11.5px] text-slate-600 dark:text-[#8E95A5] whitespace-nowrap">
            {row.defaultVal}
          </td>
          <td className="py-2 px-3 text-[12.5px] text-slate-700 dark:text-[#CCCCDC]">{row.description}</td>
        </tr>
      ))}
    </Table>
  );
}

export function RunbookPage() {
  const navigate = useNavigate();
  const [searchParams, setSearchParams] = useSearchParams();
  const { can } = useAuth();

  const rawTab = searchParams.get('tab') as RunbookTab | null;
  const activeTab: RunbookTab = rawTab && VALID_TABS.includes(rawTab) ? rawTab : 'overview';

  const setActiveTab = (tab: RunbookTab) => {
    setSearchParams({ tab }, { replace: true });
  };

  const [listenerEx, setListenerEx] = useState<'http' | 'http3' | 'grpc' | 'raw'>('http');
  const [upstreamEx, setUpstreamEx] = useState<'l7_endpoints' | 'dns_grpc' | 'raw_l4'>('l7_endpoints');
  const [pluginPhase, setPluginPhase] = useState<'all' | PluginPhase>('all');
  const [pluginSearch, setPluginSearch] = useState('');
  const [etpCat, setEtpCat] = useState<'all' | EtpCategory>('all');
  const [etpSearch, setEtpSearch] = useState('');
  const [envTab, setEnvTab] = useState<'cp' | 'sync' | 'edge'>('cp');
  const [envSearch, setEnvSearch] = useState('');
  const [pluginCatalog, setPluginCatalog] = useState<PluginCatalogEntry[]>([]);
  const [expandedPlugin, setExpandedPlugin] = useState<string | null>(null);
  const [expandedEtp, setExpandedEtp] = useState<string | null>(null);
  const [checkedIds, setCheckedIds] = useState<string[]>(() => {
    try {
      const raw = localStorage.getItem('velda-prod-checklist-v1');
      return raw ? (JSON.parse(raw) as string[]) : [];
    } catch {
      return [];
    }
  });

  useEffect(() => {
    if (!can('plugins:read')) return;
    apiRequest<ListResponse<PluginCatalogEntry>>('/api/v1/plugins/catalog')
      .then((res) => setPluginCatalog(res.items ?? []))
      .catch(() => {});
  }, [can]);

  const toggleCheck = (id: string) => {
    setCheckedIds((prev) => {
      const next = prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id];
      try {
        localStorage.setItem('velda-prod-checklist-v1', JSON.stringify(next));
      } catch {
      }
      return next;
    });
  };

  const filteredPlugins = useMemo(() => {
    const q = pluginSearch.trim().toLowerCase();
    return pluginCatalog.filter((p) => {
      if (pluginPhase !== 'all' && p.phase !== pluginPhase) return false;
      if (!q) return true;
      return (
        p.kind.toLowerCase().includes(q) ||
        p.category.toLowerCase().includes(q) ||
        p.phase.toLowerCase().includes(q) ||
        p.description.toLowerCase().includes(q)
      );
    });
  }, [pluginCatalog, pluginPhase, pluginSearch]);

  const filteredEtps = useMemo(() => {
    const q = etpSearch.trim().toLowerCase();
    return ETP_CATALOG.filter((e) => {
      if (etpCat !== 'all' && e.category !== etpCat) return false;
      if (!q) return true;
      return (
        e.kind.toLowerCase().includes(q) ||
        e.name.toLowerCase().includes(q) ||
        e.category.toLowerCase().includes(q) ||
        e.description.toLowerCase().includes(q) ||
        e.fields.some((f) => f.key.toLowerCase().includes(q))
      );
    });
  }, [etpCat, etpSearch]);

  return (
    <div className="space-y-4">
      <PageHeader
        title="Operations Runbook & Architecture Guide"
        subtitle="Deep explanations and production-ready examples organized by operational aspect"
        badge={
          <Badge tone="blue" className="mono">
            {pluginCatalog.length || 32} Plugins · {ETP_CATALOG.length} ETPs
          </Badge>
        }
      />

      <TabBar<RunbookTab>
        active={activeTab}
        onChange={setActiveTab}
        tabs={[
          { key: 'overview', label: 'Architecture' },
          { key: 'ingress', label: 'Listeners & Upstreams' },
          { key: 'routing', label: 'Routes & TLS' },
          { key: 'plugins', label: 'Plugins', count: pluginCatalog.length || 32 },
          { key: 'etps', label: 'ETPs', count: ETP_CATALOG.length },
          { key: 'governance', label: 'PR, RBAC & DR' },
          { key: 'operations', label: 'Deploy & Ops' },
        ]}
      />

      {/* TAB 1: ARCHITECTURE & LIFECYCLE */}
      {activeTab === 'overview' && (
        <div className="space-y-4">
          <Panel
            title="How Velda Edge Works — The Hourglass & Autonomous LKG Architecture"
            subtitle="Separating Control Plane governance, Stateless Pull Sync, and Zero-IO Rust Data Plane execution"
          >
            <div className="space-y-4 text-[13px] text-slate-700 dark:text-[#CCCCDC]">
              <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
                <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/70 dark:bg-[#111217] p-3.5 space-y-1.5">
                  <div className="text-xs font-semibold text-slate-900 dark:text-[#F0F2F5]">
                    1. Zero-IO Request Hot Path
                  </div>
                  <p className="text-[12px] text-slate-600 dark:text-[#8E95A5] leading-relaxed">
                    <code>velda-edge</code> never parses JSON, reads config files, or calls the Control Plane while serving traffic. Every domain is compiled into binary <code>runtime/*.bin</code> artifacts loaded directly into RAM per CPU core.
                  </p>
                </div>
                <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/70 dark:bg-[#111217] p-3.5 space-y-1.5">
                  <div className="text-xs font-semibold text-slate-900 dark:text-[#F0F2F5]">
                    2. 100% Stateless Pull Sync
                  </div>
                  <p className="text-[12px] text-slate-600 dark:text-[#8E95A5] leading-relaxed">
                    <code>velda-sync</code> polls <code>GET /api/v1/sync/snapshot</code> carrying its current <code>X-Velda-Config-Hash</code>. Unchanged nodes receive <code>304 Not Modified</code> from an atomic RAM pointer (0 DB writes, scales to thousands of edge nodes).
                  </p>
                </div>
                <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/70 dark:bg-[#111217] p-3.5 space-y-1.5">
                  <div className="text-xs font-semibold text-slate-900 dark:text-[#F0F2F5]">
                    3. Frontline vs Shadow Logistics
                  </div>
                  <p className="text-[12px] text-slate-600 dark:text-[#8E95A5] leading-relaxed">
                    Each CPU core pairs a frontline traffic worker (serving requests) with a <code>SCHED_IDLE</code> shadow worker handling connection pre-warming, active health probes, and background telemetry export so serving latency stays flat.
                  </p>
                </div>
              </div>

              <div className="space-y-2">
                <div className="text-xs font-semibold uppercase tracking-wide text-slate-500 dark:text-[#8E95A5]">
                  Flat Request Pipeline Execution Order
                </div>
                <figure className="overflow-hidden rounded-lg border border-[#DCE1E7] dark:border-[#2C3235] bg-[#F8FAFC]">
                  <img
                    src={requestPipelineImg}
                    alt="Flat Request Pipeline — Zero-IO Hot Path: Ingress Decode, pre_route, Router Match, pre_upstream, Upstream Pool, post_response, Encode Response, and Shadow Worker background lane"
                    className="w-full h-auto block"
                    loading="lazy"
                  />
                </figure>
                <p className="text-[12px] text-slate-600 dark:text-[#8E95A5] leading-relaxed">
                  <strong>Why each stage exists:</strong> <code>pre_route</code> blocks malicious or malformed requests (IP allow/deny, WAF, URI limits, HTTPS redirect) before routing overhead; <code>pre_upstream</code> runs authentication, rate limiting, header/URL transforms, canary splits, and cache lookup; <code>post_response</code> hardens headers, compresses payloads, and stores cache entries; <code>background</code> exporters run asynchronously on shadow workers.
                </p>
              </div>

              <div className="space-y-2">
                <div className="text-xs font-semibold uppercase tracking-wide text-slate-500 dark:text-[#8E95A5]">
                  6-Domain Compile &amp; Publish Dependency Graph
                </div>
                <figure className="overflow-hidden rounded-lg border border-[#DCE1E7] dark:border-[#2C3235] bg-[#F8FAFC]">
                  <img
                    src={compilePublishGraphImg}
                    alt="6-Domain Compile & Publish Pipeline: TLS Profiles, ETP Transports, Listeners, Plugins, Upstreams, Routes -> PR Approve & Merge -> Stateless Snapshot -> velda-sync -> LKG Artifact -> IPC Reload -> velda-edge"
                    className="w-full h-auto block"
                    loading="lazy"
                  />
                </figure>
              </div>
            </div>
          </Panel>

          <Panel
            title="Day-0 Onboarding Sequence & Complete Working Example"
            subtitle="Follow this 6-step order when configuring a new service, or dry-run import the complete example bundle below"
          >
            <div className="space-y-4">
              <div className="grid grid-cols-1 md:grid-cols-3 gap-2.5">
                {[
                  { step: 'Step 1', title: 'Listeners', desc: 'Open ingress TCP/UDP ports and explicitly declare http, grpc, or raw.', to: '/listeners' },
                  { step: 'Step 2', title: 'Upstreams', desc: 'Define backend endpoints/DNS, LB algorithm, pool, buffer, and health checks.', to: '/upstreams' },
                  { step: 'Step 3', title: 'TLS & ETPs', desc: 'Upload HTTPS/mTLS certs and external connectors (Redis, Loki, OTLP, IdP).', to: '/tls' },
                  { step: 'Step 4', title: 'Plugins', desc: 'Configure phased guards (WAF, rate limit, JWT) and global background exporters.', to: '/plugins' },
                  { step: 'Step 5', title: 'Routes', desc: 'Bind listener → upstream with host/path matchers, timeouts, and plugin chains.', to: '/routes' },
                  { step: 'Step 6', title: 'PR & Publish', desc: 'Review aggregated commit diff & compiler checks, open PR, approve, and merge atomically.', to: '/changes/prs/new' },
                ].map((item) => (
                  <div
                    key={item.step}
                    className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/50 dark:bg-[#111217]/70 p-3 flex flex-col justify-between gap-2"
                  >
                    <div>
                      <div className="flex items-center justify-between gap-2">
                        <span className="text-xs font-semibold text-slate-900 dark:text-[#F0F2F5]">{item.title}</span>
                        <Badge tone="blue" className="mono text-[10px]">{item.step}</Badge>
                      </div>
                      <p className="mt-1 text-[12px] text-slate-600 dark:text-[#8E95A5]">{item.desc}</p>
                    </div>
                    <div className="flex justify-end">
                      <Button size="sm" variant="ghost" onClick={() => navigate(item.to)}>
                        Open <ExternalLink className="w-3 h-3" />
                      </Button>
                    </div>
                  </div>
                ))}
              </div>

              <CodeBlock
                title="Complete End-to-End Bundle Example (Passes POST /api/v1/config/import?dry_run=true)"
                code={EXAMPLE_E2E_BUNDLE}
              />
            </div>
          </Panel>
        </div>
      )}

      {/* TAB 2: LISTENERS & UPSTREAMS */}
      {activeTab === 'ingress' && (
        <div className="space-y-4">
          <Panel
            title="Listeners — Explicit Protocol Isolation & Ingress Framing"
            subtitle="HTTP is HTTP, gRPC is gRPC, Raw is Raw: Velda Edge never sniffs Content-Type on the hot path"
            actions={
              <Button size="sm" variant="secondary" onClick={() => navigate('/listeners')}>
                Open Listeners <ExternalLink className="w-3 h-3" />
              </Button>
            }
          >
            <div className="space-y-4">
              <div className="text-[12.5px] text-slate-600 dark:text-[#A6ADC8] leading-relaxed space-y-1.5">
                <p>
                  Every Listener binds a socket (<code>address</code>) and locks in a single <code>protocol</code> (<code>http</code>, <code>http3</code>, <code>grpc</code>, <code>grpc_h3</code>, <code>tcp</code>, <code>udp</code>, <code>etp</code>, <code>ai</code>, or <code>ai_h3</code>) which uniquely determines TCP vs UDP and its isolated pipeline. Because protocols are declared upfront, Velda routes traffic straight into a dedicated zero-branch pipeline and rejects cross-protocol mismatches at PR validation time.
                </p>
                <p>
                  <strong>Important invariant:</strong> A TCP HTTP listener negotiates both HTTP/1.1 and HTTP/2 (via ALPN or h2c), so <strong>both</strong> <code>protocol_config.http1</code> and <code>protocol_config.http2</code> must be declared in full with every numeric limit &gt; 0.
                </p>
              </div>

              <Table headers={['Field', 'Type', 'Allowed Values', 'Explanation & Invariants']}>
                {DOMAIN_SCHEMAS.listeners.map((f) => (
                  <tr key={f.field} className="hover:bg-slate-50 dark:hover:bg-gf-elevated/50">
                    <td className="py-2 px-3 mono text-[12px] font-medium text-slate-900 dark:text-[#F0F2F5] whitespace-nowrap">
                      {f.field}
                      {f.required && <Badge tone="amber" className="ml-1.5 text-[10px]">req</Badge>}
                    </td>
                    <td className="py-2 px-3 mono text-[11.5px] text-slate-500 dark:text-[#8E95A5] whitespace-nowrap">{f.type}</td>
                    <td className="py-2 px-3 mono text-[11.5px] text-slate-700 dark:text-[#CCCCDC]">{f.values}</td>
                    <td className="py-2 px-3 text-[12px] text-slate-600 dark:text-[#A6ADC8]">{f.notes}</td>
                  </tr>
                ))}
              </Table>

              <div className="space-y-2">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="text-xs font-semibold text-slate-900 dark:text-[#F0F2F5]">Listener Examples</div>
                  <div className="flex flex-wrap gap-1.5">
                    {([
                      ['http', 'TCP HTTP/1.1 + HTTP/2'],
                      ['http3', 'UDP HTTP/3 (QUIC)'],
                      ['grpc', 'gRPC'],
                      ['raw', 'Raw TCP L4'],
                    ] as const).map(([key, label]) => (
                      <Button
                        key={key}
                        size="sm"
                        variant={listenerEx === key ? 'primary' : 'secondary'}
                        onClick={() => setListenerEx(key)}
                      >
                        {label}
                      </Button>
                    ))}
                  </div>
                </div>
                <p className="text-[12px] text-slate-500 dark:text-[#8E95A5]">
                  {LISTENER_EXAMPLES[listenerEx].summary}
                </p>
                <CodeBlock title={LISTENER_EXAMPLES[listenerEx].title} code={LISTENER_EXAMPLES[listenerEx].code} />
              </div>
            </div>
          </Panel>

          <Panel
            title="Upstreams — Backend Topology, Load Balancing, Pooling & Health Checks"
            subtitle="Lifecycle & target selection (velda-upstream + velda-lb) decoupled cleanly from socket mechanics"
            actions={
              <Button size="sm" variant="secondary" onClick={() => navigate('/upstreams')}>
                Open Upstreams <ExternalLink className="w-3 h-3" />
              </Button>
            }
          >
            <div className="space-y-4">
              <div className="text-[12.5px] text-slate-600 dark:text-[#A6ADC8] leading-relaxed space-y-1.5">
                <p>
                  An Upstream represents a logical pool of physical <code>Endpoint</code> destinations (static <code>endpoints</code> or background-refreshed <code>dns</code>). Connections are leased from per-core sharded pools in &lt;10 ns while shadow workers proactively pre-warm sockets and run active HTTP/TCP health checks.
                </p>
                <p>
                  <strong>Mandatory completeness:</strong> All L7 upstreams (<code>http1</code>, <code>http2</code>, <code>http3</code>, <code>grpc</code>) require explicit <code>timeouts</code> (3 fields), <code>pool</code> (5 fields), <code>buffer</code> (6 fields), and <code>health_check</code> (both <code>passive</code> and <code>active</code>). Raw L4 upstreams omit <code>buffer</code>.
                </p>
              </div>

              <Table headers={['Field', 'Type', 'Allowed Values', 'Explanation & Invariants']}>
                {DOMAIN_SCHEMAS.upstreams.map((f) => (
                  <tr key={f.field} className="hover:bg-slate-50 dark:hover:bg-gf-elevated/50">
                    <td className="py-2 px-3 mono text-[12px] font-medium text-slate-900 dark:text-[#F0F2F5] whitespace-nowrap">
                      {f.field}
                      {f.required && <Badge tone="amber" className="ml-1.5 text-[10px]">req</Badge>}
                    </td>
                    <td className="py-2 px-3 mono text-[11.5px] text-slate-500 dark:text-[#8E95A5] whitespace-nowrap">{f.type}</td>
                    <td className="py-2 px-3 mono text-[11.5px] text-slate-700 dark:text-[#CCCCDC]">{f.values}</td>
                    <td className="py-2 px-3 text-[12px] text-slate-600 dark:text-[#A6ADC8]">{f.notes}</td>
                  </tr>
                ))}
              </Table>

              <div className="space-y-2">
                <div className="text-xs font-semibold text-slate-900 dark:text-[#F0F2F5]">
                  Choosing a Load Balancing Algorithm (Zero-Alloc In-Memory)
                </div>
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
                  {LB_ALGORITHMS.map((lb) => (
                    <div
                      key={lb.name}
                      className="rounded border border-[#DCE1E7] dark:border-[#2C3235] px-3 py-2 text-[12px] bg-slate-50/50 dark:bg-[#111217]/60"
                    >
                      <span className="mono font-semibold text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]">
                        {lb.name}
                      </span>
                      <span className="text-slate-600 dark:text-[#A6ADC8]"> — {lb.bestFor}</span>
                    </div>
                  ))}
                </div>
              </div>

              <div className="space-y-2">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="text-xs font-semibold text-slate-900 dark:text-[#F0F2F5]">Upstream Examples</div>
                  <div className="flex flex-wrap gap-1.5">
                    {([
                      ['l7_endpoints', 'L7 HTTP Static Pool'],
                      ['dns_grpc', 'DNS gRPC Streaming'],
                      ['raw_l4', 'Raw L4 TCP'],
                    ] as const).map(([key, label]) => (
                      <Button
                        key={key}
                        size="sm"
                        variant={upstreamEx === key ? 'primary' : 'secondary'}
                        onClick={() => setUpstreamEx(key)}
                      >
                        {label}
                      </Button>
                    ))}
                  </div>
                </div>
                <p className="text-[12px] text-slate-500 dark:text-[#8E95A5]">
                  {UPSTREAM_EXAMPLES[upstreamEx].summary}
                </p>
                <CodeBlock title={UPSTREAM_EXAMPLES[upstreamEx].title} code={UPSTREAM_EXAMPLES[upstreamEx].code} />
              </div>
            </div>
          </Panel>
        </div>
      )}

      {/* TAB 3: ROUTES & TLS */}
      {activeTab === 'routing' && (
        <div className="space-y-4">
          <Panel
            title="Routes — Matching Precedence, Streaming Contracts & Plugin Chains"
            subtitle="The razor-thin waist binding Listeners, Upstreams, and ordered Phased Plugins"
            actions={
              <Button size="sm" variant="secondary" onClick={() => navigate('/routes')}>
                Open Routes <ExternalLink className="w-3 h-3" />
              </Button>
            }
          >
            <div className="space-y-4">
              <div className="grid grid-cols-1 md:grid-cols-3 gap-3 text-[12px]">
                <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/60 dark:bg-[#111217] p-3 space-y-1">
                  <div className="font-semibold text-slate-900 dark:text-[#F0F2F5]">Deterministic Precedence</div>
                  <p className="text-slate-600 dark:text-[#8E95A5]">
                    Exact <code>path</code> always wins over <code>path_prefix</code>. Among prefix rules, longest matching prefix wins. Exact <code>host</code> wins over wildcard <code>*.example.com</code>.
                  </p>
                </div>
                <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/60 dark:bg-[#111217] p-3 space-y-1">
                  <div className="font-semibold text-slate-900 dark:text-[#F0F2F5]">Strict Protocol & Streaming Check</div>
                  <p className="text-slate-600 dark:text-[#8E95A5]">
                    Cross-domain compiler rejects routes pairing an <code>http</code> listener with a <code>grpc</code> upstream, or enabling streaming directions unsupported by either endpoint.
                  </p>
                </div>
                <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/60 dark:bg-[#111217] p-3 space-y-1">
                  <div className="font-semibold text-slate-900 dark:text-[#F0F2F5]">Ordered Plugin Execution</div>
                  <p className="text-slate-600 dark:text-[#8E95A5]">
                    Plugins listed in <code>pre_route</code>, <code>pre_upstream</code>, and <code>post_response</code> execute strictly in array order. Never put <code>background</code> plugins on routes.
                  </p>
                </div>
              </div>

              <Table headers={['Field', 'Type', 'Allowed Values', 'Explanation & Invariants']}>
                {DOMAIN_SCHEMAS.routes.map((f) => (
                  <tr key={f.field} className="hover:bg-slate-50 dark:hover:bg-gf-elevated/50">
                    <td className="py-2 px-3 mono text-[12px] font-medium text-slate-900 dark:text-[#F0F2F5] whitespace-nowrap">
                      {f.field}
                      {f.required && <Badge tone="amber" className="ml-1.5 text-[10px]">req</Badge>}
                    </td>
                    <td className="py-2 px-3 mono text-[11.5px] text-slate-500 dark:text-[#8E95A5] whitespace-nowrap">{f.type}</td>
                    <td className="py-2 px-3 mono text-[11.5px] text-slate-700 dark:text-[#CCCCDC]">{f.values}</td>
                    <td className="py-2 px-3 text-[12px] text-slate-600 dark:text-[#A6ADC8]">{f.notes}</td>
                  </tr>
                ))}
              </Table>

              <div className="grid grid-cols-1 lg:grid-cols-2 gap-3">
                <CodeBlock title="Example — L7 HTTP Route with Phased Plugins" code={ROUTE_EXAMPLE_L7} />
                <CodeBlock title="Example — L4 Raw TCP Route" code={ROUTE_EXAMPLE_L4} />
              </div>
            </div>
          </Panel>

          <Panel
            title="TLS / mTLS Profiles — SNI Routing, ALPN & Zero-Downtime Cert Swap"
            subtitle="Encrypted at rest via VELDA_CP_SECRET_KEY, auto-parsed for expiry alerts, swapped atomically on reload"
            actions={
              <Button size="sm" variant="secondary" onClick={() => navigate('/tls')}>
                Open TLS / mTLS <ExternalLink className="w-3 h-3" />
              </Button>
            }
          >
            <div className="space-y-4">
              <p className="text-[12.5px] text-slate-600 dark:text-[#A6ADC8] leading-relaxed">
                TLS Profiles hold leaf/fullchain certificates, encrypted private keys, and optional <code>client_ca_pem</code> bundles for mutual TLS. If <code>sni</code> is omitted, Control Plane automatically extracts DNS SANs/CN from <code>cert_pem</code> and exports remaining validity as <code>velda_cp_tls_cert_expiry_seconds</code> for Prometheus alerting.
              </p>

              <Table headers={['Field', 'Type', 'Allowed Values', 'Explanation & Invariants']}>
                {DOMAIN_SCHEMAS.tls.map((f) => (
                  <tr key={f.field} className="hover:bg-slate-50 dark:hover:bg-gf-elevated/50">
                    <td className="py-2 px-3 mono text-[12px] font-medium text-slate-900 dark:text-[#F0F2F5] whitespace-nowrap">
                      {f.field}
                      {f.required && <Badge tone="amber" className="ml-1.5 text-[10px]">req</Badge>}
                    </td>
                    <td className="py-2 px-3 mono text-[11.5px] text-slate-500 dark:text-[#8E95A5] whitespace-nowrap">{f.type}</td>
                    <td className="py-2 px-3 mono text-[11.5px] text-slate-700 dark:text-[#CCCCDC]">{f.values}</td>
                    <td className="py-2 px-3 text-[12px] text-slate-600 dark:text-[#A6ADC8]">{f.notes}</td>
                  </tr>
                ))}
              </Table>

              <CodeBlock title="Example — HTTPS + mTLS Profile (TLS 1.3/1.2 + H3/H2/H1 ALPN)" code={TLS_EXAMPLE_MTLS} />
            </div>
          </Panel>
        </div>
      )}

      {/* TAB 4: PLUGINS */}
      {activeTab === 'plugins' && (
        <Panel
          title="Plugins Reference — Explanation & Complete Production Examples"
          subtitle="Click any plugin to read when to use it and copy a complete resource JSON example (never bare default fragments)"
        >
          <div className="space-y-4">
            <div className="grid grid-cols-1 md:grid-cols-4 gap-2.5 text-[12px]">
              {[
                { phase: 'pre_route' as const, desc: 'Runs before route matching — drops bad IPs, oversized headers, WAF signatures, or redirects HTTP→HTTPS.' },
                { phase: 'pre_upstream' as const, desc: 'Runs after routing — enforces auth (JWT/API Key/HMAC/OAuth2), rate limits, rewrites, canary, and cache lookup.' },
                { phase: 'post_response' as const, desc: 'Runs on upstream response — injects security/CORS headers, compresses body, updates cache, accounts LLM tokens.' },
                { phase: 'background' as const, desc: 'Runs globally on shadow workers — health probes and async log/metrics/trace exporters. Never attach to routes.' },
              ].map((item) => (
                <div
                  key={item.phase}
                  className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/60 dark:bg-[#111217] p-2.5 space-y-1"
                >
                  <Badge tone={phaseTone(item.phase)}>{item.phase}</Badge>
                  <p className="text-[11.5px] text-slate-600 dark:text-[#8E95A5] leading-relaxed">{item.desc}</p>
                </div>
              ))}
            </div>

            <div className="rounded-md border border-amber-500/30 bg-amber-500/8 p-3 space-y-1.5">
              <div className="text-xs font-semibold text-amber-900 dark:text-[#FF9830] flex items-center gap-1.5">
                <AlertTriangle className="w-3.5 h-3.5" /> Strict Plugin Validation Invariants
              </div>
              <div className="grid grid-cols-1 md:grid-cols-2 gap-x-4 gap-y-1 text-[11.5px] text-slate-700 dark:text-[#CCCCDC]">
                {PLUGIN_INVARIANTS.map((inv) => (
                  <div key={inv.kind}>
                    <span className="mono font-semibold text-slate-900 dark:text-[#F0F2F5]">{inv.kind}:</span>{' '}
                    {inv.rule}
                  </div>
                ))}
              </div>
            </div>

            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex flex-wrap items-center gap-1.5">
                {(['all', 'pre_route', 'pre_upstream', 'post_response', 'background'] as const).map((ph) => (
                  <Button
                    key={ph}
                    size="sm"
                    variant={pluginPhase === ph ? 'primary' : 'secondary'}
                    onClick={() => setPluginPhase(ph)}
                  >
                    {ph}
                  </Button>
                ))}
              </div>
              <div className="relative w-64">
                <Search className="w-3.5 h-3.5 text-slate-400 absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
                <input
                  type="text"
                  value={pluginSearch}
                  onChange={(e) => setPluginSearch(e.target.value)}
                  placeholder="Filter plugins by kind, category…"
                  className="w-full h-8 pl-8 pr-3 rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#141619] text-xs text-[#24292E] dark:text-[#F0F2F5] placeholder:text-slate-400 focus:outline-none focus:border-[var(--velda-accent)]"
                />
              </div>
            </div>

            {filteredPlugins.length === 0 ? (
              <div className="py-6 text-center text-xs text-slate-500">
                {pluginCatalog.length === 0
                  ? 'Plugin catalog requires plugins:read permission.'
                  : 'No plugins match current filter.'}
              </div>
            ) : (
              <div className="divide-y divide-[#DCE1E7] dark:divide-[#2C3235] rounded-md border border-[#DCE1E7] dark:border-[#2C3235] overflow-hidden">
                {filteredPlugins.map((p) => {
                  const open = expandedPlugin === p.kind;
                  const guide = open ? buildPluginGuide(p) : null;
                  return (
                    <div key={p.kind} className="bg-white dark:bg-[#181B1F]">
                      <div
                        onClick={() => setExpandedPlugin(open ? null : p.kind)}
                        className="flex items-center justify-between gap-3 px-3 py-2.5 hover:bg-slate-50 dark:hover:bg-[#22252B]/60 cursor-pointer"
                      >
                        <div className="flex items-center gap-2.5 min-w-0">
                          {open ? (
                            <ChevronDown className="w-3.5 h-3.5 text-slate-400 shrink-0" />
                          ) : (
                            <ChevronRight className="w-3.5 h-3.5 text-slate-400 shrink-0" />
                          )}
                          <span className="mono text-[12.5px] font-semibold text-slate-900 dark:text-[#F0F2F5] shrink-0">
                            {p.kind}
                          </span>
                          <Badge tone={phaseTone(p.phase)} className="shrink-0">
                            {p.phase}
                          </Badge>
                          <Badge tone="neutral" className="hidden sm:inline-flex shrink-0">
                            {p.category}
                          </Badge>
                          <span className="text-[12px] text-slate-500 dark:text-[#8E95A5] truncate">
                            {p.description}
                          </span>
                        </div>
                        {can('plugins:write') && (
                          <Button
                            size="sm"
                            variant="ghost"
                            onClick={(e) => {
                              e.stopPropagation();
                              navigate(`/plugins/new/${encodeURIComponent(p.kind)}`);
                            }}
                          >
                            Create
                          </Button>
                        )}
                      </div>
                      {open && guide && (
                        <div className="px-4 pb-3.5 pt-1.5 bg-slate-50/50 dark:bg-[#141619]/70 space-y-2.5">
                          <div className="text-[12.5px] text-slate-700 dark:text-[#CCCCDC] leading-relaxed">
                            <span className="font-semibold text-slate-900 dark:text-[#F0F2F5]">How &amp; When to use: </span>
                            {guide.whenToUse}
                          </div>
                          <CodeBlock
                            title={`Production Example — ${p.kind} (${p.phase})`}
                            code={guide.exampleJson}
                          />
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        </Panel>
      )}

      {/* TAB 5: ETP TRANSPORTS */}
      {activeTab === 'etps' && (
        <Panel
          title="External Transport Providers (ETP) — Structured Connectors & Examples"
          subtitle="Reusable, pooled, TLS-hardened connectors shared by plugins (raw URL/DSN strings are strictly forbidden)"
        >
          <div className="space-y-4">
            <p className="text-[12.5px] text-slate-600 dark:text-[#A6ADC8] leading-relaxed">
              Instead of scattering raw connection URLs and plaintext passwords across plugins, Velda centralizes every external integration (Redis, Loki, OTLP, ClickHouse, Kafka, Vault, Keycloak, Okta, S3, Postgres…) into a typed <strong>ETP resource</strong>. Secrets inside <code>settings</code> and <code>tls</code> are AES-256-GCM encrypted at rest, and connection pools are managed independently of request hot paths.
            </p>

            <div className="grid grid-cols-1 md:grid-cols-3 gap-2.5 text-[12px]">
              <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] p-2.5 bg-slate-50/60 dark:bg-[#111217]">
                <div className="font-semibold text-slate-900 dark:text-[#F0F2F5]">Security Modes</div>
                <div className="mono text-[11px] text-slate-600 dark:text-[#8E95A5] mt-0.5">
                  plain · tls · mtls · start_tls
                </div>
              </div>
              <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] p-2.5 bg-slate-50/60 dark:bg-[#111217]">
                <div className="font-semibold text-slate-900 dark:text-[#F0F2F5]">TLS Version &amp; Pinning</div>
                <div className="mono text-[11px] text-slate-600 dark:text-[#8E95A5] mt-0.5">
                  tls_version: auto | 1.2 | 1.3 (+ SHA-256 pin)
                </div>
              </div>
              <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] p-2.5 bg-slate-50/60 dark:bg-[#111217]">
                <div className="font-semibold text-slate-900 dark:text-[#F0F2F5]">Connection Pool</div>
                <div className="mono text-[11px] text-slate-600 dark:text-[#8E95A5] mt-0.5">
                  prewarm (0–64/L3 lane) · connect_timeout_ms · idle_timeout_ms
                </div>
              </div>
            </div>

            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex flex-wrap items-center gap-1.5">
                <Button size="sm" variant={etpCat === 'all' ? 'primary' : 'secondary'} onClick={() => setEtpCat('all')}>
                  all ({ETP_CATALOG.length})
                </Button>
                {ETP_CATEGORIES.map((cat) => (
                  <Button
                    key={cat}
                    size="sm"
                    variant={etpCat === cat ? 'primary' : 'secondary'}
                    onClick={() => setEtpCat(cat)}
                  >
                    {cat}
                  </Button>
                ))}
              </div>
              <div className="relative w-64">
                <Search className="w-3.5 h-3.5 text-slate-400 absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
                <input
                  type="text"
                  value={etpSearch}
                  onChange={(e) => setEtpSearch(e.target.value)}
                  placeholder="Filter ETPs by kind, field…"
                  className="w-full h-8 pl-8 pr-3 rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#141619] text-xs text-[#24292E] dark:text-[#F0F2F5] placeholder:text-slate-400 focus:outline-none focus:border-[var(--velda-accent)]"
                />
              </div>
            </div>

            <div className="divide-y divide-[#DCE1E7] dark:divide-[#2C3235] rounded-md border border-[#DCE1E7] dark:border-[#2C3235] overflow-hidden">
              {filteredEtps.map((e) => {
                const open = expandedEtp === e.kind;
                return (
                  <div key={e.kind} className="bg-white dark:bg-[#181B1F]">
                    <div
                      onClick={() => setExpandedEtp(open ? null : e.kind)}
                      className="flex items-center justify-between gap-3 px-3 py-2.5 hover:bg-slate-50 dark:hover:bg-[#22252B]/60 cursor-pointer"
                    >
                      <div className="flex items-center gap-2.5 min-w-0">
                        {open ? (
                          <ChevronDown className="w-3.5 h-3.5 text-slate-400 shrink-0" />
                        ) : (
                          <ChevronRight className="w-3.5 h-3.5 text-slate-400 shrink-0" />
                        )}
                        <span className="mono text-[12.5px] font-semibold text-slate-900 dark:text-[#F0F2F5] shrink-0">
                          {e.kind}
                        </span>
                        <Badge tone="neutral" className="shrink-0">
                          {e.category}
                        </Badge>
                        <Badge tone="blue" className="hidden md:inline-flex mono text-[10px] shrink-0">
                          {(e.allowedSecurity ?? ['plain', 'tls', 'mtls']).join(' | ')}
                        </Badge>
                        <span className="text-[12px] text-slate-500 dark:text-[#8E95A5] truncate">{e.tagline}</span>
                      </div>
                      {can('etp:write') && (
                        <Button
                          size="sm"
                          variant="ghost"
                          onClick={(ev) => {
                            ev.stopPropagation();
                            navigate(`/etps/new/${encodeURIComponent(e.kind)}`);
                          }}
                        >
                          Create
                        </Button>
                      )}
                    </div>
                    {open && (
                      <div className="px-4 pb-3.5 pt-1.5 bg-slate-50/50 dark:bg-[#141619]/70 space-y-3">
                        <p className="text-[12.5px] text-slate-700 dark:text-[#CCCCDC] leading-relaxed">
                          {e.description}
                        </p>
                        <Table headers={['Setting Key', 'Type', 'Section', 'Explanation']}>
                          {e.fields.map((f) => (
                            <tr key={f.key}>
                              <td className="py-1.5 px-2.5 mono text-[11.5px] font-medium text-slate-900 dark:text-[#F0F2F5]">
                                {f.key}
                                {f.required && (
                                  <Badge tone="amber" className="ml-1 text-[9.5px]">
                                    req
                                  </Badge>
                                )}
                              </td>
                              <td className="py-1.5 px-2.5 mono text-[11px] text-slate-500">{f.type}</td>
                              <td className="py-1.5 px-2.5 text-[11px] text-slate-500">{f.section}</td>
                              <td className="py-1.5 px-2.5 text-[11.5px] text-slate-600 dark:text-[#A6ADC8]">
                                {f.label}
                                {f.hint ? ` — ${f.hint}` : ''}
                                {f.options ? ` (${f.options.map((o) => o.value).join(' | ')})` : ''}
                              </td>
                            </tr>
                          ))}
                        </Table>
                        <CodeBlock title={`Complete ETP Example — ${e.kind}`} code={buildEtpExample(e)} />
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          </div>
        </Panel>
      )}

      {/* TAB 6: GOVERNANCE, SECURITY & DR */}
      {activeTab === 'governance' && (
        <div className="space-y-4">
          <Panel
            title="Change Management, Pull Requests & Atomic Rollback"
            subtitle="Git-like review discipline: no direct edit ever mutates live traffic until approved and merged"
            actions={
              <div className="flex items-center gap-1.5">
                <Button size="sm" variant="secondary" onClick={() => navigate('/changes?tab=commits')}>
                  Working Draft
                </Button>
                <Button size="sm" variant="secondary" onClick={() => navigate('/releases')}>
                  Releases
                </Button>
              </div>
            }
          >
            <div className="space-y-3 text-[12.5px] text-slate-700 dark:text-[#CCCCDC]">
              <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
                <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] p-3.5 space-y-1.5">
                  <div className="font-semibold text-slate-900 dark:text-[#F0F2F5]">
                    Working Draft vs Private Commits
                  </div>
                  <ul className="list-disc pl-4 space-y-1 text-[12px] text-slate-600 dark:text-[#A6ADC8]">
                    <li>All UI domain pages and Copilot Apply actions write strictly to the <strong>Working Draft</strong>.</li>
                    <li>Inspect exact added/modified/removed lines vs the active live release on <strong>Changes → Working Draft</strong>.</li>
                    <li>For isolated feature batches, save declarative <strong>Private Commits</strong> (<code>merge</code> or <code>replace</code>) and bundle chosen commits into a PR.</li>
                  </ul>
                </div>
                <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] p-3.5 space-y-1.5">
                  <div className="font-semibold text-slate-900 dark:text-[#F0F2F5]">
                    Stale-Base Protection &amp; Instant Rollback
                  </div>
                  <ul className="list-disc pl-4 space-y-1 text-[12px] text-slate-600 dark:text-[#A6ADC8]">
                    <li>If another PR advances live revision first, Merge returns <code>409 stale_pr_base</code> — click <strong>Rebase</strong> to recompute the diff safely.</li>
                    <li>Secrets stay AES-256-GCM encrypted in storage and masked as <code>••••••••</code> in API/diffs without overwriting real values on merge.</li>
                    <li><strong>Rollback</strong> publishes a new monotonic revision from the historical snapshot and resets Working Draft atomically.</li>
                  </ul>
                </div>
              </div>
              <CodeBlock
                title="CLI Example — Validate, Open PR, Approve, Merge & Rollback (API Key from /access)"
                code={`# $API_KEY & $API_SECRET = RBAC-scoped API Key created under Users & Access (/access)

# 1. Validate Working Draft without publishing
curl -sf -X POST -H "X-Velda-Api-Key: $API_KEY" -H "X-Velda-Api-Secret: $API_SECRET" \\
  https://cp.internal:8080/api/v1/sync/validate

# 2. Open, approve, and merge a Draft PR
PR_ID=$(curl -sf -X POST -H "X-Velda-Api-Key: $API_KEY" -H "X-Velda-Api-Secret: $API_SECRET" \\
  -H "Content-Type: application/json" \\
  -d '{"title":"Enable rate-limit on /api","kind":"draft_release"}' \\
  https://cp.internal:8080/api/v1/changes/prs | jq -r .id)
curl -sf -X POST -H "X-Velda-Api-Key: $API_KEY" -H "X-Velda-Api-Secret: $API_SECRET" \\
  -d '{"comment":"LGTM"}' https://cp.internal:8080/api/v1/changes/prs/$PR_ID/approve
curl -sf -X POST -H "X-Velda-Api-Key: $API_KEY" -H "X-Velda-Api-Secret: $API_SECRET" \\
  https://cp.internal:8080/api/v1/changes/prs/$PR_ID/merge

# 3. Instant atomic rollback to revision #42
curl -sf -X POST -H "X-Velda-Api-Key: $API_KEY" -H "X-Velda-Api-Secret: $API_SECRET" \\
  https://cp.internal:8080/api/v1/releases/42/rollback`}
              />
            </div>
          </Panel>

          <Panel
            title="Zero-Downtime Master Key Rotation & RBAC Matrix"
            subtitle="AES-256-GCM encryption across 8 secret-bearing tables with fallback decryption via VELDA_CP_SECRET_KEY_PREV"
            actions={
              <Button size="sm" variant="secondary" onClick={() => navigate('/access')}>
                Users &amp; Access <ExternalLink className="w-3 h-3" />
              </Button>
            }
          >
            <div className="space-y-4">
              <div className="text-[12.5px] text-slate-600 dark:text-[#A6ADC8] leading-relaxed">
                <span className="font-semibold text-slate-900 dark:text-[#F0F2F5] inline-flex items-center gap-1.5 mr-1">
                  <KeyRound className="w-3.5 h-3.5 text-amber-500" /> Covered tables:
                </span>
                <code>tls_profiles</code>, <code>etps</code>, <code>plugins</code>, <code>containers</code>, <code>upstreams</code>, <code>obs_connections</code>, <code>iam_*</code> sealed tables, and <code>copilot_settings</code>.
              </div>

              <CodeBlock
                title="Example — 4-Step Zero-Downtime Master Key Rotation"
                code={`# Step 1: Set new primary key and keep previous key in VELDA_CP_SECRET_KEY_PREV
VELDA_CP_SECRET_KEY="<NEW_32B_KEY>"
VELDA_CP_SECRET_KEY_PREV="<OLD_32B_KEY>"

# Step 2: Rolling-restart velda-cp (reads decrypt seamlessly via fallback)
sudo systemctl restart velda-cp

# Step 3: Re-encrypt all stored secrets under the new primary key atomically (requires admin API Key from /access)
curl -sf -X POST -H "X-Velda-Api-Key: $API_KEY" -H "X-Velda-Api-Secret: $API_SECRET" https://cp.internal:8080/api/v1/config/rekey

# Step 4: Remove VELDA_CP_SECRET_KEY_PREV and restart velda-cp`}
              />

              <Table headers={['System Role', 'Scope', 'Intended Use']}>
                {SYSTEM_ROLES.map((r) => (
                  <tr key={r.role}>
                    <td className="py-2 px-3 mono font-semibold text-slate-900 dark:text-[#F0F2F5]">{r.role}</td>
                    <td className="py-2 px-3 mono text-[11.5px] text-slate-600 dark:text-[#A6ADC8]">{r.scope}</td>
                    <td className="py-2 px-3 text-[12px] text-slate-700 dark:text-[#CCCCDC]">{r.notes}</td>
                  </tr>
                ))}
              </Table>
            </div>
          </Panel>

          <Panel
            title="Backup, Selective Export & Dry-Run DR Restore"
            subtitle="Round-trip portable JSON bundles validated in zero-write rollback transactions before applying"
            actions={
              <Button size="sm" variant="secondary" onClick={() => navigate('/config-ops')}>
                Import / Export <ExternalLink className="w-3 h-3" />
              </Button>
            }
          >
            <div className="space-y-3 text-[12px] text-slate-600 dark:text-[#A6ADC8]">
              <p className="leading-relaxed">
                Choose any combination of domains via <code>?include=listeners,upstreams,routes,plugins,etp,tls,active_release,releases,commits,prs,discussions,roles,obs_connections</code>. Always run <code>?dry_run=true</code> first: Control Plane validates every schema and runs the full DB transaction then rolls it back with zero mutations.
              </p>
              <CodeBlock
                title="Example — Selective Export, Dry-Run Check & DR Restore"
                code={`# Export all gateway domains + active release (using RBAC API Key from /access)
curl -sf -H "X-Velda-Api-Key: $API_KEY" -H "X-Velda-Api-Secret: $API_SECRET" \\
  "https://cp.internal:8080/api/v1/config/export?include=listeners,upstreams,containers,routes,plugins,etp,tls,active_release" \\
  -o velda-backup.json

# Dry-run validate before mutating Working Draft (0 DB writes)
jq '. + {mode: "merge"}' velda-backup.json | \\
  curl -sf -X POST -H "X-Velda-Api-Key: $API_KEY" -H "X-Velda-Api-Secret: $API_SECRET" -H "Content-Type: application/json" \\
  --data-binary @- "https://cp.internal:8080/api/v1/config/import?dry_run=true"

# Apply to Working Draft (merge = upsert by ID, replace = wipe draft and load bundle)
jq '. + {mode: "replace"}' velda-backup.json | \\
  curl -sf -X POST -H "X-Velda-Api-Key: $API_KEY" -H "X-Velda-Api-Secret: $API_SECRET" -H "Content-Type: application/json" \\
  --data-binary @- "https://cp.internal:8080/api/v1/config/import"`}
              />
            </div>
          </Panel>
        </div>
      )}

      {/* TAB 7: DEPLOY, ENV & PLAYBOOKS */}
      {activeTab === 'operations' && (
        <div className="space-y-4">
          <Panel
            title="Runtime Environment Variables & Production .env Examples"
            subtitle="Complete configuration knobs for velda-cp, velda-sync, and velda-edge"
          >
            <div className="space-y-3">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <TabBar<'cp' | 'sync' | 'edge'>
                  active={envTab}
                  onChange={setEnvTab}
                  tabs={[
                    { key: 'cp', label: 'velda-cp', count: ENV_VARS_CP.length },
                    { key: 'sync', label: 'velda-sync', count: ENV_VARS_SYNC.length },
                    { key: 'edge', label: 'velda-edge', count: ENV_VARS_EDGE.length },
                  ]}
                />
                <div className="relative w-64">
                  <Search className="w-3.5 h-3.5 text-slate-400 absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
                  <input
                    type="text"
                    value={envSearch}
                    onChange={(e) => setEnvSearch(e.target.value)}
                    placeholder="Filter env vars…"
                    className="w-full h-8 pl-8 pr-3 rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#141619] text-xs text-[#24292E] dark:text-[#F0F2F5] placeholder:text-slate-400 focus:outline-none focus:border-[var(--velda-accent)]"
                  />
                </div>
              </div>

              {envTab === 'cp' && <EnvTable rows={ENV_VARS_CP} filter={envSearch} />}
              {envTab === 'sync' && <EnvTable rows={ENV_VARS_SYNC} filter={envSearch} />}
              {envTab === 'edge' && <EnvTable rows={ENV_VARS_EDGE} filter={envSearch} />}

              <CodeBlock
                title={
                  envTab === 'cp'
                    ? 'Example — /etc/velda/velda-cp.env (Multi-Replica PostgreSQL HA + mTLS)'
                    : envTab === 'sync'
                      ? 'Example — /etc/velda/velda-sync.env (Control Plane mTLS Pull)'
                      : 'Example — /etc/velda/velda-edge.env (Autonomous Data Plane)'
                }
                code={
                  envTab === 'cp'
                    ? `VELDA_CP_ADMIN_ADDR=0.0.0.0:8080
VELDA_CP_SYNC_ADDR=0.0.0.0:8443
VELDA_CP_DATABASE_URL=postgres://velda:STRONG_PASS@pg.internal:5432/velda_cp?sslmode=verify-full
VELDA_CP_SECRET_KEY=<32-byte-hex-or-base64-secret>
VELDA_CP_ADMIN_TLS_CERT_FILE=/etc/velda/tls/cp-admin.crt
VELDA_CP_ADMIN_TLS_KEY_FILE=/etc/velda/tls/cp-admin.key
VELDA_CP_SYNC_TLS_CERT_FILE=/etc/velda/tls/cp-sync.crt
VELDA_CP_SYNC_TLS_KEY_FILE=/etc/velda/tls/cp-sync.key
VELDA_CP_SYNC_TLS_CLIENT_CA_FILE=/etc/velda/tls/sync-client-ca.crt
VELDA_CP_AUDIT_RETENTION_DAYS=90`
                    : envTab === 'sync'
                      ? `VELDA_SYNC_MODE=control_plane
VELDA_CONTROL_PLANE_ENDPOINT=https://cp.internal:8443/api/v1/sync/snapshot
VELDA_STORAGE_DIR=/var/lib/velda
VELDA_STAGING_DIR=/var/lib/velda/staging
VELDA_SOCKET_PATH=/run/velda/edge.sock
VELDA_POLL_INTERVAL_MS=2000
VELDA_SYNC_API_KEY=<api-key-from-/access>
VELDA_SYNC_API_SECRET=<api-secret-from-/access>
VELDA_CA_CERT=/etc/velda/tls/cp-ca.crt
VELDA_CLIENT_CERT=/etc/velda/tls/sync-client.crt
VELDA_CLIENT_KEY=/etc/velda/tls/sync-client.key
VELDA_SYNC_LOG_LEVEL=info`
                      : `VELDA_STORAGE_DIR=/var/lib/velda
VELDA_SOCKET_PATH=/run/velda/edge.sock
RUST_LOG=info`
                }
              />

              <CodeBlock
                title="Systemd Non-Root Installation (deploy/systemd/*.service)"
                code={`sudo useradd --system --no-create-home --shell /usr/sbin/nologin velda
sudo install -d -o velda -g velda -m 0750 /etc/velda /var/lib/velda /var/lib/velda-cp /run/velda
sudo cp deploy/systemd/velda-{edge,sync,cp}.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now velda-cp velda-edge velda-sync`}
              />
            </div>
          </Panel>

          <Panel
            title="Prometheus Metrics, Incident Playbooks & Production Go-Live Checklist"
            subtitle="Alerting signals, step-by-step incident recovery, and pre-launch verification"
            actions={
              <div className="flex items-center gap-1.5">
                <Button size="sm" variant="ghost" onClick={() => navigate('/obs/metrics')}>
                  <Activity className="w-3.5 h-3.5" /> Metrics
                </Button>
                <Button size="sm" variant="ghost" onClick={() => navigate('/obs/logs')}>
                  Logs
                </Button>
                <Button size="sm" variant="ghost" onClick={() => navigate('/obs/tracing')}>
                  Tracing
                </Button>
              </div>
            }
          >
            <div className="space-y-5">
              <div className="space-y-2">
                <div className="text-xs font-semibold text-slate-900 dark:text-[#F0F2F5]">Key Prometheus Metrics</div>
                <Table headers={['Metric', 'Source', 'Type', 'Description']}>
                  {PROMETHEUS_METRICS.map((m) => (
                    <tr key={m.metric}>
                      <td className="py-2 px-3 mono text-[11.5px] font-medium text-slate-900 dark:text-[#F0F2F5]">
                        {m.metric}
                      </td>
                      <td className="py-2 px-3 text-[11.5px] text-slate-500">{m.source}</td>
                      <td className="py-2 px-3">
                        <Badge tone="neutral" className="mono text-[10px]">
                          {m.type}
                        </Badge>
                      </td>
                      <td className="py-2 px-3 text-[12px] text-slate-600 dark:text-[#A6ADC8]">{m.desc}</td>
                    </tr>
                  ))}
                </Table>
              </div>

              <div className="space-y-2.5">
                <div className="text-xs font-semibold text-slate-900 dark:text-[#F0F2F5]">Incident Playbooks</div>
                <div className="space-y-2.5">
                  {INCIDENT_PLAYBOOKS.map((pb) => (
                    <div
                      key={pb.id}
                      className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/40 dark:bg-[#111217]/70 p-3 space-y-2"
                    >
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <div className="font-semibold text-[13px] text-slate-900 dark:text-[#F0F2F5]">{pb.title}</div>
                        <Badge tone={pb.severity}>
                          {pb.severity === 'red' ? 'P1 / Critical' : pb.severity === 'amber' ? 'P2 / High' : 'Operational'}
                        </Badge>
                      </div>
                      <div className="grid grid-cols-1 md:grid-cols-2 gap-2 text-[12px]">
                        <div>
                          <span className="font-medium text-slate-500 dark:text-[#8E95A5]">Symptom:</span>{' '}
                          <span className="text-slate-700 dark:text-[#CCCCDC]">{pb.symptom}</span>
                        </div>
                        <div>
                          <span className="font-medium text-slate-500 dark:text-[#8E95A5]">Root Cause:</span>{' '}
                          <span className="text-slate-700 dark:text-[#CCCCDC]">{pb.cause}</span>
                        </div>
                      </div>
                      <ol className="list-decimal pl-5 space-y-1 text-[12px] text-slate-700 dark:text-[#CCCCDC]">
                        {pb.steps.map((s) => (
                          <li key={s}>{s}</li>
                        ))}
                      </ol>
                      {pb.command && <CodeBlock title="Recovery Command" code={pb.command} />}
                    </div>
                  ))}
                </div>
              </div>

              <div className="space-y-2">
                <div className="flex items-center justify-between">
                  <div className="text-xs font-semibold text-slate-900 dark:text-[#F0F2F5] flex items-center gap-1.5">
                    <ShieldCheck className="w-4 h-4 text-emerald-500" /> Production Go-Live Checklist
                  </div>
                  <Badge tone={checkedIds.length === PROD_CHECKLIST.length ? 'green' : 'neutral'} className="mono">
                    {checkedIds.length}/{PROD_CHECKLIST.length} complete
                  </Badge>
                </div>
                <div className="space-y-1.5">
                  {PROD_CHECKLIST.map((item) => {
                    const done = checkedIds.includes(item.id);
                    return (
                      <button
                        key={item.id}
                        type="button"
                        onClick={() => toggleCheck(item.id)}
                        className={`w-full flex items-start gap-2.5 rounded border px-3 py-2 text-left text-[12px] transition-colors cursor-pointer ${
                          done
                            ? 'border-emerald-500/35 bg-emerald-500/8 text-slate-500 dark:text-[#8E95A5] line-through'
                            : 'border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] text-slate-800 dark:text-[#CCCCDC] hover:border-slate-300 dark:hover:border-[#3c434d]'
                        }`}
                      >
                        {done ? (
                          <CheckSquare className="w-4 h-4 text-emerald-500 shrink-0 mt-0.5" />
                        ) : (
                          <Square className="w-4 h-4 text-slate-400 shrink-0 mt-0.5" />
                        )}
                        <span>{item.label}</span>
                      </button>
                    );
                  })}
                </div>
              </div>
            </div>
          </Panel>
        </div>
      )}
    </div>
  );
}
