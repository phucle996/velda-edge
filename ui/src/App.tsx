import { Suspense, lazy } from 'react';
import { BrowserRouter, Link, Navigate, Route, Routes } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { ShieldOff, UserCog } from 'lucide-react';
import { Toaster } from 'sonner';
import { AuthProvider, useAuth } from './auth/AuthContext';
import { SettingsProvider, useSettings } from './settings/SettingsContext';
import { AppShell } from './components/AppShell';

const LoginPage = lazy(() => import('./features/login/LoginPage').then((m) => ({ default: m.LoginPage })));
const ForcePasswordChangePage = lazy(() =>
  import('./features/login/ForcePasswordChangePage').then((m) => ({ default: m.ForcePasswordChangePage })),
);
const OverviewPage = lazy(() => import('./features/overview/OverviewPage').then((m) => ({ default: m.OverviewPage })));
const ListenersPage = lazy(() =>
  import('./features/listeners/ListenersPage').then((m) => ({ default: m.ListenersPage })),
);
const ListenerSetupPage = lazy(() =>
  import('./features/listeners/ListenerSetupPage').then((m) => ({ default: m.ListenerSetupPage })),
);
const UpstreamsPage = lazy(() =>
  import('./features/upstreams/UpstreamsPage').then((m) => ({ default: m.UpstreamsPage })),
);
const UpstreamSetupPage = lazy(() =>
  import('./features/upstreams/UpstreamSetupPage').then((m) => ({ default: m.UpstreamSetupPage })),
);
const RoutesPage = lazy(() => import('./features/routes/RoutesPage').then((m) => ({ default: m.RoutesPage })));
const RouteSetupPage = lazy(() =>
  import('./features/routes/RouteSetupPage').then((m) => ({ default: m.RouteSetupPage })),
);
const PluginsPage = lazy(() => import('./features/plugins/PluginsPage').then((m) => ({ default: m.PluginsPage })));
const PluginSetupPage = lazy(() =>
  import('./features/plugins/PluginSetupPage').then((m) => ({ default: m.PluginSetupPage })),
);
const ContainersPage = lazy(() =>
  import('./features/containers/ContainersPage').then((m) => ({ default: m.ContainersPage })),
);
const AiModelsPage = lazy(() =>
  import('./features/ai/AiModelsPage').then((m) => ({ default: m.AiModelsPage })),
);
const AiModelSetupPage = lazy(() =>
  import('./features/ai/AiModelSetupPage').then((m) => ({ default: m.AiModelSetupPage })),
);
const LlmUpstreamsPage = lazy(() =>
  import('./features/ai/LlmUpstreamsPage').then((m) => ({ default: m.LlmUpstreamsPage })),
);
const LlmUpstreamSetupPage = lazy(() =>
  import('./features/ai/LlmUpstreamSetupPage').then((m) => ({ default: m.LlmUpstreamSetupPage })),
);
const AiKeysPage = lazy(() =>
  import('./features/ai/AiKeysPage').then((m) => ({ default: m.AiKeysPage })),
);
const AiKeySetupPage = lazy(() =>
  import('./features/ai/AiKeySetupPage').then((m) => ({ default: m.AiKeySetupPage })),
);
const ETPsPage = lazy(() => import('./features/etps/ETPsPage').then((m) => ({ default: m.ETPsPage })));
const ETPSetupPage = lazy(() => import('./features/etps/ETPSetupPage').then((m) => ({ default: m.ETPSetupPage })));
const TLSPage = lazy(() => import('./features/tls/TLSPage').then((m) => ({ default: m.TLSPage })));
const ChangesPage = lazy(() => import('./features/changes/ChangesPage').then((m) => ({ default: m.ChangesPage })));
const NewPRPage = lazy(() => import('./features/changes/NewPRPage').then((m) => ({ default: m.NewPRPage })));
const PRDetailPage = lazy(() => import('./features/changes/PRDetailPage').then((m) => ({ default: m.PRDetailPage })));
const DiscussionDetailPage = lazy(() =>
  import('./features/changes/DiscussionDetailPage').then((m) => ({ default: m.DiscussionDetailPage })),
);
const ReleasesPage = lazy(() => import('./features/releases/ReleasesPage').then((m) => ({ default: m.ReleasesPage })));
const ConfigOpsPage = lazy(() =>
  import('./features/config-ops/ConfigOpsPage').then((m) => ({ default: m.ConfigOpsPage })),
);
const AuditLogsPage = lazy(() => import('./features/audit/AuditLogsPage').then((m) => ({ default: m.AuditLogsPage })));
const AccessPage = lazy(() => import('./features/access/AccessPage').then((m) => ({ default: m.AccessPage })));
const AccountPage = lazy(() => import('./features/me/AccountPage').then((m) => ({ default: m.AccountPage })));
const ConnectionsPage = lazy(() =>
  import('./features/observability/connections/ConnectionsPage').then((m) => ({ default: m.ConnectionsPage })),
);
const ConnectionSetupPage = lazy(() =>
  import('./features/observability/connections/ConnectionSetupPage').then((m) => ({
    default: m.ConnectionSetupPage,
  })),
);
const MetricsPage = lazy(() =>
  import('./features/observability/metrics/MetricsPage').then((m) => ({ default: m.MetricsPage })),
);
const LogsPage = lazy(() => import('./features/observability/logs/LogsPage').then((m) => ({ default: m.LogsPage })));
const TracingPage = lazy(() =>
  import('./features/observability/tracing/TracingPage').then((m) => ({ default: m.TracingPage })),
);
const AlertsPage = lazy(() =>
  import('./features/observability/alerts/AlertsPage').then((m) => ({ default: m.AlertsPage })),
);
const RunbookPage = lazy(() =>
  import('./features/runbook/RunbookPage').then((m) => ({ default: m.RunbookPage })),
);
const NotFoundPage = lazy(() =>
  import('./features/not-found/NotFoundPage').then((m) => ({ default: m.NotFoundPage })),
);

