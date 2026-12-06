import { useState } from 'react';
import { toast } from 'sonner';
import {
  Activity,
  ArrowLeft,
  CheckCircle2,
  KeyRound,
  Plus,
  Save,
  Settings2,
  ShieldCheck,
  Trash2,
  XCircle,
  Zap,
} from 'lucide-react';
import { apiRequest } from '../../../api/client';
import type { ObsConnection, ObsSignal } from '../../../api/types';
import {
  Badge,
  Button,
  Field,
  Input,
  Panel,
  Select,
  Switch,
  TabBar,
  Textarea,
} from '../../../components/ui';
import { getCatalogItem, type ProviderCatalogItem } from './catalog';

type SetupTab = 'settings' | 'auth' | 'tls' | 'test';
type AuthType = 'none' | 'basic' | 'bearer' | 'api_key';

interface HeaderPair {
  key: string;
  value: string;
}

interface ProbeResult {
  ok: boolean;
  probe_url?: string;
  status_code?: number;
  latency_ms: number;
  error?: string;
}

function readStr(obj: Record<string, unknown> | undefined, key: string, fallback = ''): string {
  const v = obj?.[key];
  return typeof v === 'string' ? v : fallback;
}

function readNum(obj: Record<string, unknown> | undefined, key: string, fallback: number): number {
  const v = obj?.[key];
  return typeof v === 'number' && Number.isFinite(v) ? v : fallback;
}

function readBool(obj: Record<string, unknown> | undefined, key: string, fallback: boolean): boolean {
  const v = obj?.[key];
  return typeof v === 'boolean' ? v : fallback;
}

function readHeaders(authObj: Record<string, unknown> | undefined): HeaderPair[] {
  const raw = authObj?.custom_headers;
  if (!Array.isArray(raw)) return [];
  return raw
    .map((item) => {
      if (item && typeof item === 'object') {
        const rec = item as Record<string, unknown>;
        return { key: String(rec.key ?? ''), value: String(rec.value ?? '') };
      }
      return null;
    })
    .filter((x): x is HeaderPair => Boolean(x && x.key));
}

