import { useEffect, useMemo, useState } from 'react';
import { useNavigate, useSearchParams } from 'react-router-dom';
import { toast } from 'sonner';
import {
  Activity,
  AlertTriangle,
  ArrowRight,
  Bell,
  BookOpen,
  Box,
  Cable,
  Check,
  CheckSquare,
  ChevronDown,
  ChevronRight,
  Copy,
  Cpu,
  ExternalLink,
  FileJson,
  FileText,
  GitBranch,
  GitPullRequest,
  History,
  KeyRound,
  Maximize2,
  Plug,
  Puzzle,
  Radio,
  Route as RouteIcon,
  ScrollText,
  Search,
  Server,
  ShieldCheck,
  Square,
  X,
} from 'lucide-react';
import { apiRequest, copyToClipboard } from '../../api/client';
import type { ListResponse, PluginCatalogEntry } from '../../api/types';
import { Badge, Button, PageHeader, Panel, Table } from '../../components/ui';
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
  type FieldDoc,
} from './data';
import {
  AI_KEY_EXAMPLE,
  CONTAINER_EXAMPLE,
  EXAMPLE_E2E_BUNDLE,
  LISTENER_EXAMPLES,
  LLM_UPSTREAM_EXAMPLE,
  OBS_ALERT_RULE_EXAMPLE,
  OBS_CONNECTION_EXAMPLE,
  ROUTE_EXAMPLE_CONTAINER,
  ROUTE_EXAMPLE_L4,
  ROUTE_EXAMPLE_L7,
  TLS_EXAMPLE_MTLS,
  UPSTREAM_EXAMPLES,
  buildEtpExample,
  buildPluginGuide,
} from './examples';
import {
  LEGACY_TAB_MAP,
  RUNBOOK_GROUPS,
  RUNBOOK_SECTIONS,
  SECTION_BY_ID,
  type RunbookRelation,
  type RunbookTabId,
} from './sections';

const TAB_ICONS: Record<RunbookTabId, typeof BookOpen> = {
  arch: BookOpen,
  listeners: Radio,
  upstreams: Server,
  routes: RouteIcon,
  plugins: Puzzle,
  containers: Box,
  etps: Cable,
  tls: ShieldCheck,
  'llm-upstreams': Cpu,
  'ai-keys': KeyRound,
  'obs-metrics': Activity,
  'obs-logs': FileText,
  'obs-tracing': GitBranch,
  'obs-alerts': Bell,
  'obs-connections': Plug,
  changes: GitPullRequest,
  releases: History,
  'config-ops': FileJson,
  audit: ScrollText,
  access: KeyRound,
};

const RELATION_META: Record<
  RunbookRelation['direction'],
  { label: string; tone: 'blue' | 'amber' | 'green' | 'purple' }
> = {
  feeds: { label: 'Feeds into', tone: 'green' },
  depends: { label: 'Depends on', tone: 'blue' },
  syncs: { label: 'Integrates with', tone: 'purple' },
  governs: { label: 'Governed by', tone: 'amber' },
};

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