function RouteFallback() {
  const { t } = useTranslation();
  return (
    <div className="py-20 flex items-center justify-center text-slate-500 dark:text-[#8e95a5] text-sm">
      {t('common.loadingConsole')}
    </div>
  );
}

function NoAccessPage() {
  return (
    <div className="py-16 flex items-center justify-center">
      <div className="max-w-md w-full rounded-lg border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#141619] p-6 text-center space-y-3">
        <div className="mx-auto w-10 h-10 rounded-full bg-amber-500/10 text-amber-600 dark:text-[#FF9830] flex items-center justify-center">
          <ShieldOff className="w-5 h-5" />
        </div>
        <h2 className="text-base font-semibold text-[#24292E] dark:text-[#F0F2F5]">No role assigned yet</h2>
        <p className="text-xs text-slate-600 dark:text-[#8E95A5] leading-relaxed">
          Your account currently has no role or permissions. Contact an administrator with{' '}
          <code className="mono">roles:assign</code> to grant access. You can still manage your password, 2FA, and OAuth2
          links under My Account.
        </p>
        <div className="pt-1">
          <Link
            to="/account"
            className="inline-flex items-center gap-1.5 rounded bg-[var(--velda-accent)] dark:bg-[var(--velda-accent-dark)] px-3.5 py-1.5 text-xs font-medium text-white hover:opacity-95"
          >
            <UserCog className="w-3.5 h-3.5" /> Open My Account
          </Link>
        </div>
      </div>
    </div>
  );
}