export function ConnectionSetup({
  catalogItem,
  initial,
  canWrite,
  onBack,
  onSaved,
  onDelete,
}: {
  catalogItem: ProviderCatalogItem;
  initial: ObsConnection | null;
  canWrite: boolean;
  onBack: () => void;
  onSaved: (saved: ObsConnection) => void;
  onDelete?: (conn: ObsConnection) => void;
}) {
  const info = initial ? getCatalogItem(initial.provider) : catalogItem;
  const initAuth = initial?.auth ?? {};
  const initTls = initial?.tls ?? {};
  const initSettings = { ...info.defaultSettings, ...(initial?.settings ?? {}) };

  const [tab, setTab] = useState<SetupTab>('settings');
  const [savedId, setSavedId] = useState<string | null>(initial?.id ?? null);

  // Connection & General
  const [name, setName] = useState(initial?.name ?? `${info.name} Primary`);
  const [signal, setSignal] = useState<ObsSignal>(initial?.signal ?? info.defaultSignal);
  const [endpoint, setEndpoint] = useState(initial?.endpoint ?? info.defaultEndpoint);
  const [isDefault, setIsDefault] = useState(initial ? initial.is_default : true);
  const [enabled, setEnabled] = useState(initial ? initial.enabled : true);

  // Provider-specific settings
  const [settings, setSettings] = useState<Record<string, unknown>>(initSettings);

  // Authentication
  const initAuthType = (() => {
    const t = readStr(initAuth, 'type', 'none').toLowerCase();
    if (t === 'basic' || t === 'bearer' || t === 'api_key') return t as AuthType;
    return 'none';
  })();
  const [authType, setAuthType] = useState<AuthType>(initAuthType);
  const [basicUser, setBasicUser] = useState(readStr(initAuth, 'username'));
  const [basicPass, setBasicPass] = useState(readStr(initAuth, 'password'));
  const [bearerToken, setBearerToken] = useState(readStr(initAuth, 'token'));
  const [apiKeyHeader, setApiKeyHeader] = useState(readStr(initAuth, 'header_name', 'X-API-Key'));
  const [apiKeyValue, setApiKeyValue] = useState(readStr(initAuth, 'api_key'));
  const [customHeaders, setCustomHeaders] = useState<HeaderPair[]>(readHeaders(initAuth));

  // TLS & mTLS
  const [skipVerify, setSkipVerify] = useState(readBool(initTls, 'insecure_skip_verify', false));
  const [caPem, setCaPem] = useState(readStr(initTls, 'ca_pem'));
  const [mtlsEnabled, setMtlsEnabled] = useState(
    Boolean(readStr(initTls, 'client_cert_pem') || readStr(initTls, 'client_key_pem')),
  );
  const [clientCertPem, setClientCertPem] = useState(readStr(initTls, 'client_cert_pem'));
  const [clientKeyPem, setClientKeyPem] = useState(readStr(initTls, 'client_key_pem'));

  // Save & Test state
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  const [probeResult, setProbeResult] = useState<ProbeResult | null>(null);

  const setSetting = (k: string, v: unknown) => {
    setSettings((prev) => ({ ...prev, [k]: v }));
  };

  const buildPayload = () => {
    const auth: Record<string, unknown> = {};
    if (authType !== 'none') auth.type = authType;
    if (authType === 'basic') {
      auth.username = basicUser.trim();
      auth.password = basicPass;
    } else if (authType === 'bearer') {
      auth.token = bearerToken.trim();
    } else if (authType === 'api_key') {
      auth.header_name = apiKeyHeader.trim() || 'X-API-Key';
      auth.api_key = apiKeyValue.trim();
    }
    const cleanHeaders = customHeaders
      .map((h) => ({ key: h.key.trim(), value: h.value }))
      .filter((h) => h.key !== '');
    if (cleanHeaders.length > 0) {
      auth.custom_headers = cleanHeaders;
    }

    const tls: Record<string, unknown> = {};
    if (skipVerify) tls.insecure_skip_verify = true;
    if (caPem.trim()) tls.ca_pem = caPem.trim();
    if (mtlsEnabled) {
      if (clientCertPem.trim()) tls.client_cert_pem = clientCertPem.trim();
      if (clientKeyPem.trim()) tls.client_key_pem = clientKeyPem.trim();
    }

    return {
      name: name.trim(),
      signal,
      provider: info.provider,
      endpoint: endpoint.trim(),
      auth,
      tls,
      settings,
      is_default: isDefault,
      enabled,
    };
  };

  const persistConnection = async (): Promise<ObsConnection | null> => {
    const body = buildPayload();
    if (!body.name) {
      toast.error('Data source name is required');
      setTab('settings');
      return null;
    }
    if (!body.endpoint) {
      toast.error('Endpoint URL is required');
      setTab('settings');
      return null;
    }
    setSaving(true);
    try {
      let saved: ObsConnection;
      if (savedId) {
        saved = await apiRequest<ObsConnection>(`/api/v1/obs/connections/${encodeURIComponent(savedId)}`, {
          method: 'PUT',
          body,
        });
      } else {
        saved = await apiRequest<ObsConnection>('/api/v1/obs/connections', {
          method: 'POST',
          body,
        });
        setSavedId(saved.id);
      }
      onSaved(saved);
      return saved;
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to save data source');
      return null;
    } finally {
      setSaving(false);
    }
  };

  const runProbe = async (id: string) => {
    setTesting(true);
    try {
      const res = await apiRequest<ProbeResult>(`/api/v1/obs/connections/${encodeURIComponent(id)}/test`, {
        method: 'POST',
      });
      setProbeResult(res);
      if (res.ok) {
        toast.success(`Data source is working (HTTP ${res.status_code}, ${res.latency_ms}ms)`);
      } else {
        toast.error(`Health check failed: ${res.error ?? `HTTP ${res.status_code}`}`);
      }
    } catch (err) {
      const msg = err instanceof Error ? err.message : 'Connection probe failed';
      setProbeResult({ ok: false, latency_ms: 0, error: msg });
      toast.error(msg);
    } finally {
      setTesting(false);
    }
  };

  const handleSave = async () => {
    const saved = await persistConnection();
    if (saved) toast.success(`Saved data source "${saved.name}"`);
  };

  const handleSaveAndTest = async () => {
    const saved = await persistConnection();
    if (!saved) return;
    setTab('test');
    await runProbe(saved.id);
  };

  const probePreview = `${endpoint.trim().replace(/\/+$/, '')}${info.probePath}`;

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-3 min-w-0">
          <Button size="sm" variant="ghost" onClick={onBack}>
            <ArrowLeft className="w-3.5 h-3.5" /> Back
          </Button>
          <div className="w-10 h-10 rounded-lg bg-slate-50 dark:bg-[#111217] ring-1 ring-[#DCE1E7] dark:ring-[#2C3235] flex items-center justify-center p-1.5 shrink-0">
            <img src={info.iconUrl} alt={info.name} className="w-7 h-7 object-contain" />
          </div>
          <div className="min-w-0">
            <div className="flex items-center gap-2 flex-wrap">
              <h1 className="text-base font-semibold text-[#24292E] dark:text-[#F0F2F5] truncate">
                {name.trim() || info.name}
              </h1>
              <Badge tone="blue">{signal}</Badge>
              <Badge tone="neutral">{info.name}</Badge>
              {isDefault && <Badge tone="emerald">default</Badge>}
            </div>
            <p className="text-xs text-slate-500 dark:text-[#8E95A5] truncate">{info.tagline}</p>
          </div>
        </div>

        <div className="flex items-center gap-2">
          {initial && onDelete && canWrite && (
            <Button variant="danger" onClick={() => onDelete(initial)} disabled={saving || testing}>
              <Trash2 className="w-3.5 h-3.5" /> Delete
            </Button>
          )}
          {canWrite && (
            <>
              <Button variant="secondary" onClick={() => void handleSave()} disabled={saving || testing}>
                <Save className="w-3.5 h-3.5" /> Save
              </Button>
              <Button variant="primary" onClick={() => void handleSaveAndTest()} disabled={saving || testing}>
                <Zap className="w-3.5 h-3.5" /> {testing ? 'Testing…' : 'Save & Test'}
              </Button>
            </>
          )}
        </div>
      </div>

      <TabBar<SetupTab>
        active={tab}
        onChange={setTab}
        tabs={[
          { key: 'settings', label: 'Connection & Settings', icon: Settings2 },
          { key: 'auth', label: 'Authentication', icon: KeyRound },
          { key: 'tls', label: 'TLS & mTLS', icon: ShieldCheck },
          { key: 'test', label: 'Test & Diagnostics', icon: Activity },
        ]}
      />

      {tab === 'settings' && (
        <div className="space-y-4">
          <Panel title="HTTP Connection" subtitle="Core destination URL and routing behavior for this data source">
            <div className="space-y-3.5 max-w-3xl">
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                <Field label="Data Source Name" required>
                  <Input
                    value={name}
                    onChange={(e) => setName(e.target.value)}
                    placeholder={`${info.name} Production`}
                    disabled={!canWrite}
                  />
                </Field>
                <Field
                  label="Observability Signal"
                  hint={info.supportedSignals.length > 1 ? 'multi-signal backend' : 'fixed by provider'}
                >
                  {info.supportedSignals.length > 1 ? (
                    <Select
                      value={signal}
                      onChange={(e) => setSignal(e.target.value as ObsSignal)}
                      disabled={!canWrite}
                    >
                      {info.supportedSignals.map((s) => (
                        <option key={s} value={s}>
                          {s}
                        </option>
                      ))}
                    </Select>
                  ) : (
                    <Input value={signal} disabled className="mono" />
                  )}
                </Field>
              </div>

              <Field label="Endpoint URL" hint={`Health probe: GET ${info.probePath}`} required>
                <Input
                  value={endpoint}
                  onChange={(e) => setEndpoint(e.target.value)}
                  placeholder={info.defaultEndpoint}
                  className="mono"
                  disabled={!canWrite}
                />
              </Field>

              <div className="grid grid-cols-1 sm:grid-cols-2 gap-4 pt-1">
                <div className="flex items-center justify-between rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/50 dark:bg-[#141619] px-3 py-2.5">
                  <div>
                    <div className="text-xs font-medium text-[#24292E] dark:text-[#F0F2F5]">
                      Default for {signal}
                    </div>
                    <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                      Pre-selected on the {signal} explore page
                    </div>
                  </div>
                  <Switch checked={isDefault} onChange={setIsDefault} disabled={!canWrite} />
                </div>
                <div className="flex items-center justify-between rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/50 dark:bg-[#141619] px-3 py-2.5">
                  <div>
                    <div className="text-xs font-medium text-[#24292E] dark:text-[#F0F2F5]">Enabled</div>
                    <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                      Allow Control Plane proxy queries
                    </div>
                  </div>
                  <Switch checked={enabled} onChange={setEnabled} disabled={!canWrite} />
                </div>
              </div>
            </div>
          </Panel>

          <Panel
            title={`${info.name} Settings`}
            subtitle={`Provider-specific query parameters and tuning options for ${info.name}`}
          >
            <div className="space-y-3.5 max-w-3xl">
              {info.provider === 'prometheus' && (
                <>
                  <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                    <Field label="HTTP Method">
                      <Select
                        value={readStr(settings, 'http_method', 'GET')}
                        onChange={(e) => setSetting('http_method', e.target.value)}
                        disabled={!canWrite}
                      >
                        <option value="GET">GET — cache-friendly queries</option>
                        <option value="POST">POST — large PromQL expressions</option>
                      </Select>
                    </Field>
                    <Field label="Scrape Interval" hint="min step hint">
                      <Input
                        value={readStr(settings, 'scrape_interval', '15s')}
                        onChange={(e) => setSetting('scrape_interval', e.target.value)}
                        placeholder="15s"
                        className="mono"
                        disabled={!canWrite}
                      />
                    </Field>
                    <Field label="Query Timeout (sec)" hint="1..120s">
                      <Input
                        type="number"
                        min={1}
                        max={120}
                        value={readNum(settings, 'query_timeout_sec', 15)}
                        onChange={(e) => setSetting('query_timeout_sec', Number(e.target.value) || 15)}
                        disabled={!canWrite}
                      />
                    </Field>
                  </div>
                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                    <Field label="Default Query Step">
                      <Input
                        value={readStr(settings, 'default_step', '15s')}
                        onChange={(e) => setSetting('default_step', e.target.value)}
                        placeholder="15s"
                        className="mono"
                        disabled={!canWrite}
                      />
                    </Field>
                    <Field label="Custom Query Params" hint="optional key=val&...">
                      <Input
                        value={readStr(settings, 'custom_query_params', '')}
                        onChange={(e) => setSetting('custom_query_params', e.target.value)}
                        placeholder="timeout=10s"
                        className="mono"
                        disabled={!canWrite}
                      />
                    </Field>
                  </div>
                  <div className="flex items-center justify-between rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/50 dark:bg-[#141619] px-3 py-2.5">
                    <div>
                      <div className="text-xs font-medium text-[#24292E] dark:text-[#F0F2F5]">Exemplars Enabled</div>
                      <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                        Correlate metric data points with Tempo/Jaeger trace IDs
                      </div>
                    </div>
                    <Switch
                      checked={readBool(settings, 'exemplars_enabled', true)}
                      onChange={(v) => setSetting('exemplars_enabled', v)}
                      disabled={!canWrite}
                    />
                  </div>
                </>
              )}

              {info.provider === 'victoriametrics' && (
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                  <Field label="Tenant ID" hint="AccountID:ProjectID (optional)">
                    <Input
                      value={readStr(settings, 'tenant_id', '')}
                      onChange={(e) => setSetting('tenant_id', e.target.value)}
                      placeholder="0:0"
                      className="mono"
                      disabled={!canWrite}
                    />
                  </Field>
                  <Field label="Default Step">
                    <Input
                      value={readStr(settings, 'default_step', '15s')}
                      onChange={(e) => setSetting('default_step', e.target.value)}
                      className="mono"
                      disabled={!canWrite}
                    />
                  </Field>
                  <Field label="Max Lookback">
                    <Input
                      value={readStr(settings, 'max_lookback', '5m')}
                      onChange={(e) => setSetting('max_lookback', e.target.value)}
                      className="mono"
                      disabled={!canWrite}
                    />
                  </Field>
                  <Field label="Query Timeout (sec)" hint="1..120s">
                    <Input
                      type="number"
                      min={1}
                      max={120}
                      value={readNum(settings, 'query_timeout_sec', 15)}
                      onChange={(e) => setSetting('query_timeout_sec', Number(e.target.value) || 15)}
                      disabled={!canWrite}
                    />
                  </Field>
                </div>
              )}

              {info.provider === 'mimir' && (
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                  <Field label="Org / Tenant ID" hint="Sent as X-Scope-OrgID header">
                    <Input
                      value={readStr(settings, 'org_id', '')}
                      onChange={(e) => setSetting('org_id', e.target.value)}
                      placeholder="velda-edge"
                      className="mono"
                      disabled={!canWrite}
                    />
                  </Field>
                  <Field label="Scrape Interval">
                    <Input
                      value={readStr(settings, 'scrape_interval', '15s')}
                      onChange={(e) => setSetting('scrape_interval', e.target.value)}
                      className="mono"
                      disabled={!canWrite}
                    />
                  </Field>
                  <Field label="Default Query Step">
                    <Input
                      value={readStr(settings, 'default_step', '15s')}
                      onChange={(e) => setSetting('default_step', e.target.value)}
                      className="mono"
                      disabled={!canWrite}
                    />
                  </Field>
                  <Field label="Query Timeout (sec)" hint="1..120s">
                    <Input
                      type="number"
                      min={1}
                      max={120}
                      value={readNum(settings, 'query_timeout_sec', 20)}
                      onChange={(e) => setSetting('query_timeout_sec', Number(e.target.value) || 20)}
                      disabled={!canWrite}
                    />
                  </Field>
                </div>
              )}

              {info.provider === 'loki' && (
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                  <Field label="Tenant ID (X-Scope-OrgID)" hint="optional for multi-tenant Loki">
                    <Input
                      value={readStr(settings, 'tenant_id', '')}
                      onChange={(e) => setSetting('tenant_id', e.target.value)}
                      placeholder="velda-prod"
                      className="mono"
                      disabled={!canWrite}
                    />
                  </Field>
                  <Field label="Max Lines per Query">
                    <Input
                      type="number"
                      min={10}
                      max={10000}
                      value={readNum(settings, 'max_lines', 1000)}
                      onChange={(e) => setSetting('max_lines', Number(e.target.value) || 1000)}
                      disabled={!canWrite}
                    />
                  </Field>
                  <Field label="Derived TraceID Regex" hint="extract trace link from log line">
                    <Input
                      value={readStr(settings, 'derived_trace_regex', 'trace_id=([a-fA-F0-9]+)')}
                      onChange={(e) => setSetting('derived_trace_regex', e.target.value)}
                      className="mono"
                      disabled={!canWrite}
                    />
                  </Field>
                  <Field label="Query Timeout (sec)" hint="1..120s">
                    <Input
                      type="number"
                      min={1}
                      max={120}
                      value={readNum(settings, 'query_timeout_sec', 15)}
                      onChange={(e) => setSetting('query_timeout_sec', Number(e.target.value) || 15)}
                      disabled={!canWrite}
                    />
                  </Field>
                </div>
              )}

              {info.provider === 'clickhouse' && (
                <>
                  <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                    <Field label="Database">
                      <Input
                        value={readStr(settings, 'database', 'default')}
                        onChange={(e) => setSetting('database', e.target.value)}
                        className="mono"
                        disabled={!canWrite}
                      />
                    </Field>
                    <Field label="Default Table">
                      <Input
                        value={readStr(settings, 'table', 'velda_access_logs')}
                        onChange={(e) => setSetting('table', e.target.value)}
                        className="mono"
                        disabled={!canWrite}
                      />
                    </Field>
                    <Field label="Time Column">
                      <Input
                        value={readStr(settings, 'time_column', 'timestamp')}
                        onChange={(e) => setSetting('time_column', e.target.value)}
                        className="mono"
                        disabled={!canWrite}
                      />
                    </Field>
                  </div>
                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 items-end">
                    <Field label="Query Timeout (sec)" hint="1..120s">
                      <Input
                        type="number"
                        min={1}
                        max={120}
                        value={readNum(settings, 'query_timeout_sec', 30)}
                        onChange={(e) => setSetting('query_timeout_sec', Number(e.target.value) || 30)}
                        disabled={!canWrite}
                      />
                    </Field>
                    <div className="flex items-center justify-between rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/50 dark:bg-[#141619] px-3 py-2">
                      <span className="text-xs font-medium text-[#24292E] dark:text-[#F0F2F5]">
                        HTTP Gzip Compression
                      </span>
                      <Switch
                        checked={readBool(settings, 'http_compression', true)}
                        onChange={(v) => setSetting('http_compression', v)}
                        disabled={!canWrite}
                      />
                    </div>
                  </div>
                </>
              )}

              {info.provider === 'elasticsearch' && (
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                  <Field label="Index Pattern">
                    <Input
                      value={readStr(settings, 'index_pattern', 'velda-logs-*')}
                      onChange={(e) => setSetting('index_pattern', e.target.value)}
                      className="mono"
                      disabled={!canWrite}
                    />
                  </Field>
                  <Field label="Time Field">
                    <Input
                      value={readStr(settings, 'time_field', '@timestamp')}
                      onChange={(e) => setSetting('time_field', e.target.value)}
                      className="mono"
                      disabled={!canWrite}
                    />
                  </Field>
                  <Field label="Max Concurrent Shard Requests">
                    <Input
                      type="number"
                      min={1}
                      max={64}
                      value={readNum(settings, 'max_concurrent_shards', 5)}
                      onChange={(e) => setSetting('max_concurrent_shards', Number(e.target.value) || 5)}
                      disabled={!canWrite}
                    />
                  </Field>
                  <Field label="Query Timeout (sec)" hint="1..120s">
                    <Input
                      type="number"
                      min={1}
                      max={120}
                      value={readNum(settings, 'query_timeout_sec', 15)}
                      onChange={(e) => setSetting('query_timeout_sec', Number(e.target.value) || 15)}
                      disabled={!canWrite}
                    />
                  </Field>
                </div>
              )}

              {info.provider === 'tempo' && (
                <>
                  <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                    <Field label="Tenant ID (X-Scope-OrgID)">
                      <Input
                        value={readStr(settings, 'tenant_id', '')}
                        onChange={(e) => setSetting('tenant_id', e.target.value)}
                        placeholder="optional"
                        className="mono"
                        disabled={!canWrite}
                      />
                    </Field>
                    <Field label="Default Search Limit">
                      <Input
                        type="number"
                        min={5}
                        max={500}
                        value={readNum(settings, 'search_limit', 50)}
                        onChange={(e) => setSetting('search_limit', Number(e.target.value) || 50)}
                        disabled={!canWrite}
                      />
                    </Field>
                    <Field label="Query Timeout (sec)" hint="1..120s">
                      <Input
                        type="number"
                        min={1}
                        max={120}
                        value={readNum(settings, 'query_timeout_sec', 15)}
                        onChange={(e) => setSetting('query_timeout_sec', Number(e.target.value) || 15)}
                        disabled={!canWrite}
                      />
                    </Field>
                  </div>
                  <div className="flex items-center justify-between rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/50 dark:bg-[#141619] px-3 py-2.5">
                    <div>
                      <div className="text-xs font-medium text-[#24292E] dark:text-[#F0F2F5]">
                        Service Map / Node Graph
                      </div>
                      <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                        Enable Tempo metrics-generator topology correlation
                      </div>
                    </div>
                    <Switch
                      checked={readBool(settings, 'node_graph_enabled', true)}
                      onChange={(v) => setSetting('node_graph_enabled', v)}
                      disabled={!canWrite}
                    />
                  </div>
                </>
              )}

              {info.provider === 'jaeger' && (
                <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                  <Field label="Default Search Limit">
                    <Input
                      type="number"
                      min={5}
                      max={500}
                      value={readNum(settings, 'search_limit', 50)}
                      onChange={(e) => setSetting('search_limit', Number(e.target.value) || 50)}
                      disabled={!canWrite}
                    />
                  </Field>
                  <Field label="Default Lookback">
                    <Input
                      value={readStr(settings, 'default_lookback', '1h')}
                      onChange={(e) => setSetting('default_lookback', e.target.value)}
                      className="mono"
                      disabled={!canWrite}
                    />
                  </Field>
                  <Field label="Query Timeout (sec)" hint="1..120s">
                    <Input
                      type="number"
                      min={1}
                      max={120}
                      value={readNum(settings, 'query_timeout_sec', 15)}
                      onChange={(e) => setSetting('query_timeout_sec', Number(e.target.value) || 15)}
                      disabled={!canWrite}
                    />
                  </Field>
                </div>
              )}
            </div>
          </Panel>
        </div>
      )}

      {tab === 'auth' && (
        <div className="space-y-4">
          <Panel title="Authentication" subtitle="Credentials injected by Control Plane when proxying requests">
            <div className="space-y-3.5 max-w-2xl">
              <Field label="Authentication Method">
                <Select
                  value={authType}
                  onChange={(e) => setAuthType(e.target.value as AuthType)}
                  disabled={!canWrite}
                >
                  <option value="none">No Authentication — direct internal network access</option>
                  <option value="basic">Basic Auth — HTTP Basic username and password</option>
                  <option value="bearer">Bearer Token — Authorization: Bearer header</option>
                  <option value="api_key">API Key Header — custom header name and key</option>
                </Select>
              </Field>

              {authType === 'basic' && (
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                  <Field label="Username" required>
                    <Input
                      value={basicUser}
                      onChange={(e) => setBasicUser(e.target.value)}
                      placeholder="prometheus"
                      disabled={!canWrite}
                    />
                  </Field>
                  <Field label="Password" required>
                    <Input
                      type="password"
                      value={basicPass}
                      onChange={(e) => setBasicPass(e.target.value)}
                      placeholder="••••••••"
                      disabled={!canWrite}
                    />
                  </Field>
                </div>
              )}

              {authType === 'bearer' && (
                <Field label="Bearer Token" required>
                  <Input
                    type="password"
                    value={bearerToken}
                    onChange={(e) => setBearerToken(e.target.value)}
                    placeholder="eyJhbGciOi..."
                    className="mono"
                    disabled={!canWrite}
                  />
                </Field>
              )}

              {authType === 'api_key' && (
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                  <Field label="Header Name" required>
                    <Input
                      value={apiKeyHeader}
                      onChange={(e) => setApiKeyHeader(e.target.value)}
                      placeholder="X-API-Key"
                      className="mono"
                      disabled={!canWrite}
                    />
                  </Field>
                  <Field label="API Key Value" required>
                    <Input
                      type="password"
                      value={apiKeyValue}
                      onChange={(e) => setApiKeyValue(e.target.value)}
                      placeholder="••••••••"
                      className="mono"
                      disabled={!canWrite}
                    />
                  </Field>
                </div>
              )}
            </div>
          </Panel>

          <Panel
            title="Custom HTTP Headers"
            subtitle="Extra headers forwarded on every query and health probe (e.g. X-Scope-OrgID, CF-Access-Client-Id)"
            actions={
              canWrite && (
                <Button
                  size="sm"
                  variant="secondary"
                  onClick={() => setCustomHeaders((prev) => [...prev, { key: '', value: '' }])}
                >
                  <Plus className="w-3.5 h-3.5" /> Add Header
                </Button>
              )
            }
          >
            {customHeaders.length === 0 ? (
              <div className="text-xs text-slate-500 dark:text-[#8E95A5]">
                No custom HTTP headers configured.
              </div>
            ) : (
              <div className="space-y-2 max-w-2xl">
                {customHeaders.map((h, idx) => (
                  <div key={idx} className="flex items-center gap-2">
                    <Input
                      className="w-56 mono"
                      placeholder="Header name"
                      value={h.key}
                      disabled={!canWrite}
                      onChange={(e) =>
                        setCustomHeaders((prev) =>
                          prev.map((row, i) => (i === idx ? { ...row, key: e.target.value } : row)),
                        )
                      }
                    />
                    <Input
                      className="flex-1 mono"
                      placeholder="Header value"
                      value={h.value}
                      disabled={!canWrite}
                      onChange={(e) =>
                        setCustomHeaders((prev) =>
                          prev.map((row, i) => (i === idx ? { ...row, value: e.target.value } : row)),
                        )
                      }
                    />
                    {canWrite && (
                      <Button
                        size="sm"
                        variant="danger"
                        onClick={() => setCustomHeaders((prev) => prev.filter((_, i) => i !== idx))}
                      >
                        <Trash2 className="w-3.5 h-3.5" />
                      </Button>
                    )}
                  </div>
                ))}
              </div>
            )}
          </Panel>
        </div>
      )}

      {tab === 'tls' && (
        <Panel
          title="TLS & Mutual TLS (mTLS)"
          subtitle="Transport security settings for HTTPS observability endpoints"
        >
          <div className="space-y-4 max-w-3xl">
            <div className="flex items-center justify-between rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/50 dark:bg-[#141619] px-3.5 py-2.5">
              <div>
                <div className="text-xs font-medium text-[#24292E] dark:text-[#F0F2F5]">
                  Skip TLS Certificate Verification
                </div>
                <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                  Disable server certificate validation (self-signed dev/lab environments only)
                </div>
              </div>
              <Switch checked={skipVerify} onChange={setSkipVerify} disabled={!canWrite} />
            </div>

            <Field label="Custom Root CA Certificate (PEM)" hint="optional — trust internal PKI">
              <Textarea
                rows={5}
                value={caPem}
                onChange={(e) => setCaPem(e.target.value)}
                placeholder="-----BEGIN CERTIFICATE-----&#10;...&#10;-----END CERTIFICATE-----"
                className="mono text-[11.5px]"
                disabled={!canWrite}
              />
            </Field>

            <div className="flex items-center justify-between rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/50 dark:bg-[#141619] px-3.5 py-2.5">
              <div>
                <div className="text-xs font-medium text-[#24292E] dark:text-[#F0F2F5]">
                  Client mTLS Authentication
                </div>
                <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">
                  Present a client X.509 certificate to the observability backend
                </div>
              </div>
              <Switch checked={mtlsEnabled} onChange={setMtlsEnabled} disabled={!canWrite} />
            </div>

            {mtlsEnabled && (
              <div className="grid grid-cols-1 lg:grid-cols-2 gap-3">
                <Field label="Client Certificate (PEM)" required>
                  <Textarea
                    rows={6}
                    value={clientCertPem}
                    onChange={(e) => setClientCertPem(e.target.value)}
                    placeholder="-----BEGIN CERTIFICATE-----"
                    className="mono text-[11.5px]"
                    disabled={!canWrite}
                  />
                </Field>
                <Field label="Client Private Key (PEM)" required>
                  <Textarea
                    rows={6}
                    value={clientKeyPem}
                    onChange={(e) => setClientKeyPem(e.target.value)}
                    placeholder="-----BEGIN PRIVATE KEY-----"
                    className="mono text-[11.5px]"
                    disabled={!canWrite}
                  />
                </Field>
              </div>
            )}
          </div>
        </Panel>
      )}

      {tab === 'test' && (
        <div className="space-y-4">
          <Panel
            title="Live Connectivity Probe"
            subtitle="Verifies DNS/network reachability, TLS/mTLS handshake, auth headers, and provider readiness endpoint"
            actions={
              <Button variant="primary" size="sm" onClick={() => void handleSaveAndTest()} disabled={saving || testing}>
                <Zap className="w-3.5 h-3.5" /> {testing ? 'Probing…' : 'Save & Run Probe'}
              </Button>
            }
          >
            <div className="space-y-4">
              <div className="grid grid-cols-1 sm:grid-cols-3 gap-3 text-xs">
                <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/60 dark:bg-[#141619] p-3">
                  <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">Probe Endpoint</div>
                  <div className="mono font-medium text-[#24292E] dark:text-[#F0F2F5] mt-1 break-all">
                    GET {probePreview}
                  </div>
                </div>
                <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/60 dark:bg-[#141619] p-3">
                  <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">Auth / Headers</div>
                  <div className="mono font-medium text-[#24292E] dark:text-[#F0F2F5] mt-1">
                    {authType} · {customHeaders.filter((h) => h.key.trim()).length} custom header(s)
                  </div>
                </div>
                <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50/60 dark:bg-[#141619] p-3">
                  <div className="text-[11px] text-slate-500 dark:text-[#8E95A5]">TLS / Timeout</div>
                  <div className="mono font-medium text-[#24292E] dark:text-[#F0F2F5] mt-1">
                    {mtlsEnabled ? 'mTLS' : caPem.trim() ? 'Custom CA' : skipVerify ? 'Skip Verify' : 'System CA'} ·{' '}
                    {readNum(settings, 'query_timeout_sec', 15)}s
                  </div>
                </div>
              </div>

              {probeResult ? (
                probeResult.ok ? (
                  <div className="flex items-start gap-3 rounded-md border border-[#73BF69]/40 bg-[#73BF69]/10 px-4 py-3 text-xs text-emerald-900 dark:text-[#73BF69]">
                    <CheckCircle2 className="w-5 h-5 shrink-0 mt-0.5" />
                    <div className="space-y-0.5">
                      <div className="font-semibold text-[13px]">Successfully connected to {info.name}</div>
                      <div className="mono">
                        HTTP {probeResult.status_code} · latency={probeResult.latency_ms}ms ·{' '}
                        {probeResult.probe_url || probePreview}
                      </div>
                    </div>
                  </div>
                ) : (
                  <div className="flex items-start gap-3 rounded-md border border-[#F2495C]/40 bg-[#F2495C]/10 px-4 py-3 text-xs text-rose-800 dark:text-[#FF7383]">
                    <XCircle className="w-5 h-5 shrink-0 mt-0.5" />
                    <div className="space-y-0.5">
                      <div className="font-semibold text-[13px]">Connection probe failed</div>
                      <div className="mono break-all">
                        {probeResult.error || `HTTP ${probeResult.status_code}`} ({probeResult.latency_ms}ms)
                      </div>
                    </div>
                  </div>
                )
              ) : (
                <div className="rounded border border-dashed border-[#DCE1E7] dark:border-[#2C3235] py-8 text-center text-xs text-slate-500 dark:text-[#8E95A5]">
                  Click <strong>Save &amp; Run Probe</strong> to verify live connectivity to {probePreview}.
                </div>
              )}
            </div>
          </Panel>
        </div>
      )}
    </div>
  );
}
