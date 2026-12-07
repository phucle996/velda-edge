import { useEffect, useState } from 'react';
import { NavLink, Outlet, useLocation, useNavigate } from 'react-router-dom';
import {
  LayoutDashboard,
  Radio,
  Server,
  Route as RouteIcon,
  Puzzle,
  Cable,
  ShieldCheck,
  GitPullRequest,
  History,
  FileJson,
  ScrollText,
  KeyRound,
  Activity,
  FileText,
  GitBranch,
  Plug,
  Sun,
  Moon,
  Settings,
  AlertTriangle,
  RefreshCw,
  UserCog,
} from 'lucide-react';
import { useAuth } from '../auth/AuthContext';
import { apiRequest, shortHash } from '../api/client';
import type { SyncStatus } from '../api/types';
import { useSettings, type MessageKey } from '../settings/SettingsContext';
import { SettingsModal } from '../settings/SettingsModal';

interface NavGroup {
  labelKey: MessageKey;
  items: {
    to: string;
    labelKey: MessageKey;
    icon: typeof LayoutDashboard;
    perm?: string;
    anyPerm?: string[];
  }[];
}

const NAV_GROUPS: NavGroup[] = [
  {
    labelKey: 'nav.group.home',
    items: [{ to: '/', labelKey: 'nav.dashboard', icon: LayoutDashboard }],
  },
  {
    labelKey: 'nav.group.mesh',
    items: [
      { to: '/listeners', labelKey: 'nav.listeners', icon: Radio, perm: 'listeners:read' },
      { to: '/upstreams', labelKey: 'nav.upstreams', icon: Server, perm: 'upstreams:read' },
      { to: '/routes', labelKey: 'nav.routes', icon: RouteIcon, perm: 'routes:read' },
      { to: '/plugins', labelKey: 'nav.plugins', icon: Puzzle, perm: 'plugins:read' },
      { to: '/etps', labelKey: 'nav.etps', icon: Cable, perm: 'etp:read' },
      { to: '/tls', labelKey: 'nav.tls', icon: ShieldCheck, perm: 'tls:read' },
    ],
  },
  {
    labelKey: 'nav.group.obs',
    items: [
      { to: '/obs/metrics', labelKey: 'nav.obs.metrics', icon: Activity, perm: 'observability:metrics:read' },
      { to: '/obs/logs', labelKey: 'nav.obs.logs', icon: FileText, perm: 'observability:logs:read' },
      { to: '/obs/tracing', labelKey: 'nav.obs.tracing', icon: GitBranch, perm: 'observability:traces:read' },
      { to: '/obs/connections', labelKey: 'nav.obs.connections', icon: Plug, perm: 'observability:connections:read' },
    ],
  },
  {
    labelKey: 'nav.group.admin',
    items: [
      { to: '/changes', labelKey: 'nav.changes', icon: GitPullRequest, perm: 'changes:read' },
      { to: '/releases', labelKey: 'nav.releases', icon: History, perm: 'releases:read' },
      { to: '/config-ops', labelKey: 'nav.configOps', icon: FileJson, anyPerm: ['config:export', 'config:import'] },
      { to: '/audit', labelKey: 'nav.audit', icon: ScrollText, perm: 'audit:read' },
      {
        to: '/access',
        labelKey: 'nav.access',
        icon: KeyRound,
        anyPerm: ['users:read', 'roles:read', 'tokens:create', 'tokens:delete', 'oidc:read'],
      },
    ],
  },
  {
    labelKey: 'nav.group.me',
    items: [{ to: '/account', labelKey: 'nav.account', icon: UserCog }],
  },
];

const ROUTE_TITLE_KEYS: Record<string, MessageKey> = {
  '/': 'nav.dashboard',
  '/listeners': 'nav.listeners',
  '/upstreams': 'nav.upstreams',
  '/routes': 'nav.routes',
  '/plugins': 'nav.plugins',
  '/etps': 'nav.etps',
  '/tls': 'nav.tls',
  '/changes': 'nav.changes',
  '/releases': 'nav.releases',
  '/config-ops': 'nav.configOps',
  '/audit': 'nav.audit',
  '/access': 'nav.access',
  '/account': 'nav.account',
  '/obs/metrics': 'nav.obs.metrics',
  '/obs/logs': 'nav.obs.logs',
  '/obs/tracing': 'nav.obs.tracing',
  '/obs/connections': 'nav.obs.connections',
};

