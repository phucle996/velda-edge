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
  LogOut,
  AlertTriangle,
  RefreshCw,
  UserCog,
} from 'lucide-react';
import { useAuth } from '../auth/AuthContext';
import { apiRequest, shortHash } from '../api/client';
import type { SyncStatus } from '../api/types';

interface NavGroup {
  label: string;
  items: {
    to: string;
    label: string;
    icon: typeof LayoutDashboard;
    perm?: string;
    anyPerm?: string[];
  }[];
}

const NAV_GROUPS: NavGroup[] = [
  {
    label: 'Home',
    items: [{ to: '/', label: 'Dashboard', icon: LayoutDashboard }],
  },
  {
    label: 'Gateway Mesh (Draft)',
    items: [
      { to: '/listeners', label: 'Listeners', icon: Radio, perm: 'listeners:read' },
      { to: '/upstreams', label: 'Upstreams', icon: Server, perm: 'upstreams:read' },
      { to: '/routes', label: 'Routes', icon: RouteIcon, perm: 'routes:read' },
      { to: '/plugins', label: 'Plugins', icon: Puzzle, perm: 'plugins:read' },
      { to: '/etps', label: 'ETP Transports', icon: Cable, perm: 'etp:read' },
      { to: '/tls', label: 'TLS / mTLS', icon: ShieldCheck, perm: 'tls:read' },
    ],
  },
  {
    label: 'Observability',
    items: [
      { to: '/obs/metrics', label: 'Metrics', icon: Activity, perm: 'observability:metrics:read' },
      { to: '/obs/logs', label: 'Logs', icon: FileText, perm: 'observability:logs:read' },
      { to: '/obs/tracing', label: 'Tracing', icon: GitBranch, perm: 'observability:traces:read' },
      { to: '/obs/connections', label: 'Connections', icon: Plug, perm: 'observability:connections:read' },
    ],
  },
  {
    label: 'Administration',
    items: [
      { to: '/changes', label: 'Change Requests', icon: GitPullRequest, perm: 'changes:read' },
      { to: '/releases', label: 'Releases', icon: History, perm: 'releases:read' },
      { to: '/config-ops', label: 'Declarative Config', icon: FileJson, anyPerm: ['config:export', 'config:import'] },
      { to: '/audit', label: 'Audit Logs', icon: ScrollText, perm: 'audit:read' },
      {
        to: '/access',
        label: 'Users & Access',
        icon: KeyRound,
        anyPerm: ['users:read', 'roles:read', 'tokens:create', 'tokens:delete', 'oidc:read'],
      },
    ],
  },
  {
    label: 'Me',
    items: [{ to: '/account', label: 'My Account', icon: UserCog }],
  },
];

const ROUTE_TITLES: Record<string, string> = {
  '/': 'Dashboard',
  '/listeners': 'Listeners',
  '/upstreams': 'Upstreams',
  '/routes': 'Routes',
  '/plugins': 'Plugins',
  '/etps': 'ETP Transports',
  '/tls': 'TLS / mTLS',
  '/changes': 'Change Requests',
  '/releases': 'Releases',
  '/config-ops': 'Declarative Config',
  '/audit': 'Audit Logs',
  '/access': 'Users & Access',
  '/account': 'My Account',
  '/obs/metrics': 'Observability / Metrics',
  '/obs/logs': 'Observability / Logs',
  '/obs/tracing': 'Observability / Tracing',
  '/obs/connections': 'Observability / Connections',
};

