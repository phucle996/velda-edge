import { useEffect, useState } from 'react';
import { NavLink, Outlet, useNavigate } from 'react-router-dom';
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
  Users,
  Activity,
  FileText,
  GitBranch,
  Plug,
  Sun,
  Moon,
  LogOut,
  AlertTriangle,
  CheckCircle2,
  RefreshCw,
} from 'lucide-react';
import { useAuth } from '../features/auth/AuthContext';
import { apiRequest, shortHash } from '../api/client';
import type { SyncStatus } from '../api/types';
import { Badge } from './ui';

interface NavGroup {
  label: string;
  items: {
    to: string;
    label: string;
    icon: typeof LayoutDashboard;
    perm?: string;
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
      { to: '/listeners', label: 'Listeners', icon: Radio },
      { to: '/upstreams', label: 'Upstreams', icon: Server },
      { to: '/routes', label: 'Routes', icon: RouteIcon },
      { to: '/plugins', label: 'Plugins', icon: Puzzle },
      { to: '/etps', label: 'ETP Transports', icon: Cable },
      { to: '/tls', label: 'TLS / mTLS', icon: ShieldCheck },
    ],
  },
  {
    label: 'Governance & Sync',
    items: [
      { to: '/changes', label: 'Change Requests (PR)', icon: GitPullRequest },
      { to: '/releases', label: 'Releases & Rollback', icon: History },
      { to: '/config-ops', label: 'Export / Import', icon: FileJson },
      { to: '/audit', label: 'Audit Logs', icon: ScrollText, perm: 'audit:read' },
      { to: '/access', label: 'Users & RBAC', icon: Users, perm: 'users:manage' },
    ],
  },
  {
    label: 'Observability',
    items: [
      { to: '/obs/metrics', label: 'Metrics (PromQL)', icon: Activity, perm: 'obs:read' },
      { to: '/obs/logs', label: 'Logs (Loki)', icon: FileText, perm: 'obs:read' },
      { to: '/obs/tracing', label: 'Tracing (Tempo)', icon: GitBranch, perm: 'obs:read' },
      { to: '/obs/connections', label: 'Data Sources', icon: Plug, perm: 'obs:read' },
    ],
  },
];

export function AppShell() {
  const { user, logout, can } = useAuth();
  const navigate = useNavigate();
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

  return (
    <div className="h-full flex bg-[#f4f5f5] dark:bg-gf-canvas text-slate-900 dark:text-[#ccccdc]">
      <aside className="w-58 shrink-0 flex flex-col border-r border-slate-200 dark:border-gf-border bg-white dark:bg-gf-panel">
        <div className="h-12 px-4 flex items-center gap-2.5 border-b border-slate-200 dark:border-gf-border">
          <div className="w-6 h-6 rounded bg-gradient-to-br from-ember-500 to-velda-500 flex items-center justify-center text-white font-bold text-xs shadow-xs">
            V
          </div>
          <div className="leading-tight">
            <div className="text-[13px] font-semibold text-slate-900 dark:text-[#f0f2f5] tracking-tight">
              Velda Edge
            </div>
            <div className="text-[10px] uppercase tracking-wider text-slate-500 dark:text-[#8e95a5]">
              Control Plane
            </div>
          </div>
        </div>

        <nav className="flex-1 overflow-y-auto py-3 px-2 space-y-4">
          {NAV_GROUPS.map((group) => {
            const visible = group.items.filter((i) => !i.perm || can(i.perm));
            if (visible.length === 0) return null;
            return (
              <div key={group.label}>
                <div className="px-2.5 mb-1 text-[10px] font-semibold uppercase tracking-wider text-slate-400 dark:text-[#6f7787]">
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
                          `flex items-center gap-2.5 px-2.5 py-1.5 rounded text-[12.5px] transition-colors ${
                            isActive
                              ? 'bg-velda-500/15 text-velda-600 dark:text-[#6ea8fe] font-medium border-l-2 border-velda-400'
                              : 'text-slate-600 dark:text-[#a6adc8] hover:bg-slate-100 dark:hover:bg-gf-elevated hover:text-slate-900 dark:hover:text-[#f0f2f5]'
                          }`
                        }
                      >
                        <Icon className="w-3.5 h-3.5 shrink-0" />
                        <span className="truncate">{item.label}</span>
                        {item.to === '/changes' && syncStatus?.has_unpublished_changes && (
                          <span className="ml-auto w-2 h-2 rounded-full bg-ember-400" />
                        )}
                      </NavLink>
                    );
                  })}
                </div>
              </div>
            );
          })}
        </nav>

        <div className="p-3 border-t border-slate-200 dark:border-gf-border flex items-center justify-between gap-2">
          <div className="min-w-0">
            <div className="text-[12px] font-medium text-slate-800 dark:text-[#f0f2f5] truncate">
              {user?.username}
            </div>
            <div className="text-[10.5px] text-slate-500 dark:text-[#8e95a5] truncate">
              role: {user?.role}
            </div>
          </div>
          <button
            type="button"
            onClick={() => void logout()}
            title="Sign out"
            className="p-1.5 rounded hover:bg-slate-100 dark:hover:bg-gf-elevated text-slate-500 dark:text-[#8e95a5] cursor-pointer"
          >
            <LogOut className="w-4 h-4" />
          </button>
        </div>
      </aside>

      <div className="flex-1 flex flex-col min-w-0">
        <header className="h-12 shrink-0 px-5 border-b border-slate-200 dark:border-gf-border bg-white dark:bg-gf-panel flex items-center justify-between gap-4">
          <div className="flex items-center gap-3 text-[12px] min-w-0">
            {syncStatus?.active_release ? (
              <div className="flex items-center gap-2">
                <CheckCircle2 className="w-3.5 h-3.5 text-emerald-500 shrink-0" />
                <span className="text-slate-500 dark:text-[#8e95a5]">Live Release</span>
                <Badge tone="green">rev {syncStatus.active_release.revision}</Badge>
                <span className="mono text-[11px] text-slate-500 dark:text-[#8e95a5] hidden sm:inline">
                  {shortHash(syncStatus.active_release.config_hash)}
                </span>
              </div>
            ) : (
              <Badge tone="neutral">No release published yet</Badge>
            )}

            {syncStatus?.has_unpublished_changes && (
              <button
                type="button"
                onClick={() => navigate('/changes')}
                className="flex items-center gap-1.5 px-2.5 py-1 rounded text-[11.5px] font-medium bg-amber-500/15 hover:bg-amber-500/25 text-amber-800 dark:text-ember-400 border border-amber-500/30 cursor-pointer"
              >
                <AlertTriangle className="w-3.5 h-3.5" />
                <span>Unpublished Draft Changes — Open PR</span>
              </button>
            )}
          </div>

          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={() => void loadSyncStatus()}
              title="Refresh release status"
              className="p-1.5 rounded hover:bg-slate-100 dark:hover:bg-gf-elevated text-slate-500 dark:text-[#8e95a5] cursor-pointer"
            >
              <RefreshCw className={`w-3.5 h-3.5 ${refreshing ? 'animate-spin' : ''}`} />
            </button>
            <button
              type="button"
              onClick={() => setDark((v) => !v)}
              title="Toggle theme"
              className="p-1.5 rounded hover:bg-slate-100 dark:hover:bg-gf-elevated text-slate-500 dark:text-[#8e95a5] cursor-pointer"
            >
              {dark ? <Sun className="w-4 h-4" /> : <Moon className="w-4 h-4" />}
            </button>
          </div>
        </header>

        <main className="flex-1 overflow-y-auto p-5">
          <Outlet />
        </main>
      </div>
    </div>
  );
}