export function AppShell() {
  const { user, can } = useAuth();
  const { resolvedTheme, setTheme, refreshInterval, setSettingsOpen, t } = useSettings();
  const navigate = useNavigate();
  const location = useLocation();
  const [syncStatus, setSyncStatus] = useState<SyncStatus | null>(null);
  const [refreshing, setRefreshing] = useState(false);

  const loadSyncStatus = async () => {
    setRefreshing(true);
    try {
      const data = await apiRequest<SyncStatus>('/api/v1/sync/status');
      setSyncStatus(data);
    } catch {
      // Non-fatal in topbar.
    } finally {
      setRefreshing(false);
    }
  };

  useEffect(() => {
    void loadSyncStatus();
    const timer =
      refreshInterval > 0 ? window.setInterval(() => void loadSyncStatus(), refreshInterval * 1000) : null;
    const onChanged = () => void loadSyncStatus();
    window.addEventListener('velda:draft-changed', onChanged);
    return () => {
      if (timer !== null) window.clearInterval(timer);
      window.removeEventListener('velda:draft-changed', onChanged);
    };
  }, [refreshInterval]);

  const titleKey = ROUTE_TITLE_KEYS[location.pathname];
  const pageLabel = titleKey
    ? location.pathname.startsWith('/obs/')
      ? `${t('nav.group.obs')} / ${t(titleKey)}`
      : t(titleKey)
    : location.pathname.startsWith('/etps/new/')
      ? `${t('nav.etps')} / New`
      : location.pathname.startsWith('/etps/')
        ? `${t('nav.etps')} / Configure`
        : location.pathname.startsWith('/obs/connections/new/')
          ? `${t('nav.group.obs')} / ${t('nav.obs.connections')} / New`
          : location.pathname.startsWith('/obs/connections/')
            ? `${t('nav.group.obs')} / ${t('nav.obs.connections')} / Configure`
            : 'Console';

  return (
    <div className="h-full flex bg-[#f4f5f5] dark:bg-gf-canvas text-slate-900 dark:text-[#ccccdc]">
      <aside className="w-[232px] shrink-0 flex flex-col border-r border-[#2C3235] bg-[#141619] text-[#CCCCDC] select-none">
        <div
          className="h-[2px] w-full"
          style={{
            backgroundImage: 'linear-gradient(to right, var(--velda-rail-from), var(--velda-rail-to))',
          }}
        />
        <div className="h-12 px-3.5 flex items-center gap-2.5 border-b border-[#2C3235]">
          <button
            type="button"
            onClick={() => navigate('/')}
            className="flex items-center gap-2.5 text-left cursor-pointer"
          >
            <div className="w-6 h-6 rounded bg-gradient-to-br from-[#FF780A] to-[#3871DC] flex items-center justify-center text-white font-bold text-xs shadow-xs">
              V
            </div>
            <div className="leading-none">
              <div className="flex items-center gap-1.5 text-[14px] font-semibold text-[#F0F2F5] tracking-tight">
                Velda Edge
                <span className="rounded bg-[#FF780A]/15 px-1.5 py-0.5 text-[10px] font-semibold text-[#FF9830] ring-1 ring-[#FF780A]/30">
                  CP
                </span>
              </div>
              <div className="mt-0.5 text-[10px] text-[#8E95A5]">Control Plane</div>
            </div>
          </button>
        </div>

        <nav className="flex-1 overflow-y-auto py-3 px-2.5 space-y-4">
          {NAV_GROUPS.map((group) => {
            const visible = group.items.filter(
              (i) => (!i.perm || can(i.perm)) && (!i.anyPerm || i.anyPerm.some((p) => can(p))),
            );
            if (visible.length === 0) return null;
            return (
              <div key={group.labelKey}>
                <div className="px-2 pb-1 text-[10px] font-semibold uppercase tracking-[0.08em] text-[#6E7687]">
                  {t(group.labelKey)}
                </div>
                <div className="space-y-0.5">
                  {visible.map((item) => {
                    const Icon = item.icon;
                    return (
                      <NavLink
                        key={item.to}
                        to={item.to}
                        end={item.to === '/'}
                        className={({ isActive }) =>
                          `group relative flex items-center gap-2.5 px-2.5 py-1.5 rounded text-[13px] font-medium transition-colors ${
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
                            <span className="truncate">{t(item.labelKey)}</span>
                            {item.to === '/changes' && syncStatus?.has_unpublished_changes && (
                              <span className="ml-auto w-2 h-2 rounded-full bg-[#FF9830]" />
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

        <div className="p-2.5 border-t border-[#2C3235]">
          <div className="flex items-center justify-between gap-2 rounded bg-[#181B1F] px-2.5 py-2 ring-1 ring-[#2C3235]">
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
                  {(user?.first_name?.[0] || user?.username?.[0] || 'U')}
                </div>
              )}
              <div className="min-w-0">
                <div className="text-xs font-medium text-[#F0F2F5] group-hover:text-[var(--velda-accent-dark)] transition-colors truncate">
                  {[user?.first_name, user?.last_name].filter(Boolean).join(' ') || user?.username}
                </div>
                <div className="flex items-center gap-1.5 text-[11px] text-[#8E95A5]">
                  <span className="h-1.5 w-1.5 rounded-full bg-[#73BF69]" />
                  <span className="mono truncate">{user?.role}</span>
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
          </div>
        </div>
      </aside>

      <div className="flex-1 flex flex-col min-w-0">
        <header className="h-12 shrink-0 px-5 border-b border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#141619] flex items-center justify-between gap-4">
          <div className="flex items-center gap-2 text-xs min-w-0">
            <span className="text-slate-400 dark:text-[#6E7687]">Velda Edge</span>
            <span className="text-slate-300 dark:text-[#343942]">/</span>
            <span className="font-medium text-[#24292E] dark:text-[#F0F2F5] truncate">{pageLabel}</span>
          </div>

          <div className="flex items-center gap-2">
            {syncStatus?.has_unpublished_changes && (
              <button
                type="button"
                onClick={() => navigate('/changes')}
                className="flex items-center gap-1.5 px-2.5 py-1 rounded text-[11.5px] font-medium bg-[#FF9830]/15 hover:bg-[#FF9830]/25 text-amber-800 dark:text-[#FF9830] border border-[#FF9830]/35 cursor-pointer"
              >
                <AlertTriangle className="w-3.5 h-3.5" />
                <span>{t('topbar.unpublished')}</span>
              </button>
            )}

            {syncStatus?.active_release && (
              <button
                type="button"
                onClick={() => navigate('/releases')}
                className="hidden sm:inline-flex items-center gap-2 rounded border border-[#DCE1E7] bg-[#F4F5F5] px-2.5 py-1 text-xs font-medium text-[#24292E] hover:border-[var(--velda-accent)] transition-colors cursor-pointer dark:border-[#2C3235] dark:bg-[#181B1F] dark:text-[#CCCCDC] dark:hover:border-[var(--velda-accent-dark)]"
              >
                <Activity className="h-3.5 w-3.5 text-[#73BF69]" />
                <span className="mono text-[#FF780A] dark:text-[#FF9830]">
                  Rev #{syncStatus.active_release.revision}
                </span>
                <span className="text-slate-300 dark:text-[#343942]">|</span>
                <span className="mono text-[11px] text-slate-500 dark:text-[#8E95A5]">
                  {shortHash(syncStatus.active_release.config_hash, 10)}
                </span>
              </button>
            )}

            <button
              type="button"
              onClick={() => void loadSyncStatus()}
              title={t('topbar.refresh')}
              className="p-1.5 rounded hover:bg-slate-100 dark:hover:bg-[#22252B] text-slate-500 dark:text-[#8E95A5] cursor-pointer"
            >
              <RefreshCw className={`w-3.5 h-3.5 ${refreshing ? 'animate-spin' : ''}`} />
            </button>
            <button
              type="button"
              onClick={() => setTheme(resolvedTheme === 'dark' ? 'light' : 'dark')}
              title={resolvedTheme === 'dark' ? t('topbar.switchLight') : t('topbar.switchDark')}
              className="p-1.5 rounded hover:bg-slate-100 dark:hover:bg-[#22252B] text-slate-500 dark:text-[#8E95A5] cursor-pointer"
            >
              {resolvedTheme === 'dark' ? <Sun className="w-4 h-4" /> : <Moon className="w-4 h-4" />}
            </button>
          </div>
        </header>

        <main className="flex-1 overflow-y-auto px-5 py-5">
          <div className="mx-auto max-w-[1440px]">
            <Outlet />
          </div>
        </main>
      </div>

      <SettingsModal />
    </div>
  );
}
