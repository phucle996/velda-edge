import { BrowserRouter, Navigate, Route, Routes } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { Toaster } from 'sonner';
import { AuthProvider, useAuth } from './auth/AuthContext';
import { SettingsProvider, useSettings } from './settings/SettingsContext';
import { LoginPage } from './features/login/LoginPage';
import { ForcePasswordChangePage } from './features/login/ForcePasswordChangePage';
import { AccessPage } from './features/access/AccessPage';
import { AccountPage } from './features/me/AccountPage';
import { AppShell } from './components/AppShell';
import { OverviewPage } from './features/overview/OverviewPage';
import { ListenersPage } from './features/listeners/ListenersPage';
import { ListenerSetupPage } from './features/listeners/ListenerSetupPage';
import { UpstreamsPage } from './features/upstreams/UpstreamsPage';
import { UpstreamSetupPage } from './features/upstreams/UpstreamSetupPage';
import { RoutesPage } from './features/routes/RoutesPage';
import { RouteSetupPage } from './features/routes/RouteSetupPage';
import { PluginsPage } from './features/plugins/PluginsPage';
import { PluginSetupPage } from './features/plugins/PluginSetupPage';
import { ETPsPage } from './features/etps/ETPsPage';
import { ETPSetupPage } from './features/etps/ETPSetupPage';
import { TLSPage } from './features/tls/TLSPage';
import { ChangesPage } from './features/changes/ChangesPage';
import { DiscussionDetailPage } from './features/changes/DiscussionDetailPage';
import { ReleasesPage } from './features/releases/ReleasesPage';
import { ConfigOpsPage } from './features/config-ops/ConfigOpsPage';
import { AuditLogsPage } from './features/audit/AuditLogsPage';
import { ConnectionsPage } from './features/observability/connections/ConnectionsPage';
import { ConnectionSetupPage } from './features/observability/connections/ConnectionSetupPage';
import { MetricsPage } from './features/observability/metrics/MetricsPage';
import { LogsPage } from './features/observability/logs/LogsPage';
import { TracingPage } from './features/observability/tracing/TracingPage';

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
    return <LoginPage />;
  }

  if (user.must_change_password) {
    return <ForcePasswordChangePage />;
  }

  return (
    <Routes>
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
        <Route path="plugins/new" element={<Navigate to="/plugins" replace />} />
        <Route path="plugins/new/:kind" element={<PluginSetupPage />} />
        <Route path="plugins/:id" element={<PluginSetupPage />} />
        <Route path="etps" element={<ETPsPage />} />
        <Route path="etps/new" element={<Navigate to="/etps" replace />} />
        <Route path="etps/new/:kind" element={<ETPSetupPage />} />
        <Route path="etps/:id" element={<ETPSetupPage />} />
        <Route path="tls" element={<TLSPage />} />
        <Route path="changes" element={<ChangesPage />} />
        <Route path="changes/discussions/:id" element={<DiscussionDetailPage />} />
        <Route path="releases" element={<ReleasesPage />} />
        <Route path="config-ops" element={<ConfigOpsPage />} />
        <Route path="audit" element={<AuditLogsPage />} />
        <Route path="access" element={<AccessPage />} />
        <Route path="account" element={<AccountPage />} />
        <Route path="obs/connections" element={<ConnectionsPage />} />
        <Route path="obs/connections/new" element={<Navigate to="/obs/connections" replace />} />
        <Route path="obs/connections/new/:provider" element={<ConnectionSetupPage />} />
        <Route path="obs/connections/:id" element={<ConnectionSetupPage />} />
        <Route path="obs/metrics" element={<MetricsPage />} />
        <Route path="obs/logs" element={<LogsPage />} />
        <Route path="obs/tracing" element={<TracingPage />} />
        <Route path="*" element={<Navigate to="/" replace />} />
      </Route>
    </Routes>
  );
}

function ThemedToaster() {
  const { resolvedTheme } = useSettings();
  return (
    <Toaster
      theme={resolvedTheme}
      position="top-right"
      richColors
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