function AppRoutes() {
  const { user, loading } = useAuth();
  const { t } = useTranslation();

  if (loading) {
    return (
      <div className="h-full flex items-center justify-center bg-[#F3F5F9] dark:bg-[#0B0D12] text-slate-500 dark:text-[#8e95a5] text-sm">
        {t('common.loadingConsole')}
      </div>
    );
  }

  if (!user) {
    return (
      <Suspense fallback={<RouteFallback />}>
        <Routes>
          <Route path="/login" element={<LoginPage />} />
          <Route path="*" element={<Navigate to="/login" replace />} />
        </Routes>
      </Suspense>
    );
  }

  if (user.must_change_password) {
    return (
      <Suspense fallback={<RouteFallback />}>
        <ForcePasswordChangePage />
      </Suspense>
    );
  }

  const hasAnyAccess = (user.permissions?.length ?? 0) > 0;
  if (!hasAnyAccess) {
    return (
      <Routes>
        <Route element={<AppShell />}>
          <Route path="account" element={<AccountPage />} />
          <Route path="*" element={<NoAccessPage />} />
        </Route>
      </Routes>
    );
  }

  return (
    <Routes>
      <Route path="/login" element={<Navigate to="/" replace />} />
      <Route element={<AppShell />}>
        <Route index element={<OverviewPage />} />
        <Route path="listeners" element={<ListenersPage />} />
        <Route path="listeners/new" element={<ListenerSetupPage />} />
        <Route path="listeners/:id" element={<ListenerSetupPage />} />
        <Route path="upstreams" element={<UpstreamsPage />} />
        <Route path="upstreams/new" element={<UpstreamSetupPage />} />
        <Route path="upstreams/:id" element={<UpstreamSetupPage />} />
        <Route path="routes" element={<RoutesPage />} />
        <Route path="routes/new" element={<RouteSetupPage />} />
        <Route path="routes/:id" element={<RouteSetupPage />} />
        <Route path="plugins" element={<PluginsPage />} />
        <Route path="plugins/new/:kind" element={<PluginSetupPage />} />
        <Route path="plugins/:id" element={<PluginSetupPage />} />
        <Route path="containers" element={<ContainersPage />} />
        <Route path="ai/models" element={<AiModelsPage />} />
        <Route path="ai/models/new" element={<AiModelSetupPage />} />
        <Route path="ai/models/:id" element={<AiModelSetupPage />} />
        <Route path="ai/upstreams" element={<LlmUpstreamsPage />} />
        <Route path="ai/upstreams/new" element={<LlmUpstreamSetupPage />} />
        <Route path="ai/upstreams/:id" element={<LlmUpstreamSetupPage />} />
        <Route path="ai/keys" element={<AiKeysPage />} />
        <Route path="ai/keys/new" element={<AiKeySetupPage />} />
        <Route path="etps" element={<ETPsPage />} />
        <Route path="etps/new/:kind" element={<ETPSetupPage />} />
        <Route path="etps/:id" element={<ETPSetupPage />} />
        <Route path="tls" element={<TLSPage />} />
        <Route path="changes" element={<ChangesPage />} />
        <Route path="changes/prs/new" element={<NewPRPage />} />
        <Route path="changes/prs/:id" element={<PRDetailPage />} />
        <Route path="changes/discussions/:id" element={<DiscussionDetailPage />} />
        <Route path="releases" element={<ReleasesPage />} />
        <Route path="config-ops" element={<ConfigOpsPage />} />
        <Route path="audit" element={<AuditLogsPage />} />
        <Route path="access" element={<AccessPage />} />
        <Route path="account" element={<AccountPage />} />
        <Route path="obs/connections" element={<ConnectionsPage />} />
        <Route path="obs/connections/new/:provider" element={<ConnectionSetupPage />} />
        <Route path="obs/connections/:id" element={<ConnectionSetupPage />} />
        <Route path="obs/metrics" element={<MetricsPage />} />
        <Route path="obs/logs" element={<LogsPage />} />
        <Route path="obs/tracing" element={<TracingPage />} />
        <Route path="obs/alerts" element={<AlertsPage />} />
        <Route path="runbook" element={<RunbookPage />} />
        <Route path="*" element={<NotFoundPage />} />
      </Route>
    </Routes>
  );
}

function ThemedToaster() {
  const { resolvedTheme } = useSettings();
  return (
    <Toaster
      theme={resolvedTheme}
      position="bottom-right"
      richColors
      closeButton
      toastOptions={{ className: 'velda-toast' }}
    />
  );
}

export default function App() {
  return (
    <BrowserRouter>
      <SettingsProvider>
        <AuthProvider>
          <AppRoutes />
          <ThemedToaster />
        </AuthProvider>
      </SettingsProvider>
    </BrowserRouter>
  );
}
