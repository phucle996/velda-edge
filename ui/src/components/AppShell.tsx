import { Suspense, lazy, useCallback, useEffect, useMemo, useState } from 'react';
import { NavLink, Outlet, useLocation, useNavigate, useOutletContext } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import {
  LayoutDashboard,
  BookOpen,
  Radio,
  Server,
  Route as RouteIcon,
  Puzzle,
  Box,
  Cpu,
  Layers,
  Cable,
  ShieldCheck,
  GitPullRequest,
  History,
  FileJson,
  ScrollText,
  KeyRound,
  Activity,
  Bell,
  FileText,
  GitBranch,
  Plug,
  Settings,
  LogOut,
  Sparkles,
  AlertTriangle,
  UserCog,
  PanelLeftClose,
  PanelLeftOpen,
} from 'lucide-react';
import { useAuth } from '../auth/AuthContext';
import { apiRequest, shortHash } from '../api/client';
import type { SyncStatus } from '../api/types';
import { useSettings } from '../settings/SettingsContext';
import { TopbarSearch } from './TopbarSearch';

const SettingsModal = lazy(() =>
  import('../settings/SettingsModal').then((m) => ({ default: m.SettingsModal })),
);
const CopilotDrawer = lazy(() =>
  import('../features/copilot/CopilotDrawer').then((m) => ({ default: m.CopilotDrawer })),
);

export interface ShellOutletContext {
  syncStatus: SyncStatus | null;
  refreshSyncStatus: () => Promise<void>;
}

export function useShellOutlet(): ShellOutletContext {
  return useOutletContext<ShellOutletContext>();
}

interface NavGroup {
  labelKey: string;
  items: {
    to: string;
    labelKey: string;
    icon: typeof LayoutDashboard;
    perm?: string;
    anyPerm?: string[];
  }[];
}

const NAV_GROUPS: NavGroup[] = [
  {
    labelKey: 'nav.group.home',
    items: [
      { to: '/', labelKey: 'nav.dashboard', icon: LayoutDashboard },
      { to: '/runbook', labelKey: 'nav.runbook', icon: BookOpen },
    ],
  },
  {
    labelKey: 'nav.group.mesh',
    items: [
      { to: '/listeners', labelKey: 'nav.listeners', icon: Radio, perm: 'listeners:read' },
      { to: '/upstreams', labelKey: 'nav.upstreams', icon: Server, perm: 'upstreams:read' },
      { to: '/routes', labelKey: 'nav.routes', icon: RouteIcon, perm: 'routes:read' },
      { to: '/plugins', labelKey: 'nav.plugins', icon: Puzzle, perm: 'plugins:read' },
      { to: '/containers', labelKey: 'nav.containers', icon: Box, perm: 'containers:read' },
      { to: '/etps', labelKey: 'nav.etps', icon: Cable, perm: 'etp:read' },
      { to: '/tls', labelKey: 'nav.tls', icon: ShieldCheck, perm: 'tls:read' },
    ],
  },
  {
    labelKey: 'nav.group.ai',
    items: [
      { to: '/ai/models', labelKey: 'nav.aiModels', icon: Layers, perm: 'upstreams:read' },
      { to: '/ai/upstreams', labelKey: 'nav.llmUpstreams', icon: Cpu, perm: 'upstreams:read' },
      { to: '/ai/keys', labelKey: 'nav.aiKeys', icon: KeyRound, anyPerm: ['tokens:create', 'tokens:delete'] },
    ],
  },
  {
    labelKey: 'nav.group.obs',
    items: [
      { to: '/obs/metrics', labelKey: 'nav.metrics', icon: Activity, perm: 'observability:metrics:read' },
      { to: '/obs/logs', labelKey: 'nav.logs', icon: FileText, perm: 'observability:logs:read' },
      { to: '/obs/tracing', labelKey: 'nav.tracing', icon: GitBranch, perm: 'observability:traces:read' },
      { to: '/obs/alerts', labelKey: 'nav.alerts', icon: Bell, perm: 'observability:alerts:read' },
      { to: '/obs/connections', labelKey: 'nav.connections', icon: Plug, perm: 'observability:connections:read' },
    ],
  },
  {
    labelKey: 'nav.group.admin',
    items: [
      { to: '/changes', labelKey: 'nav.changes', icon: GitPullRequest, perm: 'changes:read' },
      { to: '/releases', labelKey: 'nav.releases', icon: History, anyPerm: ['releases:read', 'releases:sync'] },
      { to: '/config-ops', labelKey: 'nav.configOps', icon: FileJson, anyPerm: ['config:export', 'config:import'] },
      { to: '/audit', labelKey: 'nav.audit', icon: ScrollText, perm: 'audit:read' },
      {
        to: '/access',
        labelKey: 'nav.access',
        icon: KeyRound,
        anyPerm: ['users:read', 'roles:read', 'roles:assign', 'tokens:create', 'tokens:delete', 'oidc:read'],
      },
    ],
  },
  {
    labelKey: 'nav.group.me',
    items: [{ to: '/account', labelKey: 'nav.account', icon: UserCog }],
  },
];

