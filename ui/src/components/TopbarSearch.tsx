import { useEffect, useMemo, useRef, useState, type ComponentType } from 'react';
import { useLocation, useNavigate } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import {
  Activity,
  Bell,
  BookOpen,
  Box,
  Cable,
  CornerDownLeft,
  Cpu,
  FileJson,
  FileText,
  GitBranch,
  GitPullRequest,
  History,
  KeyRound,
  LayoutDashboard,
  Moon,
  Plug,
  Puzzle,
  Radio,
  Route as RouteIcon,
  ScrollText,
  Search,
  Server,
  Settings,
  ShieldCheck,
  Sparkles,
  Sun,
  UserCog,
  X,
} from 'lucide-react';
import { useAuth } from '../auth/AuthContext';
import { useSettings } from '../settings/SettingsContext';
import { cn } from './ui';

interface SearchEntry {
  id: string;
  label: string;
  group: 'pages' | 'actions';
  keywords: string;
  path?: string;
  icon: ComponentType<{ className?: string }>;
  perm?: string;
  anyPerm?: string[];
  action: () => void;
}

export function TopbarSearch() {
  const { can } = useAuth();
  const { t } = useTranslation();
  const navigate = useNavigate();
  const location = useLocation();
  const { resolvedTheme, setTheme, setSettingsOpen } = useSettings();

  const [query, setQuery] = useState('');
  const [open, setOpen] = useState(false);
  const [activeIdx, setActiveIdx] = useState(0);
  const containerRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  const entries = useMemo<SearchEntry[]>(() => {
    const go = (to: string) => () => navigate(to);
    const all: SearchEntry[] = [
      { id: 'p-home', label: t('nav.dashboard'), group: 'pages', keywords: 'home dashboard overview status summary', path: '/', icon: LayoutDashboard, action: go('/') },
      { id: 'p-runbook', label: t('nav.runbook'), group: 'pages', keywords: 'runbook docs documentation guide reference env playbooks troubleshooting rekey backup', path: '/runbook', icon: BookOpen, action: go('/runbook') },
      { id: 'p-listeners', label: t('nav.listeners'), group: 'pages', keywords: 'listeners ports tcp udp http grpc ingress', path: '/listeners', icon: Radio, perm: 'listeners:read', action: go('/listeners') },
      { id: 'p-upstreams', label: t('nav.upstreams'), group: 'pages', keywords: 'upstreams backends endpoints load balancer pool', path: '/upstreams', icon: Server, perm: 'upstreams:read', action: go('/upstreams') },
      { id: 'p-routes', label: t('nav.routes'), group: 'pages', keywords: 'routes path host match proxy rules', path: '/routes', icon: RouteIcon, perm: 'routes:read', action: go('/routes') },
      { id: 'p-plugins', label: t('nav.plugins'), group: 'pages', keywords: 'plugins middleware rate limit auth jwt cors cache waf', path: '/plugins', icon: Puzzle, perm: 'plugins:read', action: go('/plugins') },
      { id: 'p-containers', label: t('nav.containers'), group: 'pages', keywords: 'containers workspace artifacts wasm aot compile simulate sandbox native', path: '/containers', icon: Box, perm: 'containers:read', action: go('/containers') },
      { id: 'p-etps', label: t('nav.etps'), group: 'pages', keywords: 'etp transports redis valkey postgres kafka clickhouse hydra vault', path: '/etps', icon: Cable, perm: 'etp:read', action: go('/etps') },
      { id: 'p-tls', label: t('nav.tls'), group: 'pages', keywords: 'tls mtls ssl certificates x509 pem sni', path: '/tls', icon: ShieldCheck, perm: 'tls:read', action: go('/tls') },
      { id: 'p-ai-models', label: t('nav.aiModels'), group: 'pages', keywords: 'ai models guardrail quota openai', path: '/ai/models', icon: Cpu, perm: 'upstreams:read', action: go('/ai/models') },
      { id: 'p-ai-upstreams', label: t('nav.llmUpstreams'), group: 'pages', keywords: 'ai llm upstreams gpu vllm sglang openai kv cache maglev', path: '/ai/upstreams', icon: Cpu, perm: 'upstreams:read', action: go('/ai/upstreams') },
      { id: 'p-ai-keys', label: t('nav.aiKeys'), group: 'pages', keywords: 'ai keys tokens quota 5h 7d openai vda allowlist', path: '/ai/keys', icon: KeyRound, anyPerm: ['tokens:create', 'tokens:delete'], action: go('/ai/keys') },
      { id: 'p-metrics', label: t('nav.metrics'), group: 'pages', keywords: 'metrics promql prometheus charts graphs telemetry', path: '/obs/metrics', icon: Activity, perm: 'observability:metrics:read', action: go('/obs/metrics') },
      { id: 'p-logs', label: t('nav.logs'), group: 'pages', keywords: 'logs loki logql clickhouse elasticsearch access log', path: '/obs/logs', icon: FileText, perm: 'observability:logs:read', action: go('/obs/logs') },
      { id: 'p-tracing', label: t('nav.tracing'), group: 'pages', keywords: 'tracing traces tempo jaeger spans otlp', path: '/obs/tracing', icon: GitBranch, perm: 'observability:traces:read', action: go('/obs/tracing') },
      { id: 'p-alerts', label: t('nav.alerts'), group: 'pages', keywords: 'alerts notifications rules slack discord telegram webhook oom tls expiry', path: '/obs/alerts', icon: Bell, perm: 'observability:alerts:read', action: go('/obs/alerts') },
      { id: 'p-connections', label: t('nav.connections'), group: 'pages', keywords: 'connections observability datasources prometheus loki tempo', path: '/obs/connections', icon: Plug, perm: 'observability:connections:read', action: go('/obs/connections') },
      { id: 'p-changes', label: t('nav.changes'), group: 'pages', keywords: 'changes pull request pr diff commits draft publish', path: '/changes', icon: GitPullRequest, perm: 'changes:read', action: go('/changes') },
      { id: 'p-releases', label: t('nav.releases'), group: 'pages', keywords: 'releases rollback revisions snapshots deploy', path: '/releases', icon: History, anyPerm: ['releases:read', 'releases:sync'], action: go('/releases') },
      { id: 'p-config', label: t('nav.configOps'), group: 'pages', keywords: 'declarative config export import backup json', path: '/config-ops', icon: FileJson, anyPerm: ['config:export', 'config:import'], action: go('/config-ops') },
      { id: 'p-audit', label: t('nav.audit'), group: 'pages', keywords: 'audit logs history compliance security', path: '/audit', icon: ScrollText, perm: 'audit:read', action: go('/audit') },
      { id: 'p-access', label: t('nav.access'), group: 'pages', keywords: 'users access rbac roles permissions tokens oidc', path: '/access', icon: KeyRound, anyPerm: ['users:read', 'roles:read', 'tokens:create', 'tokens:delete', 'oidc:read'], action: go('/access') },
      { id: 'p-account', label: t('nav.account'), group: 'pages', keywords: 'account profile password 2fa totp sessions avatar', path: '/account', icon: UserCog, action: go('/account') },
      { id: 'a-copilot', label: 'Open AI Config Copilot', group: 'actions', keywords: 'ai llm chatbot copilot generate config assistant openai gemini claude ollama', icon: Sparkles, action: () => window.dispatchEvent(new Event('velda:open-copilot')) },
      { id: 'a-settings', label: t('topbar.searchActionSettings'), group: 'actions', keywords: 'settings theme language accent color font size radius sharp logout', icon: Settings, action: () => setSettingsOpen(true) },
      {
        id: 'a-theme',
        label: resolvedTheme === 'dark' ? t('topbar.searchActionThemeLight') : t('topbar.searchActionThemeDark'),
        group: 'actions',
        keywords: 'theme dark light mode appearance',
        icon: resolvedTheme === 'dark' ? Sun : Moon,
        action: () => setTheme(resolvedTheme === 'dark' ? 'light' : 'dark'),
      },
    ];
    return all.filter(
      (item) => (!item.perm || can(item.perm)) && (!item.anyPerm || item.anyPerm.some((p) => can(p))),
    );
  }, [can, navigate, resolvedTheme, setSettingsOpen, setTheme, t]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return entries.slice(0, 10);
    return entries.filter(
      (item) =>
        item.label.toLowerCase().includes(q) ||
        item.keywords.toLowerCase().includes(q) ||
        (item.path && item.path.toLowerCase().includes(q)),
    );
  }, [entries, query]);

  useEffect(() => {
    setQuery('');
    setOpen(false);
  }, [location.pathname]);

  useEffect(() => {
    setActiveIdx(0);
  }, [query, open]);

  useEffect(() => {
    const onGlobalKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        setOpen(true);
        inputRef.current?.focus();
        inputRef.current?.select();
      }
    };
    window.addEventListener('keydown', onGlobalKey);
    return () => window.removeEventListener('keydown', onGlobalKey);
  }, []);

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (!containerRef.current?.contains(e.target as Node)) {
        setOpen(false);
      }
    };
    document.addEventListener('mousedown', onDown);
    return () => document.removeEventListener('mousedown', onDown);
  }, [open]);

  const runEntry = (entry: SearchEntry) => {
    setOpen(false);
    setQuery('');
    inputRef.current?.blur();
    entry.action();
  };

  return (
    <div ref={containerRef} className="relative w-full max-w-[440px] min-w-0">
      <div
        className={cn(
          'flex items-center gap-2 rounded-md border px-2.5 h-8 transition-colors',
          open
            ? 'border-[var(--velda-accent)] dark:border-[var(--velda-accent-dark)] bg-white dark:bg-[#111217] ring-2 ring-[var(--velda-accent-ring)]'
            : 'border-[#DCE1E7] dark:border-[#2C3235] bg-[#F4F5F5] dark:bg-[#181B1F] hover:border-slate-300 dark:hover:border-[#3E4552]',
        )}
      >
        <Search className="w-3.5 h-3.5 text-slate-400 dark:text-[#6E7687] shrink-0" />
        <input
          ref={inputRef}
          type="text"
          value={query}
          onFocus={() => setOpen(true)}
          onChange={(e) => {
            setQuery(e.target.value);
            setOpen(true);
          }}
          onKeyDown={(e) => {
            if (e.key === 'Escape') {
              e.preventDefault();
              setQuery('');
              setOpen(false);
              inputRef.current?.blur();
              return;
            }
            if (e.key === 'ArrowDown') {
              e.preventDefault();
              if (filtered.length > 0) setActiveIdx((i) => (i + 1) % filtered.length);
              return;
            }
            if (e.key === 'ArrowUp') {
              e.preventDefault();
              if (filtered.length > 0) setActiveIdx((i) => (i - 1 + filtered.length) % filtered.length);
              return;
            }
            if (e.key === 'Enter' && filtered[activeIdx]) {
              e.preventDefault();
              runEntry(filtered[activeIdx]);
            }
          }}
          placeholder={t('topbar.searchPlaceholder')}
          className="w-full min-w-0 bg-transparent text-xs text-[#24292E] dark:text-[#F0F2F5] placeholder:text-slate-400 dark:placeholder:text-[#6E7687] truncate focus:outline-none"
        />
        {query ? (
          <button
            type="button"
            aria-label="Clear search"
            onClick={() => {
              setQuery('');
              inputRef.current?.focus();
            }}
            className="text-slate-400 hover:text-slate-600 dark:text-[#6E7687] dark:hover:text-[#CCCCDC] cursor-pointer"
          >
            <X className="w-3.5 h-3.5" />
          </button>
        ) : (
          <kbd className="hidden md:inline-flex items-center rounded border border-[#DCE1E7] dark:border-[#30363D] bg-white dark:bg-[#141619] px-1.5 py-0.5 text-[10px] mono text-slate-400 dark:text-[#6E7687] shrink-0">
            Ctrl K
          </kbd>
        )}
      </div>

      {open && (
        <div className="absolute left-0 right-0 min-w-[260px] top-full mt-1.5 z-50 max-h-80 overflow-y-auto rounded-lg border border-[#DCE1E7] dark:border-[#30363D] bg-white dark:bg-[#181B1F] p-1 shadow-xl shadow-black/15 dark:shadow-black/60">
          {filtered.length === 0 ? (
            <div className="px-3 py-5 text-center text-xs text-slate-500 dark:text-[#8E95A5]">
              {t('topbar.searchEmpty')}
            </div>
          ) : (
            filtered.map((item, idx) => {
              const Icon = item.icon;
              const isActive = idx === activeIdx;
              return (
                <button
                  key={item.id}
                  type="button"
                  onMouseEnter={() => setActiveIdx(idx)}
                  onMouseDown={(e) => {
                    e.preventDefault();
                    runEntry(item);
                  }}
                  className={cn(
                    'w-full flex items-center justify-between gap-2 rounded-md px-2.5 py-1.5 text-left text-xs transition-colors cursor-pointer',
                    isActive
                      ? 'bg-[var(--velda-accent-soft)] text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]'
                      : 'text-[#24292E] dark:text-[#CCCCDC] hover:bg-slate-100 dark:hover:bg-[#22252B]',
                  )}
                >
                  <span className="flex items-center gap-2 min-w-0">
                    <Icon className="w-3.5 h-3.5 shrink-0 opacity-80" />
                    <span className="font-medium truncate">{item.label}</span>
                    {item.path && (
                      <span className="mono text-[10.5px] opacity-55 truncate">{item.path}</span>
                    )}
                  </span>
                  {isActive && <CornerDownLeft className="w-3 h-3 shrink-0 opacity-75" />}
                </button>
              );
            })
          )}
        </div>
      )}
    </div>
  );
}