export function AppShell() {
  const { user, logout, can } = useAuth();
  const navigate = useNavigate();
  const location = useLocation();
  const [dark, setDark] = useState(() => {
    const saved = localStorage.getItem('velda-theme');
    return saved ? saved === 'dark' : true;
  });
  const [syncStatus, setSyncStatus] = useState<SyncStatus | null>(null);
  const [refreshing, setRefreshing] = useState(false);

  useEffect(() => {
    const root = document.documentElement;
    if (dark) {
      root.classList.add('dark');
      localStorage.setItem('velda-theme', 'dark');
    } else {
      root.classList.remove('dark');
      localStorage.setItem('velda-theme', 'light');
    }
  }, [dark]);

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
    const timer = setInterval(() => void loadSyncStatus(), 15000);
    const onChanged = () => void loadSyncStatus();
    window.addEventListener('velda:draft-changed', onChanged);
    return () => {
      clearInterval(timer);
      window.removeEventListener('velda:draft-changed', onChanged);
    };
  }, []);

  const pageLabel =
    ROUTE_TITLES[location.pathname] ??
    (location.pathname.startsWith('/etps/new/')
      ? 'ETP Transports / New'
      : location.pathname.startsWith('/etps/')
        ? 'ETP Transports / Configure'
        : location.pathname.startsWith('/obs/connections/new/')
          ? 'Observability / Connections / New'
          : location.pathname.startsWith('/obs/connections/')
            ? 'Observability / Connections / Configure'
            : 'Console');

  return (
    <div className="h-full flex bg-[#f4f5f5] dark:bg-gf-canvas text-slate-900 dark:text-[#ccccdc]">
      <aside className="w-[232px] shrink-0 flex flex-col border-r border-[#2C3235] bg-[#141619] text-[#CCCCDC] select-none">
        <div className="h-[2px] w-full bg-gradient-to-r from-[#FF780A] via-[#FF9830] to-[#3871DC]" />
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
              <div key={group.label}>
                <div className="px-2 pb-1 text-[10px] font-semibold uppercase tracking-[0.08em] text-[#6E7687]">
                  {group.label}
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
                              <span className="absolute left-0 top-1 bottom-1 w-[3px] rounded-r bg-gradient-to-b from-[#FF9830] to-[#FF780A]" />
                            )}
                            <Icon
                              className={`w-4 h-4 shrink-0 ${
                                isActive ? 'text-[#FF9830]' : 'text-[#6E7687] group-hover:text-[#CCCCDC]'
                              }`}
                            />
                            <span className="truncate">{item.label}</span>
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
              title="Open My Account"
            >
              {user?.has_avatar ? (
                <img
                  src={`/api/v1/auth/me/avatar?v=${encodeURIComponent(user.avatar_etag || '1')}`}
                  alt={user.username}
                  className="w-7 h-7 rounded-full object-cover shrink-0 ring-1 ring-[#30363D]"
                />
              ) : (
                <div className="w-7 h-7 rounded-full bg-gradient-to-br from-[#FF780A] to-[#3871DC] flex items-center justify-center text-[11px] font-bold text-white uppercase shrink-0">
                  {(user?.first_name?.[0] || user?.username?.[0] || 'U')}
                </div>
              )}
              <div className="min-w-0">
                <div className="text-xs font-medium text-[#F0F2F5] group-hover:text-[#FF9830] transition-colors truncate">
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
              onClick={() => void logout()}
              title="Sign out"
              className="p-1.5 rounded text-[#8E95A5] hover:bg-[#22252B] hover:text-[#FF6B7B] cursor-pointer shrink-0"
            >
              <LogOut className="w-3.5 h-3.5" />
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
                <span>Unpublished Draft — Open PR</span>
              </button>
            )}

            {syncStatus?.active_release && (
              <button
                type="button"
                onClick={() => navigate('/releases')}
                className="hidden sm:inline-flex items-center gap-2 rounded border border-[#DCE1E7] bg-[#F4F5F5] px-2.5 py-1 text-xs font-medium text-[#24292E] hover:border-[#3871DC] transition-colors cursor-pointer dark:border-[#2C3235] dark:bg-[#181B1F] dark:text-[#CCCCDC] dark:hover:border-[#5794F2]"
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
              title="Refresh release status"
              className="p-1.5 rounded hover:bg-slate-100 dark:hover:bg-[#22252B] text-slate-500 dark:text-[#8E95A5] cursor-pointer"
            >
              <RefreshCw className={`w-3.5 h-3.5 ${refreshing ? 'animate-spin' : ''}`} />
            </button>
            <button
              type="button"
              onClick={() => setDark((v) => !v)}
              title={dark ? 'Switch to light theme' : 'Switch to dark theme'}
              className="p-1.5 rounded hover:bg-slate-100 dark:hover:bg-[#22252B] text-slate-500 dark:text-[#8E95A5] cursor-pointer"
            >
              {dark ? <Sun className="w-4 h-4" /> : <Moon className="w-4 h-4" />}
            </button>
          </div>
        </header>

        <main className="flex-1 overflow-y-auto px-5 py-5">
          <div className="mx-auto max-w-[1440px]">
            <Outlet />
          </div>
        </main>
      </div>
    </div>
  );
}