const ROUTE_TITLE_KEYS: Record<string, string> = {
  '/': 'nav.dashboard',
  '/runbook': 'nav.runbook',
  '/listeners': 'nav.listeners',
  '/upstreams': 'nav.upstreams',
  '/routes': 'nav.routes',
  '/plugins': 'nav.plugins',
  '/containers': 'nav.containers',
  '/etps': 'nav.etps',
  '/tls': 'nav.tls',
  '/ai/models': 'nav.aiModels',
  '/ai/upstreams': 'nav.llmUpstreams',
  '/ai/keys': 'nav.aiKeys',
  '/changes': 'nav.changes',
  '/releases': 'nav.releases',
  '/config-ops': 'nav.configOps',
  '/audit': 'nav.audit',
  '/access': 'nav.access',
  '/account': 'nav.account',
  '/obs/metrics': 'nav.metrics',
  '/obs/logs': 'nav.logs',
  '/obs/tracing': 'nav.tracing',
  '/obs/alerts': 'nav.alerts',
  '/obs/connections': 'nav.connections',
};

export function AppShell() {
  const { user, can, logout } = useAuth();
  const { settingsOpen, setSettingsOpen } = useSettings();
  const { t } = useTranslation();
  const navigate = useNavigate();
  const location = useLocation();
  const [syncStatus, setSyncStatus] = useState<SyncStatus | null>(null);
  const [copilotOpen, setCopilotOpen] = useState(false);
  const canReadReleases = can('releases:read') || can('releases:sync');
  const hasAnyAccess = (user?.permissions?.length ?? 0) > 0;
  const [sidebarCollapsed, setSidebarCollapsed] = useState<boolean>(() => {
    try {
      return localStorage.getItem('velda_sidebar_collapsed') === '1';
    } catch {
      return false;
    }
  });

  const toggleSidebar = () => {
    setSidebarCollapsed((prev) => {
      const next = !prev;
      try {
        localStorage.setItem('velda_sidebar_collapsed', next ? '1' : '0');
      } catch {
      }
      return next;
    });
  };

  const refreshSyncStatus = useCallback(async () => {
    if (!canReadReleases) return;
    try {
      const data = await apiRequest<SyncStatus>('/api/v1/sync/status');
      setSyncStatus(data);
    } catch {
    }
  }, [canReadReleases]);

  useEffect(() => {
    void refreshSyncStatus();
    const onChanged = () => void refreshSyncStatus();
    const onVisible = () => {
      if (document.visibilityState === 'visible') void refreshSyncStatus();
    };
    window.addEventListener('velda:draft-changed', onChanged);
    document.addEventListener('visibilitychange', onVisible);
    const onOpenCopilot = () => setCopilotOpen(true);
    window.addEventListener('velda:open-copilot', onOpenCopilot);
    return () => {
      window.removeEventListener('velda:draft-changed', onChanged);
      document.removeEventListener('visibilitychange', onVisible);
      window.removeEventListener('velda:open-copilot', onOpenCopilot);
    };
  }, [location.pathname, refreshSyncStatus]);

  const outletCtx = useMemo<ShellOutletContext>(
    () => ({ syncStatus, refreshSyncStatus }),
    [syncStatus, refreshSyncStatus],
  );

  const titleKey = ROUTE_TITLE_KEYS[location.pathname];
  const pageLabel = titleKey
    ? location.pathname.startsWith('/obs/')
      ? `${t('nav.group.obs')} / ${t(titleKey)}`
      : t(titleKey)
    : location.pathname === '/changes/prs/new'
      ? `${t('nav.changes')} / New Pull Request`
      : location.pathname.startsWith('/changes/prs/')
        ? `${t('nav.changes')} / Pull Request`
        : location.pathname.startsWith('/changes/discussions/')
          ? `${t('nav.changes')} / Discussion`
      : location.pathname === '/listeners/new'
        ? `${t('nav.listeners')} / New`
        : location.pathname.startsWith('/listeners/')
          ? `${t('nav.listeners')} / Configure`
          : location.pathname === '/upstreams/new'
        ? `${t('nav.upstreams')} / New`
        : location.pathname.startsWith('/upstreams/')
          ? `${t('nav.upstreams')} / Configure`
          : location.pathname === '/routes/new'
        ? `${t('nav.routes')} / New`
        : location.pathname.startsWith('/routes/')
          ? `${t('nav.routes')} / Configure`
          : location.pathname.startsWith('/plugins/new/')
        ? `${t('nav.plugins')} / New`
        : location.pathname.startsWith('/plugins/')
          ? `${t('nav.plugins')} / Configure`
          : location.pathname.startsWith('/etps/new/')
      ? `${t('nav.etps')} / New`
      : location.pathname.startsWith('/etps/')
        ? `${t('nav.etps')} / Configure`
        : location.pathname === '/ai/models/new'
          ? `${t('nav.aiModels')} / New`
          : location.pathname.startsWith('/ai/models/')
            ? `${t('nav.aiModels')} / Configure`
            : location.pathname === '/ai/upstreams/new'
              ? `${t('nav.llmUpstreams')} / New`
              : location.pathname.startsWith('/ai/upstreams/')
                ? `${t('nav.llmUpstreams')} / Configure`
                : location.pathname === '/ai/keys/new'
                  ? `${t('nav.aiKeys')} / New`
                  : location.pathname.startsWith('/obs/connections/new/')
          ? `${t('nav.group.obs')} / ${t('nav.connections')} / New`
          : location.pathname.startsWith('/obs/connections/')
            ? `${t('nav.group.obs')} / ${t('nav.connections')} / Configure`
            : 'Not Found';

  return (
    <div className="h-full flex bg-[#f4f5f5] dark:bg-gf-canvas text-slate-900 dark:text-[#ccccdc]">
      <aside
        className={`${
          sidebarCollapsed ? 'w-[60px]' : 'w-[232px]'
        } shrink-0 flex flex-col border-r border-[#2C3235] bg-[#141619] text-[#CCCCDC] select-none transition-[width] duration-200 ease-out`}
      >
        <div
          className="h-[2px] w-full"
          style={{
            backgroundImage: 'linear-gradient(to right, var(--velda-rail-from), var(--velda-rail-to))',
          }}
        />
        <div
          className={`h-12 flex items-center border-b border-[#2C3235] ${
            sidebarCollapsed ? 'justify-center px-2' : 'px-3.5 gap-2.5'
          }`}
        >
          <button
            type="button"
            onClick={() => navigate('/')}
            title="Velda Edge — Control Plane"
            className="flex items-center gap-2.5 text-left cursor-pointer min-w-0"
          >
            <div className="w-6 h-6 rounded bg-gradient-to-br from-[#FF780A] to-[#3871DC] flex items-center justify-center text-white font-bold text-xs shadow-xs shrink-0">
              V
            </div>
            {!sidebarCollapsed && (
              <div className="leading-none min-w-0">
                <div className="flex items-center gap-1.5 text-[14px] font-semibold text-[#F0F2F5] tracking-tight whitespace-nowrap">
                  Velda Edge
                  <span className="rounded bg-[#FF780A]/15 px-1.5 py-0.5 text-[10px] font-semibold text-[#FF9830] ring-1 ring-[#FF780A]/30">
                    CP
                  </span>
                </div>
                <div className="mt-0.5 text-[10px] text-[#8E95A5]">Control Plane</div>
              </div>
            )}
          </button>
        </div>

        <nav
          className={`flex-1 overflow-y-auto py-3 ${
            sidebarCollapsed ? 'px-1.5 space-y-2' : 'px-2.5 space-y-4'
          }`}
        >
          {NAV_GROUPS.map((group, groupIdx) => {
            const visible = group.items.filter((i) => {
              if (!hasAnyAccess) return i.to === '/account';
              return (!i.perm || can(i.perm)) && (!i.anyPerm || i.anyPerm.some((p) => can(p)));
            });
            if (visible.length === 0) return null;
            return (
              <div key={group.labelKey}>
                {sidebarCollapsed ? (
                  groupIdx > 0 && <div className="mx-2 mb-2 h-px bg-[#2C3235]" />
                ) : (
                  <div className="px-2 pb-1 text-[10px] font-semibold uppercase tracking-[0.08em] text-[#6E7687] truncate">
                    {t(group.labelKey)}
                  </div>
                )}
                <div className="space-y-0.5">
                  {visible.map((item) => {
                    const Icon = item.icon;
                    return (
                      <NavLink
                        key={item.to}
                        to={item.to}
                        end={item.to === '/'}
                        title={sidebarCollapsed ? t(item.labelKey) : undefined}
                        className={({ isActive }) =>
                          `group relative flex items-center rounded text-[13px] font-medium transition-colors ${
                            sidebarCollapsed ? 'justify-center px-0 py-2' : 'gap-2.5 px-2.5 py-1.5'
                          } ${
                            isActive
                              ? 'bg-[#22252B] text-[#F0F2F5]'
                              : 'text-[#8E95A5] hover:bg-[#1E2228] hover:text-[#CCCCDC]'
                          }`
                        }
                      >
                        {({ isActive }) => (
                          <>
                            {isActive && (
                              <span
                                className="absolute left-0 top-1 bottom-1 w-[3px] rounded-r"
                                style={{
                                  backgroundImage:
                                    'linear-gradient(to bottom, var(--velda-rail-from), var(--velda-rail-to))',
                                }}
                              />
                            )}
                            <Icon
                              className={`w-4 h-4 shrink-0 ${
                                isActive
                                  ? 'text-[var(--velda-accent-dark)]'
                                  : 'text-[#6E7687] group-hover:text-[#CCCCDC]'
                              }`}
                            />
                            {!sidebarCollapsed && (
                              <span className="truncate">{t(item.labelKey)}</span>
                            )}
                            {item.to === '/changes' && syncStatus?.has_unpublished_changes && (
                              <span
                                className={
                                  sidebarCollapsed
                                    ? 'absolute top-1.5 right-2 w-2 h-2 rounded-full bg-[#FF9830]'
                                    : 'ml-auto w-2 h-2 rounded-full bg-[#FF9830]'
                                }
                              />
                            )}
                          </>
                        )}
                      </NavLink>
                    );
                  })}
                </div>
              </div>
            );
          })}
        </nav>

        <div className={`border-t border-[#2C3235] ${sidebarCollapsed ? 'p-1.5' : 'p-2.5'}`}>
          {sidebarCollapsed ? (
            <div className="flex flex-col items-center gap-1.5">
              <button
                type="button"
                onClick={() => navigate('/account')}
                className="p-1 rounded hover:bg-[#22252B] cursor-pointer transition-colors"
                title={t('topbar.openAccount')}
              >
                {user?.has_avatar ? (
                  <img
                    src={`/api/v1/auth/me/avatar?v=${encodeURIComponent(user.avatar_etag || '1')}`}
                    alt={user.username}
                    className="w-7 h-7 rounded-full object-cover ring-1 ring-[#30363D]"
                  />
                ) : (
                  <div
                    className="w-7 h-7 rounded-full flex items-center justify-center text-[11px] font-bold text-white uppercase"
                    style={{
                      backgroundImage: 'linear-gradient(135deg, var(--velda-rail-from), var(--velda-rail-to))',
                    }}
                  >
                    {user?.first_name?.[0] || user?.username?.[0] || 'U'}
                  </div>
                )}
              </button>
              <button
                type="button"
                onClick={() => setSettingsOpen(true)}
                title={t('topbar.openSettings')}
                aria-label={t('topbar.openSettings')}
                className="p-1.5 rounded text-[#8E95A5] hover:bg-[#22252B] hover:text-[#F0F2F5] cursor-pointer transition-colors"
              >
                <Settings className="w-4 h-4" />
              </button>
              <button
                type="button"
                onClick={() => void logout()}
                title={t('settings.signOut')}
                aria-label={t('settings.signOut')}
                className="p-1.5 rounded text-[#8E95A5] hover:bg-[#22252B] hover:text-rose-400 cursor-pointer transition-colors"
              >
                <LogOut className="w-4 h-4" />
              </button>
            </div>
          ) : (
            <div className="flex items-center justify-between gap-1 rounded bg-[#181B1F] px-2.5 py-2 ring-1 ring-[#2C3235]">
              <button
                type="button"
                onClick={() => navigate('/account')}
                className="flex items-center gap-2.5 min-w-0 flex-1 text-left cursor-pointer group"
                title={t('topbar.openAccount')}
              >
                {user?.has_avatar ? (
                  <img
                    src={`/api/v1/auth/me/avatar?v=${encodeURIComponent(user.avatar_etag || '1')}`}
                    alt={user.username}
                    className="w-7 h-7 rounded-full object-cover shrink-0 ring-1 ring-[#30363D]"
                  />
                ) : (
                  <div
                    className="w-7 h-7 rounded-full flex items-center justify-center text-[11px] font-bold text-white uppercase shrink-0"
                    style={{
                      backgroundImage: 'linear-gradient(135deg, var(--velda-rail-from), var(--velda-rail-to))',
                    }}
                  >
                    {user?.first_name?.[0] || user?.username?.[0] || 'U'}
                  </div>
                )}
                <div className="min-w-0">
                  <div className="text-xs font-medium text-[#F0F2F5] group-hover:text-[var(--velda-accent-dark)] transition-colors truncate">
                    {[user?.first_name, user?.last_name].filter(Boolean).join(' ') || user?.username}
                  </div>
                  <div className="flex items-center gap-1.5 text-[11px] text-[#8E95A5]">
                    <span className={`h-1.5 w-1.5 rounded-full ${hasAnyAccess ? 'bg-[#73BF69]' : 'bg-[#FF9830]'}`} />
                    <span className="mono truncate">{user?.role || 'unassigned'}</span>
                  </div>
                </div>
              </button>
              <button
                type="button"
                onClick={() => setSettingsOpen(true)}
                title={t('topbar.openSettings')}
                aria-label={t('topbar.openSettings')}
                className="p-1.5 rounded text-[#8E95A5] hover:bg-[#22252B] hover:text-[#F0F2F5] cursor-pointer shrink-0 transition-colors"
              >
                <Settings className="w-4 h-4" />
              </button>
              <button
                type="button"
                onClick={() => void logout()}
                title={t('settings.signOut')}
                aria-label={t('settings.signOut')}
                className="p-1.5 rounded text-[#8E95A5] hover:bg-[#22252B] hover:text-rose-400 cursor-pointer shrink-0 transition-colors"
              >
                <LogOut className="w-4 h-4" />
              </button>
            </div>
          )}
        </div>
      </aside>

      <div className="flex-1 flex flex-col min-w-0">
        <header className="h-12 shrink-0 px-3 sm:px-4 border-b border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#141619] flex items-center justify-between gap-2 sm:gap-3 min-w-0">
          <div className="flex items-center gap-2 text-xs min-w-0 shrink">
            <button
              type="button"
              onClick={toggleSidebar}
              title={sidebarCollapsed ? 'Expand sidebar' : 'Collapse sidebar'}
              aria-label={sidebarCollapsed ? 'Expand sidebar' : 'Collapse sidebar'}
              className="p-1.5 rounded text-slate-500 hover:bg-slate-100 hover:text-slate-900 dark:text-[#8E95A5] dark:hover:bg-[#22252B] dark:hover:text-[#F0F2F5] cursor-pointer shrink-0 transition-colors"
            >
              {sidebarCollapsed ? (
                <PanelLeftOpen className="w-4 h-4" />
              ) : (
                <PanelLeftClose className="w-4 h-4" />
              )}
            </button>
            <span className="hidden lg:inline text-slate-400 dark:text-[#6E7687] shrink-0">
              Velda Edge
            </span>
            <span className="hidden lg:inline text-slate-300 dark:text-[#343942] shrink-0">/</span>
            <span className="font-medium text-[#24292E] dark:text-[#F0F2F5] truncate">
              {pageLabel}
            </span>
          </div>

          <div className="flex-1 min-w-0 flex justify-center">
            {hasAnyAccess && <TopbarSearch />}
          </div>

          <div className="flex items-center justify-end gap-2 shrink-0">
            {hasAnyAccess && (
              <button
                type="button"
                onClick={() => setCopilotOpen(true)}
                title="Open AI Config Copilot"
                className="inline-flex items-center gap-1.5 rounded border border-[#DCE1E7] bg-[#F4F5F5] px-2.5 py-1 text-xs font-medium text-[#24292E] hover:border-[var(--velda-accent)] hover:text-[var(--velda-accent)] transition-colors cursor-pointer dark:border-[#2C3235] dark:bg-[#181B1F] dark:text-[#CCCCDC] dark:hover:border-[var(--velda-accent-dark)] dark:hover:text-[var(--velda-accent-dark)] shrink-0"
              >
                <Sparkles className="w-3.5 h-3.5 text-[#FF9830] shrink-0" />
                <span className="hidden md:inline">AI Copilot</span>
              </button>
            )}

            {syncStatus?.has_unpublished_changes && (
              <button
                type="button"
                onClick={() => navigate('/changes/prs/new')}
                title={t('topbar.unpublished')}
                className="flex items-center gap-1.5 px-2 sm:px-2.5 py-1 rounded text-[11.5px] font-medium bg-[#FF9830]/15 hover:bg-[#FF9830]/25 text-amber-800 dark:text-[#FF9830] border border-[#FF9830]/35 cursor-pointer shrink-0"
              >
                <AlertTriangle className="w-3.5 h-3.5 shrink-0" />
                <span className="hidden md:inline truncate">{t('topbar.unpublished')}</span>
              </button>
            )}

            {syncStatus?.active_release && (
              <button
                type="button"
                onClick={() => navigate('/releases')}
                className="hidden sm:inline-flex items-center gap-2 rounded border border-[#DCE1E7] bg-[#F4F5F5] px-2.5 py-1 text-xs font-medium text-[#24292E] hover:border-[var(--velda-accent)] transition-colors cursor-pointer dark:border-[#2C3235] dark:bg-[#181B1F] dark:text-[#CCCCDC] dark:hover:border-[var(--velda-accent-dark)] shrink-0"
              >
                <Activity className="h-3.5 w-3.5 text-[#73BF69] shrink-0" />
                <span className="mono text-[var(--velda-accent)] dark:text-[var(--velda-accent-dark)]">
                  Rev #{syncStatus.active_release.revision}
                </span>
                <span className="hidden xl:inline text-slate-300 dark:text-[#343942]">|</span>
                <span className="hidden xl:inline mono text-[11px] text-slate-500 dark:text-[#8E95A5]">
                  {shortHash(syncStatus.active_release.config_hash, 10)}
                </span>
              </button>
            )}
          </div>
        </header>

        <main className="flex-1 overflow-y-auto px-5 py-5">
          <div className="mx-auto max-w-[1440px]">
            <Suspense
              fallback={
                <div className="py-20 flex items-center justify-center text-slate-500 dark:text-[#8e95a5] text-sm">
                  {t('common.loadingConsole')}
                </div>
              }
            >
              <Outlet context={outletCtx} />
            </Suspense>
          </div>
        </main>
      </div>

      {settingsOpen && (
        <Suspense fallback={null}>
          <SettingsModal />
        </Suspense>
      )}
      {copilotOpen && (
        <Suspense fallback={null}>
          <CopilotDrawer open={copilotOpen} onClose={() => setCopilotOpen(false)} />
        </Suspense>
      )}
    </div>
  );
}