function SchemaTable({ rows }: { rows: FieldDoc[] }) {
  return (
    <Table headers={['Field', 'Type', 'Allowed Values', 'Operational Notes']}>
      {rows.map((row) => (
        <tr key={row.field} className="hover:bg-slate-50 dark:hover:bg-gf-elevated/50">
          <td className="py-2 px-3 mono text-[12px] font-medium text-slate-900 dark:text-[#F0F2F5] whitespace-nowrap">
            {row.field}
            {row.required && (
              <Badge tone="amber" className="ml-1.5 text-[10px]">
                req
              </Badge>
            )}
          </td>
          <td className="py-2 px-3 mono text-[11.5px] text-slate-600 dark:text-[#8E95A5] whitespace-nowrap">
            {row.type}
          </td>
          <td className="py-2 px-3 mono text-[11px] text-slate-700 dark:text-[#B8C0CC]">{row.values}</td>
          <td className="py-2 px-3 text-[12.5px] text-slate-700 dark:text-[#CCCCDC]">{row.notes}</td>
        </tr>
      ))}
    </Table>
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

function resolveTab(raw: string | null): RunbookTabId {
  if (!raw) return 'arch';
  if (raw in SECTION_BY_ID) return raw as RunbookTabId;
  if (raw in LEGACY_TAB_MAP) return LEGACY_TAB_MAP[raw];
  return 'arch';
}

export function RunbookPage() {
  const navigate = useNavigate();
  const [searchParams, setSearchParams] = useSearchParams();
  const activeTab = resolveTab(searchParams.get('tab'));
  const section = SECTION_BY_ID[activeTab];

  const [navFilter, setNavFilter] = useState('');
  const [zoomOpen, setZoomOpen] = useState(false);

  const [listenerEx, setListenerEx] = useState<keyof typeof LISTENER_EXAMPLES>('http');
  const [upstreamEx, setUpstreamEx] = useState<keyof typeof UPSTREAM_EXAMPLES>('l7_endpoints');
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
      const saved = localStorage.getItem('velda.runbook.checklist');
      return saved ? (JSON.parse(saved) as string[]) : [];
    } catch {
      return [];
    }
  });

  useEffect(() => {
    apiRequest<ListResponse<PluginCatalogEntry>>('/api/v1/plugins/catalog')
      .then((res) => setPluginCatalog(res.items ?? []))
      .catch(() => {});
  }, []);

  const setActiveTab = (tab: RunbookTabId) => {
    setSearchParams({ tab }, { replace: true });
    window.scrollTo({ top: 0, behavior: 'smooth' });
  };

  const toggleCheck = (id: string) => {
    setCheckedIds((prev) => {
      const next = prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id];
      try {
        localStorage.setItem('velda.runbook.checklist', JSON.stringify(next));
      } catch {}
      return next;
    });
  };

  const filteredGroups = useMemo(() => {
    const q = navFilter.trim().toLowerCase();
    return RUNBOOK_GROUPS.map((g) => ({
      ...g,
      items: RUNBOOK_SECTIONS.filter(
        (s) =>
          s.group === g.id &&
          (!q ||
            s.navLabel.toLowerCase().includes(q) ||
            s.title.toLowerCase().includes(q) ||
            s.subtitle.toLowerCase().includes(q)),
      ),
    })).filter((g) => g.items.length > 0);
  }, [navFilter]);

  const filteredPlugins = useMemo(() => {
    const q = pluginSearch.trim().toLowerCase();
    return pluginCatalog.filter((p) => {
      if (pluginPhase !== 'all' && p.phase !== pluginPhase) return false;
      if (!q) return true;
      return (
        p.kind.toLowerCase().includes(q) ||
        p.category.toLowerCase().includes(q) ||
        p.description.toLowerCase().includes(q)
      );
    });
  }, [pluginCatalog, pluginPhase, pluginSearch]);

  const filteredEtps = useMemo(() => {
    const q = etpSearch.trim().toLowerCase();
    return ETP_CATALOG.filter((item) => {
      if (etpCat !== 'all' && item.category !== etpCat) return false;
      if (!q) return true;
      return (
        item.kind.toLowerCase().includes(q) ||
        item.name.toLowerCase().includes(q) ||
        item.tagline.toLowerCase().includes(q)
      );
    });
  }, [etpCat, etpSearch]);

  const activeGroupLabel = RUNBOOK_GROUPS.find((g) => g.id === section.group)?.label ?? 'Runbook';

  return (
    <div className="space-y-4">
      <PageHeader
        title="Operations Runbook & Architecture Guide"
        subtitle="20-module architectural guide mirroring every Console domain, internal invariants, and cross-component relationships"
        badge={
          <div className="flex items-center gap-1.5">
            <Badge tone="purple">20 Modules</Badge>
            <Badge tone="blue">{pluginCatalog.length || 33} Plugins</Badge>
            <Badge tone="neutral">{ETP_CATALOG.length} ETPs</Badge>
          </div>
        }
      />

      {/* Mobile / tablet selector */}
      <div className="lg:hidden">
        <label className="block text-[11px] font-semibold uppercase tracking-wider text-slate-500 dark:text-[#8E95A5] mb-1.5">
          Runbook Module
        </label>
        <select
          value={activeTab}
          onChange={(e) => setActiveTab(e.target.value as RunbookTabId)}
          className="w-full rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#141619] px-3 py-2 text-sm text-slate-900 dark:text-[#F0F2F5]"
        >
          {RUNBOOK_GROUPS.map((g) => (
            <optgroup key={g.id} label={`${g.label} (${g.count})`}>
              {RUNBOOK_SECTIONS.filter((s) => s.group === g.id).map((s) => (
                <option key={s.id} value={s.id}>
                  {s.navLabel}
                </option>
              ))}
            </optgroup>
          ))}
        </select>
      </div>

      <div className="flex items-start gap-5">
        {/* Left grouped vertical navigation rail */}
        <aside className="hidden lg:flex lg:flex-col w-60 shrink-0 sticky top-4 rounded-lg border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#141619] overflow-hidden max-h-[calc(100vh-6rem)]">
          <div className="p-2.5 border-b border-[#DCE1E7] dark:border-[#2C3235]">
            <div className="relative">
              <Search className="w-3.5 h-3.5 text-slate-400 absolute left-2.5 top-1/2 -translate-y-1/2" />
              <input
                type="text"
                value={navFilter}
                onChange={(e) => setNavFilter(e.target.value)}
                placeholder="Filter 20 modules..."
                className="w-full rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-[#F8FAFC] dark:bg-[#0D0E12] pl-8 pr-2.5 py-1.5 text-xs text-slate-800 dark:text-[#F0F2F5] placeholder:text-slate-400 focus:outline-none focus:border-[var(--velda-accent)]"
              />
            </div>
          </div>

          <nav className="overflow-y-auto p-2 space-y-3" aria-label="Runbook Sections">
            {filteredGroups.map((group) => (
              <div key={group.id} className="space-y-0.5">
                <div className="flex items-center justify-between px-2 py-1 text-[10px] font-semibold uppercase tracking-wider text-slate-500 dark:text-[#7E8596]">
                  <span>{group.label}</span>
                  <span className="mono">{group.items.length}</span>
                </div>
                {group.items.map((item) => {
                  const Icon = TAB_ICONS[item.id];
                  const active = item.id === activeTab;
                  const extraCount =
                    item.id === 'plugins'
                      ? pluginCatalog.length || 33
                      : item.id === 'etps'
                        ? ETP_CATALOG.length
                        : null;
                  return (
                    <button
                      key={item.id}
                      type="button"
                      onClick={() => setActiveTab(item.id)}
                      className={`w-full flex items-center justify-between gap-2 px-2.5 py-1.5 rounded-md text-left text-[12.5px] transition-colors cursor-pointer ${
                        active
                          ? 'bg-[var(--velda-accent)]/12 dark:bg-[var(--velda-accent-dark)]/20 text-[var(--velda-accent)] dark:text-[#B9A7FF] font-medium'
                          : 'text-slate-700 dark:text-[#C5CAD6] hover:bg-slate-100 dark:hover:bg-[#1E2128]'
                      }`}
                    >
                      <span className="flex items-center gap-2 min-w-0">
                        <Icon className="w-3.5 h-3.5 shrink-0 opacity-85" />
                        <span className="truncate">{item.navLabel}</span>
                      </span>
                      {extraCount !== null && (
                        <span className="text-[10px] mono px-1.5 py-0.5 rounded bg-slate-100 dark:bg-[#222630] text-slate-500 dark:text-[#9AA3B5]">
                          {extraCount}
                        </span>
                      )}
                    </button>
                  );
                })}
              </div>
            ))}
          </nav>
        </aside>

        {/* Main content pane */}
        <div className="flex-1 min-w-0 space-y-5">
          {/* 1. Hero + Pillars + Title-Free Architecture Diagram */}
          <Panel
            title={section.title}
            subtitle={section.subtitle}
            actions={
              <div className="flex items-center gap-2">
                <Badge tone="neutral">{activeGroupLabel}</Badge>
                {section.routeTo && (
                  <Button size="sm" variant="secondary" onClick={() => navigate(section.routeTo!)}>
                    {section.routeLabel ?? `Open ${section.navLabel}`}
                    <ExternalLink className="w-3.5 h-3.5 ml-1.5" />
                  </Button>
                )}
              </div>
            }
          >
            <div className="space-y-5">
              {/* 3 Technical Pillars */}
              <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
                {section.pillars.map((pillar) => (
                  <div
                    key={pillar.title}
                    className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-[#F8FAFC] dark:bg-[#0D0E12] p-3.5 space-y-1.5"
                  >
                    <div className="text-[12.5px] font-semibold text-slate-900 dark:text-[#F0F2F5]">
                      {pillar.title}
                    </div>
                    <p className="text-[12px] leading-relaxed text-slate-600 dark:text-[#A7B0C0]">{pillar.body}</p>
                  </div>
                ))}
              </div>

              {/* External Diagram Title + Clean Title-Free Diagram Image */}
              <div className="space-y-2">
                <div className="flex items-center justify-between gap-2">
                  <div className="text-[11px] font-semibold uppercase tracking-wider text-slate-600 dark:text-[#A0A8B8]">
                    {section.diagramTitle}
                  </div>
                  <button
                    type="button"
                    onClick={() => setZoomOpen(true)}
                    className="inline-flex items-center gap-1 text-[11px] text-slate-500 hover:text-slate-900 dark:text-[#8E95A5] dark:hover:text-[#F0F2F5] cursor-pointer"
                  >
                    <Maximize2 className="w-3 h-3" />
                    Expand
                  </button>
                </div>
                <div
                  role="button"
                  tabIndex={0}
                  onClick={() => setZoomOpen(true)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter' || e.key === ' ') setZoomOpen(true);
                  }}
                  className="rounded-lg border border-[#DCE1E7] dark:border-[#2C3235] bg-white p-2 overflow-hidden cursor-zoom-in group"
                >
                  <img
                    src={section.diagram}
                    alt={section.diagramTitle}
                    loading="lazy"
                    className="w-full h-auto rounded object-contain transition-transform duration-200 group-hover:scale-[1.005]"
                  />
                </div>
                <p className="text-[12px] leading-relaxed text-slate-600 dark:text-[#9BA4B5]">
                  {section.diagramCaption}
                </p>
              </div>
            </div>
          </Panel>

          {/* 2. Cross-Component Relationships */}
          <Panel
            title="System Relationships & Dependencies"
            subtitle={`How ${section.navLabel} interacts with other Velda Edge subsystems — click any card to jump directly to its runbook`}
          >
            <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
              {section.relationships.map((rel) => {
                const meta = RELATION_META[rel.direction];
                const TargetIcon = TAB_ICONS[rel.targetTab];
                return (
                  <button
                    key={`${rel.targetTab}-${rel.label}`}
                    type="button"
                    onClick={() => setActiveTab(rel.targetTab)}
                    className="group text-left rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-[#F8FAFC] dark:bg-[#0D0E12] hover:border-[var(--velda-accent)] dark:hover:border-[#8B7BFF] p-3.5 transition-colors cursor-pointer"
                  >
                    <div className="flex items-center justify-between gap-2 mb-1.5">
                      <div className="flex items-center gap-2 min-w-0">
                        <TargetIcon className="w-3.5 h-3.5 text-slate-500 dark:text-[#9AA3B5] shrink-0" />
                        <span className="text-[13px] font-semibold text-slate-900 dark:text-[#F0F2F5] truncate">
                          {rel.label}
                        </span>
                      </div>
                      <div className="flex items-center gap-1.5 shrink-0">
                        <Badge tone={meta.tone} className="text-[10px]">
                          {meta.label}
                        </Badge>
                        <ArrowRight className="w-3.5 h-3.5 text-slate-400 group-hover:text-[var(--velda-accent)] group-hover:translate-x-0.5 transition-transform" />
                      </div>
                    </div>
                    <p className="text-[12px] leading-relaxed text-slate-600 dark:text-[#A7B0C0]">{rel.summary}</p>
                  </button>
                );
              })}
            </div>
          </Panel>

          {/* 3. Engineering Invariants & Guardrails */}
          <Panel
            title="Engineering Invariants & Runtime Guardrails"
            subtitle="Hard architectural rules enforced across Control Plane validation and Rust Data Plane execution"
          >
            <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
              {section.invariants.map((inv) => (
                <div
                  key={inv.label}
                  className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#101217] p-3.5 space-y-1"
                >
                  <div className="flex items-center gap-1.5 text-[12.5px] font-semibold text-slate-900 dark:text-[#F0F2F5]">
                    <ShieldCheck className="w-3.5 h-3.5 text-emerald-500 shrink-0" />
                    <span>{inv.label}</span>
                  </div>
                  <p className="text-[12px] leading-relaxed text-slate-600 dark:text-[#A7B0C0]">{inv.detail}</p>
                </div>
              ))}
            </div>
          </Panel>

          {/* 4. Domain-Specific Deep Reference, Schemas, Interactive Catalogs & Examples */}
          {activeTab === 'arch' && (
            <Panel
              title="End-to-End Platform Planes"
              subtitle="Four isolated serving planes unified under one Control Plane and stateless pull sync"
            >
              <Table headers={['Serving Plane', 'Entry Protocol(s)', 'Target / Execution', 'Key Guarantee']}>
                <tr>
                  <td className="py-2 px-3 font-medium text-slate-900 dark:text-[#F0F2F5]">Traffic Mesh (L4/L7)</td>
                  <td className="py-2 px-3 mono text-xs">tcp, udp, http, http3, grpc_h2, grpc_h3</td>
                  <td className="py-2 px-3 text-xs">Routes → Upstreams (4-stage pool)</td>
                  <td className="py-2 px-3 text-xs">Zero-IO hot path, &lt;10ns per-core pool lease</td>
                </tr>
                <tr>
                  <td className="py-2 px-3 font-medium text-slate-900 dark:text-[#F0F2F5]">Edge Containers</td>
                  <td className="py-2 px-3 mono text-xs">http, http3</td>
                  <td className="py-2 px-3 text-xs">Routes → Stateless .wasm x86-64 JIT</td>
                  <td className="py-2 px-3 text-xs">MMU guard pages, RAM-only ctx.env, scale-to-zero</td>
                </tr>
                <tr>
                  <td className="py-2 px-3 font-medium text-slate-900 dark:text-[#F0F2F5]">ETP Transports</td>
                  <td className="py-2 px-3 mono text-xs">etp (direct) + internal hooks</td>
                  <td className="py-2 px-3 text-xs">44 native pooled external connectors</td>
                  <td className="py-2 px-3 text-xs">vseal:v1 RAM unsealing, zero-alloc pooling</td>
                </tr>
                <tr>
                  <td className="py-2 px-3 font-medium text-slate-900 dark:text-[#F0F2F5]">AI Gateway</td>
                  <td className="py-2 px-3 mono text-xs">ai (OpenAI SSE streaming)</td>
                  <td className="py-2 px-3 text-xs">Exact Model Map → LLM Upstreams + AI Keys</td>
                  <td className="py-2 px-3 text-xs">KV-cache Maglev, fail-closed model scope, 5h/7d quota</td>
                </tr>
              </Table>
            </Panel>
          )}

          {activeTab === 'listeners' && (
            <>
              <Panel title="Listener Schema Reference" subtitle="Exact canonical fields validated identically in CP and Rust">
                <SchemaTable rows={DOMAIN_SCHEMAS.listeners} />
              </Panel>
              <Panel
                title="Production Listener JSON Examples"
                subtitle="Switch between HTTP/1+2, HTTP/3 QUIC, gRPC H2, L4 TCP, AF_XDP, and dedicated AI Gateway listeners"
              >
                <div className="space-y-3">
                  <div className="flex flex-wrap gap-1.5">
                    {(
                      [
                        ['http', 'HTTP/1+2 (TLS)'],
                        ['http3', 'HTTP/3 (QUIC)'],
                        ['grpc', 'gRPC (H2)'],
                        ['tcp', 'L4 TCP'],
                        ['xdp', 'AF_XDP (Zero-Copy)'],
                        ['ai', 'AI Gateway'],
                      ] as const
                    ).map(([key, label]) => (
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
                  <p className="text-xs text-slate-600 dark:text-[#9BA4B5]">{LISTENER_EXAMPLES[listenerEx].summary}</p>
                  <CodeBlock title={LISTENER_EXAMPLES[listenerEx].title} code={LISTENER_EXAMPLES[listenerEx].code} />
                </div>
              </Panel>
            </>
          )}

          {activeTab === 'upstreams' && (
            <>
              <Panel title="Upstream Schema Reference" subtitle="Mandatory timeouts, sharded pool, health check, and L7 buffer fields">
                <SchemaTable rows={DOMAIN_SCHEMAS.upstreams} />
              </Panel>
              <Panel title="Load Balancing Algorithms (velda-lb)" subtitle="Pure in-memory, zero-allocation endpoint selection">
                <Table headers={['Algorithm', 'Recommended Workload']}>
                  {LB_ALGORITHMS.map((lb) => (
                    <tr key={lb.name}>
                      <td className="py-2 px-3 mono text-xs font-medium text-slate-900 dark:text-[#F0F2F5] whitespace-nowrap">
                        {lb.name}
                      </td>
                      <td className="py-2 px-3 text-xs text-slate-700 dark:text-[#CCCCDC]">{lb.bestFor}</td>
                    </tr>
                  ))}
                </Table>
              </Panel>
              <Panel title="Production Upstream JSON Examples" subtitle="Static endpoints, DNS-discovered gRPC, and L4 TCP">
                <div className="space-y-3">
                  <div className="flex flex-wrap gap-1.5">
                    {(
                      [
                        ['l7_endpoints', 'L7 HTTP/1.1 Pool'],
                        ['dns_grpc', 'DNS gRPC Stream'],
                        ['tcp_l4', 'L4 TCP Pool'],
                      ] as const
                    ).map(([key, label]) => (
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
                  <p className="text-xs text-slate-600 dark:text-[#9BA4B5]">{UPSTREAM_EXAMPLES[upstreamEx].summary}</p>
                  <CodeBlock title={UPSTREAM_EXAMPLES[upstreamEx].title} code={UPSTREAM_EXAMPLES[upstreamEx].code} />
                </div>
              </Panel>
            </>
          )}

          {activeTab === 'routes' && (
            <>
              <Panel title="Route Schema Reference" subtitle="Compiled into immutable per-listener Radix trees and L4 dispatch tables">
                <SchemaTable rows={DOMAIN_SCHEMAS.routes} />
              </Panel>
              <Panel title="Route Dispatch JSON Examples" subtitle="L7 Upstream route, L7 Wasm Container route, and L4 TCP pass-through">
                <div className="space-y-4">
                  <CodeBlock title="L7 HTTP Route -> Upstream Pool + Phased Plugins" code={ROUTE_EXAMPLE_L7} />
                  <CodeBlock title="L7 HTTP Route -> Stateless Wasm Container" code={ROUTE_EXAMPLE_CONTAINER} />
                  <CodeBlock title="L4 Direct TCP Pass-Through Route" code={ROUTE_EXAMPLE_L4} />
                </div>
              </Panel>
            </>
          )}

          {activeTab === 'plugins' && (
            <>
              <Panel
                title="Critical Plugin Validation Invariants"
                subtitle="Enforced identically in Go Control Plane pre-flight and Rust Data Plane compiler"
              >
                <Table headers={['Plugin Kind', 'Enforced Invariant']}>
                  {PLUGIN_INVARIANTS.map((item) => (
                    <tr key={item.kind}>
                      <td className="py-2 px-3 mono text-xs font-medium text-slate-900 dark:text-[#F0F2F5] whitespace-nowrap">
                        {item.kind}
                      </td>
                      <td className="py-2 px-3 text-xs text-slate-700 dark:text-[#CCCCDC]">{item.rule}</td>
                    </tr>
                  ))}
                </Table>
              </Panel>

              <Panel
                title={`Interactive Plugin Catalog (${filteredPlugins.length} / ${pluginCatalog.length || 33})`}
                subtitle="Filter by execution phase or keyword; click any plugin to inspect usage guidance and copyable JSON"
              >
                <div className="space-y-3">
                  <div className="flex flex-wrap items-center gap-2">
                    <div className="relative flex-1 min-w-[200px]">
                      <Search className="w-3.5 h-3.5 text-slate-400 absolute left-2.5 top-1/2 -translate-y-1/2" />
                      <input
                        type="text"
                        value={pluginSearch}
                        onChange={(e) => setPluginSearch(e.target.value)}
                        placeholder="Search plugins (waf, jwt, rate_limit, cache, log_exporter...)"
                        className="w-full rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-[#F8FAFC] dark:bg-[#0D0E12] pl-8 pr-3 py-1.5 text-xs text-slate-800 dark:text-[#F0F2F5]"
                      />
                    </div>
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

                  <div className="divide-y divide-[#DCE1E7] dark:divide-[#2C3235] rounded-md border border-[#DCE1E7] dark:border-[#2C3235]">
                    {filteredPlugins.map((p) => {
                      const open = expandedPlugin === p.kind;
                      const guide = buildPluginGuide(p);
                      return (
                        <div key={p.kind} className="bg-white dark:bg-[#101217]">
                          <button
                            type="button"
                            onClick={() => setExpandedPlugin(open ? null : p.kind)}
                            className="w-full flex items-center justify-between gap-3 px-3.5 py-2.5 text-left hover:bg-slate-50 dark:hover:bg-[#171A21] cursor-pointer"
                          >
                            <div className="flex items-center gap-2.5 min-w-0">
                              {open ? (
                                <ChevronDown className="w-3.5 h-3.5 text-slate-400 shrink-0" />
                              ) : (
                                <ChevronRight className="w-3.5 h-3.5 text-slate-400 shrink-0" />
                              )}
                              <span className="mono text-xs font-semibold text-slate-900 dark:text-[#F0F2F5]">
                                {p.kind}
                              </span>
                              <span className="text-xs text-slate-500 dark:text-[#9AA3B5] truncate">
                                {p.description}
                              </span>
                            </div>
                            <Badge tone={phaseTone(p.phase as PluginPhase)} className="shrink-0">
                              {p.phase}
                            </Badge>
                          </button>
                          {open && (
                            <div className="px-4 pb-4 pt-1 space-y-2.5 bg-[#F8FAFC] dark:bg-[#0D0E12] border-t border-[#DCE1E7] dark:border-[#2C3235]">
                              <p className="text-xs leading-relaxed text-slate-700 dark:text-[#C5CAD6]">
                                {guide.whenToUse}
                              </p>
                              <CodeBlock title={`Plugin Example: ${p.kind}`} code={guide.exampleJson} />
                            </div>
                          )}
                        </div>
                      );
                    })}
                    {filteredPlugins.length === 0 && (
                      <div className="py-8 text-center text-xs text-slate-500">No plugins match your filter.</div>
                    )}
                  </div>
                </div>
              </Panel>
            </>
          )}

          {activeTab === 'containers' && (
            <>
              <Panel title="Wasm Container Schema Reference" subtitle="Stateless JIT sandbox limits, sealed ctx.env, and ETP allowlist">
                <SchemaTable rows={DOMAIN_SCHEMAS.containers} />
              </Panel>
              <Panel title="Container Definition & Route Binding Example" subtitle="Attach any enabled container to an L7 route target">
                <div className="space-y-4">
                  <CodeBlock title="Stateless .wasm Container Spec" code={CONTAINER_EXAMPLE} />
                  <CodeBlock title="Binding Container to an L7 Route" code={ROUTE_EXAMPLE_CONTAINER} />
                </div>
              </Panel>
            </>
          )}

          {activeTab === 'etps' && (
            <Panel
              title={`Interactive ETP Transport Catalog (${filteredEtps.length} / ${ETP_CATALOG.length})`}
              subtitle="Filter by infrastructure category or keyword; click any provider to inspect its pooled JSON spec"
            >
              <div className="space-y-3">
                <div className="flex flex-wrap items-center gap-2">
                  <div className="relative flex-1 min-w-[200px]">
                    <Search className="w-3.5 h-3.5 text-slate-400 absolute left-2.5 top-1/2 -translate-y-1/2" />
                    <input
                      type="text"
                      value={etpSearch}
                      onChange={(e) => setEtpSearch(e.target.value)}
                      placeholder="Search ETPs (valkey, postgres, loki, clickhouse, kafka, s3, otlp...)"
                      className="w-full rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-[#F8FAFC] dark:bg-[#0D0E12] pl-8 pr-3 py-1.5 text-xs text-slate-800 dark:text-[#F0F2F5]"
                    />
                  </div>
                  <Button size="sm" variant={etpCat === 'all' ? 'primary' : 'secondary'} onClick={() => setEtpCat('all')}>
                    All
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

                <div className="divide-y divide-[#DCE1E7] dark:divide-[#2C3235] rounded-md border border-[#DCE1E7] dark:border-[#2C3235]">
                  {filteredEtps.map((item) => {
                    const open = expandedEtp === item.kind;
                    return (
                      <div key={item.kind} className="bg-white dark:bg-[#101217]">
                        <button
                          type="button"
                          onClick={() => setExpandedEtp(open ? null : item.kind)}
                          className="w-full flex items-center justify-between gap-3 px-3.5 py-2.5 text-left hover:bg-slate-50 dark:hover:bg-[#171A21] cursor-pointer"
                        >
                          <div className="flex items-center gap-2.5 min-w-0">
                            {open ? (
                              <ChevronDown className="w-3.5 h-3.5 text-slate-400 shrink-0" />
                            ) : (
                              <ChevronRight className="w-3.5 h-3.5 text-slate-400 shrink-0" />
                            )}
                            <img src={item.iconUrl} alt="" className="w-4 h-4 shrink-0 object-contain" />
                            <span className="mono text-xs font-semibold text-slate-900 dark:text-[#F0F2F5]">
                              {item.kind}
                            </span>
                            <span className="text-xs font-medium text-slate-700 dark:text-[#D5DAE5]">{item.name}</span>
                            <span className="text-xs text-slate-500 dark:text-[#9AA3B5] truncate">{item.tagline}</span>
                          </div>
                          <Badge tone="neutral" className="shrink-0">
                            {item.category}
                          </Badge>
                        </button>
                        {open && (
                          <div className="px-4 pb-4 pt-1 space-y-2.5 bg-[#F8FAFC] dark:bg-[#0D0E12] border-t border-[#DCE1E7] dark:border-[#2C3235]">
                            <p className="text-xs leading-relaxed text-slate-700 dark:text-[#C5CAD6]">{item.tagline}</p>
                            <CodeBlock title={`ETP Example: ${item.kind}`} code={buildEtpExample(item)} />
                          </div>
                        )}
                      </div>
                    );
                  })}
                  {filteredEtps.length === 0 && (
                    <div className="py-8 text-center text-xs text-slate-500">No ETP transports match your filter.</div>
                  )}
                </div>
              </div>
            </Panel>
          )}

          {activeTab === 'tls' && (
            <>
              <Panel title="TLS Profile Schema Reference" subtitle="Automatic X.509 metadata extraction, mTLS CA bundles, and expiry alerts">
                <SchemaTable rows={DOMAIN_SCHEMAS.tls} />
              </Panel>
              <Panel title="Production TLS / mTLS Profile Example" subtitle="Enforces TLS 1.3/1.2 with HTTP/3 + HTTP/2 ALPN and optional client CA">
                <CodeBlock title="TLS / mTLS Profile JSON" code={TLS_EXAMPLE_MTLS} />
              </Panel>
            </>
          )}

          {activeTab === 'llm-upstreams' && (
            <>
              <Panel title="LLM Upstream Schema Reference" subtitle="Dedicated OpenAI-compatible inference pool table">
                <SchemaTable rows={DOMAIN_SCHEMAS.llmUpstreams} />
              </Panel>
              <Panel title="LLM Upstream & AI Listener Binding Example" subtitle="Exact model mapping with KV-cache Maglev affinity and sealed provider key">
                <div className="space-y-4">
                  <CodeBlock title="LLM Upstream Inference Pool (vLLM / SGLang)" code={LLM_UPSTREAM_EXAMPLE} />
                  <CodeBlock title="Binding LLM Upstream on an AI Gateway Listener" code={LISTENER_EXAMPLES.ai.code} />
                </div>
              </Panel>
            </>
          )}

          {activeTab === 'ai-keys' && (
            <>
              <Panel title="AI Key Schema Reference" subtitle="Data Plane vda_... tokens with fail-closed model scope and 5h/7d quotas">
                <SchemaTable rows={DOMAIN_SCHEMAS.aiKeys} />
              </Panel>
              <Panel title="AI Key Policy Example & Quota Semantics" subtitle="Limit 0 = Unlimited; Remaining 0 = Exhausted (429)">
                <div className="space-y-3">
                  <CodeBlock title="Scoped AI Key Policy JSON" code={AI_KEY_EXAMPLE} />
                  <CodeBlock
                    title="Client Inference Request Example (Mandatory SSE Streaming)"
                    code={`curl -N https://ai.example.com/v1/chat/completions \\
  -H "Authorization: Bearer vda_<YOUR_AI_KEY>" \\
  -H "Content-Type: application/json" \\
  -d '{
    "model": "llama-3.3-70b-instruct",
    "stream": true,
    "messages": [{ "role": "user", "content": "Explain Velda Edge Hourglass architecture." }]
  }'`}
                  />
                </div>
              </Panel>
            </>
          )}

          {activeTab === 'obs-metrics' && (
            <Panel title="Key Control Plane & Data Plane Prometheus Metrics" subtitle="Scrape /metrics on CP (:8080/:8443) and Data Plane metrics_exporter">
              <Table headers={['Metric Name', 'Source', 'Type', 'Description']}>
                {PROMETHEUS_METRICS.map((m) => (
                  <tr key={m.metric}>
                    <td className="py-2 px-3 mono text-xs font-medium text-slate-900 dark:text-[#F0F2F5]">
                      {m.metric}
                    </td>
                    <td className="py-2 px-3 text-xs text-slate-600 dark:text-[#9AA3B5] whitespace-nowrap">{m.source}</td>
                    <td className="py-2 px-3">
                      <Badge tone="neutral">{m.type}</Badge>
                    </td>
                    <td className="py-2 px-3 text-xs text-slate-700 dark:text-[#CCCCDC]">{m.desc}</td>
                  </tr>
                ))}
              </Table>
            </Panel>
          )}

          {activeTab === 'obs-logs' && (
            <Panel title="Background log_exporter & LogQL Quick Reference" subtitle="Configure once globally — never attach to route.plugins">
              <div className="space-y-3">
                <CodeBlock
                  title="Global log_exporter Plugin (Loki ETP Target)"
                  code={`{
  "id": "prod-loki-logs",
  "kind": "log_exporter",
  "config": {
    "targets": [
      {
        "mode": "etp",
        "etp_id": "loki-main",
        "etp_kind": "loki",
        "format": "json",
        "flush_interval_ms": 1000,
        "max_batch_size": 500
      }
    ]
  },
  "enabled": true
}`}
                />
                <CodeBlock
                  title="Sample LogQL Queries in Console Logs Explorer"
                  code={`# All 5xx responses on edge-https-443
{service="velda-edge", listener_id="edge-https-443"} | json | status >= 500

# Trace correlation by W3C trace_id
{service="velda-edge"} |= "4bf92f3577b34da6a3ce929d0e0e4736"`}
                />
              </div>
            </Panel>
          )}

          {activeTab === 'obs-tracing' && (
            <Panel title="Per-Listener Sampling & OTLP Exporter Example" subtitle="Control trace volume explicitly on each L7/AI listener">
              <CodeBlock
                title="Global trace_exporter Plugin (OTLP Tempo / Jaeger ETP)"
                code={`{
  "id": "prod-otlp-traces",
  "kind": "trace_exporter",
  "config": {
    "targets": [
      {
        "mode": "etp",
        "etp_id": "tempo-otlp-grpc",
        "flush_interval_ms": 1000,
        "max_batch_size": 256
      }
    ]
  },
  "enabled": true
}`}
              />
            </Panel>
          )}

          {activeTab === 'obs-alerts' && (
            <Panel title="Custom Alert Rule Definition Example" subtitle="Evaluated by Control Plane against registered Observability Connections">
              <CodeBlock title="PromQL Alert Rule JSON" code={OBS_ALERT_RULE_EXAMPLE} />
            </Panel>
          )}

          {activeTab === 'obs-connections' && (
            <>
              <Panel title="Observability Connection vs ETP Transport" subtitle="Clear separation between Data Plane telemetry writes and Console reads">
                <Table headers={['Aspect', 'ETP Transport (/etps)', 'Observability Connection (/obs/connections)']}>
                  <tr>
                    <td className="py-2 px-3 font-medium text-xs">Direction</td>
                    <td className="py-2 px-3 text-xs">Data Plane → External Backend (WRITE / Push)</td>
                    <td className="py-2 px-3 text-xs">Control Plane Console / Alerts → Backend (READ / Query)</td>
                  </tr>
                  <tr>
                    <td className="py-2 px-3 font-medium text-xs">Runtime Owner</td>
                    <td className="py-2 px-3 text-xs">velda-edge Shadow Workers (Rust)</td>
                    <td className="py-2 px-3 text-xs">velda-cp Query Proxy (Go)</td>
                  </tr>
                  <tr>
                    <td className="py-2 px-3 font-medium text-xs">Secret Storage</td>
                    <td className="py-2 px-3 text-xs">AES-256-GCM in DB → X25519 vseal:v1 → DP RAM</td>
                    <td className="py-2 px-3 text-xs">AES-256-GCM in DB (never leaves Control Plane)</td>
                  </tr>
                </Table>
              </Panel>
              <Panel title="Connection Registration Example" subtitle="Credentials stay server-side behind Control Plane RBAC">
                <CodeBlock title="Prometheus Connection JSON" code={OBS_CONNECTION_EXAMPLE} />
              </Panel>
            </>
          )}

          {activeTab === 'changes' && (
            <Panel title="Change Request Workflow Commands & APIs" subtitle="Automate PR creation, rebase, and merge in CI/CD pipelines">
              <CodeBlock
                title="Rebase & Merge Change Request via Control Plane API"
                code={`# 1. Validate Working Draft before opening a PR
curl -sf -X POST -H "X-Velda-Api-Key: $API_KEY" -H "X-Velda-Api-Secret: $API_SECRET" \\
  https://cp.internal:8080/api/v1/changes/validate

# 2. Rebase stale PR onto latest live revision (resolves 409 stale_pr_base)
curl -sf -X POST -H "X-Velda-Api-Key: $API_KEY" -H "X-Velda-Api-Secret: $API_SECRET" \\
  https://cp.internal:8080/api/v1/changes/prs/$PR_ID/rebase`}
              />
            </Panel>
          )}

          {activeTab === 'releases' && (
            <>
              <Panel
                title="Deployment Environment Variables Reference"
                subtitle="Filter across velda-cp (Control Plane), velda-sync (Pull Agent), and velda-edge (Data Plane)"
              >
                <div className="space-y-3">
                  <div className="flex flex-wrap items-center gap-2">
                    <Button size="sm" variant={envTab === 'cp' ? 'primary' : 'secondary'} onClick={() => setEnvTab('cp')}>
                      velda-cp ({ENV_VARS_CP.length})
                    </Button>
                    <Button
                      size="sm"
                      variant={envTab === 'sync' ? 'primary' : 'secondary'}
                      onClick={() => setEnvTab('sync')}
                    >
                      velda-sync ({ENV_VARS_SYNC.length})
                    </Button>
                    <Button
                      size="sm"
                      variant={envTab === 'edge' ? 'primary' : 'secondary'}
                      onClick={() => setEnvTab('edge')}
                    >
                      velda-edge ({ENV_VARS_EDGE.length})
                    </Button>
                    <div className="relative flex-1 min-w-[200px]">
                      <Search className="w-3.5 h-3.5 text-slate-400 absolute left-2.5 top-1/2 -translate-y-1/2" />
                      <input
                        type="text"
                        value={envSearch}
                        onChange={(e) => setEnvSearch(e.target.value)}
                        placeholder="Filter environment variables..."
                        className="w-full rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-[#F8FAFC] dark:bg-[#0D0E12] pl-8 pr-3 py-1.5 text-xs text-slate-800 dark:text-[#F0F2F5]"
                      />
                    </div>
                  </div>
                  <EnvTable
                    rows={envTab === 'cp' ? ENV_VARS_CP : envTab === 'sync' ? ENV_VARS_SYNC : ENV_VARS_EDGE}
                    filter={envSearch}
                  />
                </div>
              </Panel>

              <Panel title="Incident Response Playbooks" subtitle="Deterministic runbooks for Day-2 production recovery">
                <div className="space-y-3">
                  {INCIDENT_PLAYBOOKS.map((pb) => (
                    <div
                      key={pb.id}
                      className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-[#F8FAFC] dark:bg-[#0D0E12] p-3.5 space-y-2"
                    >
                      <div className="flex items-center justify-between gap-2">
                        <div className="flex items-center gap-2">
                          <AlertTriangle
                            className={`w-4 h-4 shrink-0 ${
                              pb.severity === 'red'
                                ? 'text-rose-500'
                                : pb.severity === 'amber'
                                  ? 'text-amber-500'
                                  : 'text-blue-500'
                            }`}
                          />
                          <span className="text-[13px] font-semibold text-slate-900 dark:text-[#F0F2F5]">
                            {pb.title}
                          </span>
                        </div>
                        <Badge tone={pb.severity === 'red' ? 'red' : pb.severity === 'amber' ? 'amber' : 'blue'}>
                          {pb.severity.toUpperCase()}
                        </Badge>
                      </div>
                      <div className="text-xs text-slate-600 dark:text-[#A7B0C0]">
                        <strong>Symptom:</strong> {pb.symptom} · <strong>Root cause:</strong> {pb.cause}
                      </div>
                      <ol className="list-decimal list-inside space-y-1 text-xs text-slate-700 dark:text-[#D0D5E0]">
                        {pb.steps.map((s) => (
                          <li key={s}>{s}</li>
                        ))}
                      </ol>
                      {pb.command && <CodeBlock title="Recovery Command" code={pb.command} />}
                    </div>
                  ))}
                </div>
              </Panel>

              <Panel
                title={`Production Go-Live Checklist (${checkedIds.length}/${PROD_CHECKLIST.length})`}
                subtitle="Progress persists locally in your browser"
              >
                <div className="space-y-1.5">
                  {PROD_CHECKLIST.map((item) => {
                    const checked = checkedIds.includes(item.id);
                    return (
                      <button
                        key={item.id}
                        type="button"
                        onClick={() => toggleCheck(item.id)}
                        className="w-full flex items-start gap-2.5 px-2.5 py-2 rounded hover:bg-slate-50 dark:hover:bg-[#171A21] text-left cursor-pointer"
                      >
                        {checked ? (
                          <CheckSquare className="w-4 h-4 text-emerald-500 shrink-0 mt-0.5" />
                        ) : (
                          <Square className="w-4 h-4 text-slate-400 shrink-0 mt-0.5" />
                        )}
                        <span
                          className={`text-xs leading-relaxed ${
                            checked
                              ? 'line-through text-slate-400 dark:text-[#6E7787]'
                              : 'text-slate-700 dark:text-[#D5DAE5]'
                          }`}
                        >
                          {item.label}
                        </span>
                      </button>
                    );
                  })}
                </div>
              </Panel>
            </>
          )}

          {activeTab === 'config-ops' && (
            <Panel
              title="Complete End-to-End Declarative Bundle Example"
              subtitle="Import in mode='merge' (upsert) or mode='replace' (full reconciliation) via /config-ops"
            >
              <CodeBlock title="velda-bundle.json (Listeners + Upstreams + Plugins + Routes)" code={EXAMPLE_E2E_BUNDLE} />
            </Panel>
          )}

          {activeTab === 'audit' && (
            <Panel title="Audited Event Domains" subtitle="Retained in compressed append-only batches (VELDA_CP_AUDIT_RETENTION_DAYS)">
              <Table headers={['Domain', 'Recorded Actions', 'Sensitive Handling']}>
                <tr>
                  <td className="py-2 px-3 font-medium text-xs">Gateway Mesh & AI Drafts</td>
                  <td className="py-2 px-3 text-xs">Create, Update, Delete across Listeners, Upstreams, Routes, Plugins, Containers, ETPs, TLS, LLM Upstreams, AI Keys</td>
                  <td className="py-2 px-3 text-xs">Private keys, credentials, ctx.env secrets & LLM keys redacted</td>
                </tr>
                <tr>
                  <td className="py-2 px-3 font-medium text-xs">Changes & Releases</td>
                  <td className="py-2 px-3 text-xs">PR Open, Comment, Approve, Reject, Rebase, Merge, Release Publish, Emergency Rollback</td>
                  <td className="py-2 px-3 text-xs">Records revision number, SHA-256 hash, actor & client IP</td>
                </tr>
                <tr>
                  <td className="py-2 px-3 font-medium text-xs">Identity & RBAC</td>
                  <td className="py-2 px-3 text-xs">Login, OIDC Callback, 2FA Enable/Disable, Role Assignment, CP API Token Issue/Revoke</td>
                  <td className="py-2 px-3 text-xs">Never logs passwords, TOTP seeds, or plaintext secrets</td>
                </tr>
              </Table>
            </Panel>
          )}

          {activeTab === 'access' && (
            <>
              <Panel title="Built-In System Roles & Least-Privilege Matrix" subtitle="Assign least-privilege roles; combine with OIDC group mapping">
                <Table headers={['Role', 'Permission Scope', 'Operational Purpose']}>
                  {SYSTEM_ROLES.map((r) => (
                    <tr key={r.role}>
                      <td className="py-2 px-3 mono text-xs font-semibold text-slate-900 dark:text-[#F0F2F5]">
                        {r.role}
                      </td>
                      <td className="py-2 px-3 mono text-xs text-slate-600 dark:text-[#9AA3B5]">{r.scope}</td>
                      <td className="py-2 px-3 text-xs text-slate-700 dark:text-[#CCCCDC]">{r.notes}</td>
                    </tr>
                  ))}
                </Table>
              </Panel>
              <Panel title="Control Plane API Tokens vs Data Plane AI Keys" subtitle="Two strictly separate credential planes">
                <Table headers={['Property', 'CP API Token (vld_ak_ / vld_sk_)', 'Data Plane AI Key (vda_...)']}>
                  <tr>
                    <td className="py-2 px-3 font-medium text-xs">Where Managed</td>
                    <td className="py-2 px-3 mono text-xs">/access (Governance)</td>
                    <td className="py-2 px-3 mono text-xs">/ai/keys (AI Gateway)</td>
                  </tr>
                  <tr>
                    <td className="py-2 px-3 font-medium text-xs">Authenticates Against</td>
                    <td className="py-2 px-3 text-xs">Control Plane Admin (:8080) & Sync (:8443)</td>
                    <td className="py-2 px-3 text-xs">velda-edge AI Gateway Listeners (protocol="ai")</td>
                  </tr>
                  <tr>
                    <td className="py-2 px-3 font-medium text-xs">Enforcement</td>
                    <td className="py-2 px-3 text-xs">RBAC permissions (e.g. releases:sync, changes:read)</td>
                    <td className="py-2 px-3 text-xs">Fail-closed model allowlist + 5h/7d token quota ETP</td>
                  </tr>
                </Table>
              </Panel>
            </>
          )}
        </div>
      </div>

      {/* Lightbox modal for diagram zoom */}
      {zoomOpen && (
        <div
          role="dialog"
          aria-modal="true"
          aria-label={section.diagramTitle}
          onClick={() => setZoomOpen(false)}
          className="fixed inset-0 z-50 bg-black/75 backdrop-blur-xs flex items-center justify-center p-4"
        >
          <div
            onClick={(e) => e.stopPropagation()}
            className="max-w-6xl w-full rounded-lg border border-[#2C3235] bg-[#141619] overflow-hidden shadow-2xl"
          >
            <div className="flex items-center justify-between gap-3 px-4 py-2.5 border-b border-[#2C3235]">
              <span className="text-xs font-semibold uppercase tracking-wider text-[#F0F2F5]">
                {section.diagramTitle}
              </span>
              <button
                type="button"
                onClick={() => setZoomOpen(false)}
                className="p-1 rounded text-[#9AA3B5] hover:text-white hover:bg-[#222630] cursor-pointer"
                aria-label="Close diagram preview"
              >
                <X className="w-4 h-4" />
              </button>
            </div>
            <div className="bg-white p-3 max-h-[82vh] overflow-auto">
              <img src={section.diagram} alt={section.diagramTitle} className="w-full h-auto rounded" />
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
