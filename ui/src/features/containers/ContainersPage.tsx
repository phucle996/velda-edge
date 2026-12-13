import { useCallback, useEffect, useMemo, useState, type ChangeEvent } from 'react';
import { useSearchParams } from 'react-router-dom';
import {
  Activity,
  Box,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Package,
  Play,
  RefreshCw,
  Rocket,
  XCircle,
} from 'lucide-react';
import { apiRequest } from '../../api/client';
import type { Container, ETP, ListResponse, Route } from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import { Badge, Button, Field, Input, Panel, Select } from '../../components/ui';
import { KvMapEditor, NumberInput } from '../plugins/editors';
import { ArtifactsTab } from './ArtifactsTab';
import { ContainersTab } from './ContainersTab';
import { DeployTab } from './DeployTab';
import {
  CONTAINER_MEMORY_PRESETS,
  DEFAULT_CONTAINER_LIMITS,
  HTTP_METHODS,
  formatBytes,
  formatLatencyUs,
  type ArtifactMetaItem,
  type ContainerLimits,
  type SimulateResult,
} from './types';

type ActiveTab = 'containers' | 'deploy' | 'artifacts' | 'simulator';

export function ContainersPage() {
  const { can } = useAuth();
  const canWrite = can('containers:write');
  const [searchParams, setSearchParams] = useSearchParams();

  const initialTab = (() => {
    const t = searchParams.get('tab');
    if (t === 'deploy' || t === 'artifacts' || t === 'simulator' || t === 'containers') return t;
    return 'containers';
  })();
  const [activeTab, setActiveTab] = useState<ActiveTab>(initialTab);

  const [containers, setContainers] = useState<Container[]>([]);
  const [artifacts, setArtifacts] = useState<ArtifactMetaItem[]>([]);
  const [routes, setRoutes] = useState<Route[]>([]);
  const [etps, setEtps] = useState<ETP[]>([]);
  const [loading, setLoading] = useState(true);
  const [prefillArtifactSha, setPrefillArtifactSha] = useState<string | undefined>(undefined);

  // Simulator state
  const [simSha, setSimSha] = useState<string>(searchParams.get('artifact') ?? '');
  const [localWasmName, setLocalWasmName] = useState('');
  const [localWasmBase64, setLocalWasmBase64] = useState('');
  const [limitsOpen, setLimitsOpen] = useState(false);
  const [limits, setLimits] = useState<ContainerLimits>({ ...DEFAULT_CONTAINER_LIMITS });
  const [failMode, setFailMode] = useState('fail_closed');
  const [envVars, setEnvVars] = useState<Record<string, string>>({});

  const [simMethod, setSimMethod] = useState('GET');
  const [simPath, setSimPath] = useState('/api/v1/demo');
  const [simQuery, setSimQuery] = useState('');
  const [simClientIp, setSimClientIp] = useState('10.0.0.42');
  const [simHeadersJson, setSimHeadersJson] = useState('{"Host": "api.velda.io"}');
  const [simBody, setSimBody] = useState('');
  const [simulating, setSimulating] = useState(false);
  const [simResult, setSimResult] = useState<SimulateResult | null>(null);
  const [simError, setSimError] = useState<string | null>(null);

  const switchTab = (tab: ActiveTab, artifact?: string) => {
    setActiveTab(tab);
    const next: Record<string, string> = { tab };
    if (artifact) next.artifact = artifact;
    setSearchParams(next, { replace: true });
  };

  const fetchAll = useCallback(async () => {
    setLoading(true);
    try {
      const [ctrRes, artRes, rtRes, etpRes] = await Promise.all([
        apiRequest<ListResponse<Container>>('/api/v1/containers').catch(() => ({
          items: [] as Container[],
          total: 0,
        })),
        apiRequest<{ items: ArtifactMetaItem[] }>('/api/v1/containers/artifacts').catch(() => ({
          items: [] as ArtifactMetaItem[],
        })),
        apiRequest<ListResponse<Route>>('/api/v1/routes?limit=500').catch(() => ({
          items: [] as Route[],
          total: 0,
        })),
        apiRequest<ListResponse<ETP>>('/api/v1/etps?limit=200').catch(() => ({
          items: [] as ETP[],
          total: 0,
        })),
      ]);
      const items = artRes.items ?? [];
      setContainers(ctrRes.items ?? []);
      setArtifacts(items);
      setRoutes(rtRes.items ?? []);
      setEtps(etpRes.items ?? []);
      setSimSha((cur) => cur || items[0]?.sha256 || '');
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void fetchAll();
  }, [fetchAll]);

  const containersByArtifact = useMemo(() => {
    const map = new Map<string, string[]>();
    for (const c of containers) {
      const sha = c.artifact_sha256.toLowerCase();
      const list = map.get(sha) ?? [];
      list.push(c.id);
      map.set(sha, list);
    }
    return map;
  }, [containers]);

  const openSimulator = (sha: string) => {
    setSimSha(sha);
    setLocalWasmBase64('');
    setLocalWasmName('');
    setSimResult(null);
    setSimError(null);
    switchTab('simulator', sha);
  };

  const openDeployWithSha = (sha: string) => {
    setPrefillArtifactSha(sha);
    switchTab('deploy', sha);
  };

  const handleLocalWasmPick = (e: ChangeEvent<HTMLInputElement>) => {
    const f = e.target.files?.[0];
    if (!f) return;
    setLocalWasmName(f.name);
    setSimSha('');
    const reader = new FileReader();
    reader.onload = () => {
      const bytes = new Uint8Array(reader.result as ArrayBuffer);
      let bin = '';
      for (let i = 0; i < bytes.length; i++) bin += String.fromCharCode(bytes[i]);
      setLocalWasmBase64(btoa(bin));
    };
    reader.readAsArrayBuffer(f);
  };

  const handleSimulate = async () => {
    if (!simSha && !localWasmBase64) return;
    setSimulating(true);
    setSimError(null);
    setSimResult(null);
    try {
      let hdrs: Record<string, string> = {};
      if (simHeadersJson.trim()) hdrs = JSON.parse(simHeadersJson) as Record<string, string>;
      const res = await apiRequest<SimulateResult>('/api/v1/containers/simulate', {
        method: 'POST',
        body: {
          artifact_sha256: localWasmBase64 ? '' : simSha,
          wasm_base64: localWasmBase64 || undefined,
          limits,
          fail_mode: failMode,
          env: envVars,
          phase: 'pre_upstream',
          bench_iterations: 200,
          request: {
            method: simMethod,
            path: simPath,
            query: simQuery,
            client_ip: simClientIp,
            headers: hdrs,
            body: simBody,
          },
        },
      });
      setSimResult(res);
    } catch (e) {
      setSimError(e instanceof Error ? e.message : 'Simulation failed');
    } finally {
      setSimulating(false);
    }
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-lg font-semibold text-[#24292E] dark:text-[#F0F2F5] flex items-center gap-2">
            <Box className="w-5 h-5 text-[var(--velda-accent)]" />
            Containers
          </h1>
          <p className="text-xs text-slate-500 dark:text-[#8E95A5] mt-0.5">
            Run isolated serverless <code className="mono">.wasm</code> workers as direct HTTP Route targets with sealed{' '}
            <code className="mono">ctx.env</code> and per-core Arena memory isolation.
          </p>
        </div>
        <div className="flex items-center gap-2">
          <Button size="sm" variant="ghost" onClick={() => void fetchAll()} disabled={loading}>
            <RefreshCw className={`w-3.5 h-3.5 ${loading ? 'animate-spin' : ''}`} />
            Refresh
          </Button>
        </div>
      </div>

      <div className="flex items-center gap-1 border-b border-[#DCE1E7] dark:border-[#2C3235]">
        <button
          type="button"
          onClick={() => switchTab('containers')}
          className={`inline-flex items-center gap-1.5 px-3.5 py-2 text-xs font-medium border-b-2 -mb-px transition-colors ${
            activeTab === 'containers'
              ? 'border-[var(--velda-accent)] text-[#24292E] dark:text-[#F0F2F5]'
              : 'border-transparent text-slate-500 dark:text-[#8E95A5] hover:text-[#24292E] dark:hover:text-[#F0F2F5]'
          }`}
        >
          <Box className="w-3.5 h-3.5" />
          Containers
          <Badge tone="neutral" className="ml-0.5">
            {containers.length}
          </Badge>
        </button>
        <button
          type="button"
          onClick={() => switchTab('deploy')}
          className={`inline-flex items-center gap-1.5 px-3.5 py-2 text-xs font-medium border-b-2 -mb-px transition-colors ${
            activeTab === 'deploy'
              ? 'border-[var(--velda-accent)] text-[#24292E] dark:text-[#F0F2F5]'
              : 'border-transparent text-slate-500 dark:text-[#8E95A5] hover:text-[#24292E] dark:hover:text-[#F0F2F5]'
          }`}
        >
          <Rocket className="w-3.5 h-3.5" />
          Deploy
        </button>
        <button
          type="button"
          onClick={() => switchTab('artifacts')}
          className={`inline-flex items-center gap-1.5 px-3.5 py-2 text-xs font-medium border-b-2 -mb-px transition-colors ${
            activeTab === 'artifacts'
              ? 'border-[var(--velda-accent)] text-[#24292E] dark:text-[#F0F2F5]'
              : 'border-transparent text-slate-500 dark:text-[#8E95A5] hover:text-[#24292E] dark:hover:text-[#F0F2F5]'
          }`}
        >
          <Package className="w-3.5 h-3.5" />
          Artifacts
          <Badge tone="neutral" className="ml-0.5">
            {artifacts.length}
          </Badge>
        </button>
        <button
          type="button"
          onClick={() => switchTab('simulator', simSha || undefined)}
          className={`inline-flex items-center gap-1.5 px-3.5 py-2 text-xs font-medium border-b-2 -mb-px transition-colors ${
            activeTab === 'simulator'
              ? 'border-[var(--velda-accent)] text-[#24292E] dark:text-[#F0F2F5]'
              : 'border-transparent text-slate-500 dark:text-[#8E95A5] hover:text-[#24292E] dark:hover:text-[#F0F2F5]'
          }`}
        >
          <Play className="w-3.5 h-3.5" />
          Simulator
        </button>
      </div>

      {activeTab === 'containers' && (
        <ContainersTab
          canWrite={canWrite}
          containers={containers}
          artifacts={artifacts}
          routes={routes}
          etps={etps}
          onChanged={() => void fetchAll()}
          onSimulateArtifact={openSimulator}
          onGoToDeploy={() => switchTab('deploy')}
          onGoToArtifacts={() => switchTab('artifacts')}
        />
      )}

      {activeTab === 'deploy' && (
        <DeployTab
          canWrite={canWrite}
          containers={containers}
          artifacts={artifacts}
          etps={etps}
          prefillArtifactSha={prefillArtifactSha}
          onClearPrefill={() => setPrefillArtifactSha(undefined)}
          onDeployed={() => {
            void fetchAll();
            switchTab('containers');
          }}
          onSimulateArtifact={openSimulator}
          onGoToArtifacts={() => switchTab('artifacts')}
        />
      )}

      {activeTab === 'artifacts' && (
        <ArtifactsTab
          canWrite={canWrite}
          artifacts={artifacts}
          containersByArtifact={containersByArtifact}
          onArtifactStored={(sha) => {
            setSimSha(sha);
            void fetchAll();
          }}
          onArtifactDeleted={(sha) => {
            setArtifacts((prev) => prev.filter((a) => a.sha256 !== sha));
            if (simSha === sha) setSimSha('');
          }}
          onSimulateArtifact={openSimulator}
          onDeployArtifact={openDeployWithSha}
        />
      )}

      {activeTab === 'simulator' && (
        <div className="grid grid-cols-1 xl:grid-cols-12 gap-4">
          <div className="xl:col-span-7 space-y-4">
            <Panel
              title="Target .wasm Artifact"
              subtitle="Simulate a stored artifact or test a local .wasm file directly inside Velda's isolated ArenaRegion runtime."
            >
              <div className="space-y-3">
                <Field label="Stored Artifact">
                  <Select
                    value={simSha}
                    onChange={(e) => {
                      setSimSha(e.target.value);
                      setLocalWasmBase64('');
                      setLocalWasmName('');
                    }}
                  >
                    <option value="">Select a stored artifact…</option>
                    {artifacts.map((a) => (
                      <option key={a.sha256} value={a.sha256}>
                        {a.sha256.slice(0, 12)}… · {a.meta?.provenance?.filename || a.language} (
                        {formatBytes(a.compressed_size_bytes)})
                      </option>
                    ))}
                  </Select>
                </Field>

                <Field label="Or Test Local .wasm File (without storing)">
                  <input
                    type="file"
                    accept=".wasm,application/wasm"
                    onChange={handleLocalWasmPick}
                    className="block w-full text-xs text-slate-600 dark:text-[#C7CDD6] file:mr-3 file:py-1 file:px-2.5 file:rounded file:border file:border-[#DCE1E7] dark:file:border-[#2C3235] file:text-xs file:bg-slate-50 dark:file:bg-[#1C1F23]"
                  />
                  {localWasmName && (
                    <p className="mt-1 text-[11px] mono text-emerald-600 dark:text-emerald-400">
                      Testing local file: {localWasmName}
                    </p>
                  )}
                </Field>

                <Field label="Environment Variables (ctx.env)">
                  <KvMapEditor
                    value={envVars}
                    onChange={setEnvVars}
                    keyPlaceholder="APP_ENV"
                    valPlaceholder="production"
                  />
                </Field>

                <div className="pt-1 border-t border-[#DCE1E7] dark:border-[#2C3235]">
                  <button
                    type="button"
                    onClick={() => setLimitsOpen((o) => !o)}
                    className="inline-flex items-center gap-1.5 text-xs font-medium text-slate-600 dark:text-[#C7CDD6] hover:text-[#24292E] dark:hover:text-[#F0F2F5]"
                  >
                    {limitsOpen ? <ChevronDown className="w-3.5 h-3.5" /> : <ChevronRight className="w-3.5 h-3.5" />}
                    Arena Limits & Trap Policy
                  </button>
                  {limitsOpen && (
                    <div className="grid grid-cols-1 md:grid-cols-3 gap-2.5 mt-3">
                      <Field label="Memory Limit">
                        <Select
                          value={String(limits.max_memory_bytes)}
                          onChange={(e) =>
                            setLimits((l) => ({ ...l, max_memory_bytes: Number(e.target.value) || 4194304 }))
                          }
                        >
                          {CONTAINER_MEMORY_PRESETS.map((p) => (
                            <option key={p.bytes} value={String(p.bytes)}>
                              {p.label}
                            </option>
                          ))}
                        </Select>
                      </Field>
                      <Field label="Max Log (B)">
                        <NumberInput
                          value={limits.max_log_bytes}
                          onChange={(v) => setLimits((l) => ({ ...l, max_log_bytes: v ?? 4096 }))}
                          min={0}
                          max={65536}
                          step={4096}
                        />
                      </Field>
                      <Field label="Trap Fail Mode">
                        <Select value={failMode} onChange={(e) => setFailMode(e.target.value)}>
                          <option value="fail_closed">fail_closed</option>
                          <option value="fail_open">fail_open</option>
                        </Select>
                      </Field>
                    </div>
                  )}
                </div>
              </div>
            </Panel>

            {simError && (
              <div className="rounded-md border border-rose-500/40 bg-rose-500/10 p-3 text-xs text-rose-700 dark:text-rose-300">
                {simError}
              </div>
            )}

            {simResult && (
              <Panel
                title="Execution Result"
                actions={
                  <div className="flex items-center gap-1.5">
                    {simResult.ok ? (
                      <Badge tone="emerald">
                        <CheckCircle2 className="w-3 h-3 mr-1 inline" />
                        {simResult.action}
                      </Badge>
                    ) : (
                      <Badge tone="rose">
                        <XCircle className="w-3 h-3 mr-1 inline" />
                        {simResult.trapped || 'error'}
                      </Badge>
                    )}
                    {simResult.backend && <Badge tone="blue">{simResult.backend}</Badge>}
                  </div>
                }
              >
                <div className="space-y-3 text-xs">
                  {simResult.error && (
                    <div className="rounded border border-rose-500/30 bg-rose-500/10 p-2.5 mono text-rose-700 dark:text-rose-300">
                      {simResult.error}
                    </div>
                  )}

                  <div className="grid grid-cols-2 md:grid-cols-4 gap-2">
                    <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] p-2">
                      <div className="text-[10px] text-slate-500">Fuel</div>
                      <div className="mono font-medium">
                        {simResult.fuel_used.toLocaleString()} / {simResult.fuel_limit.toLocaleString()}
                      </div>
                    </div>
                    <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] p-2">
                      <div className="text-[10px] text-slate-500">Host Calls</div>
                      <div className="mono font-medium">{simResult.host_calls}</div>
                    </div>
                    <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] p-2">
                      <div className="text-[10px] text-slate-500">Dirty Pages / Mem</div>
                      <div className="mono font-medium">
                        {simResult.dirty_pages}p / {formatBytes(simResult.memory_bytes)}
                      </div>
                    </div>
                    <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] p-2">
                      <div className="text-[10px] text-slate-500">p50 / p99 Latency</div>
                      <div className="mono font-medium">
                        {simResult.latency
                          ? `${formatLatencyUs(simResult.latency.p50_us)} / ${formatLatencyUs(simResult.latency.p99_us)}`
                          : '—'}
                      </div>
                    </div>
                  </div>

                  {simResult.response_status && (
                    <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] p-2.5 space-y-1">
                      <div className="font-medium">HTTP Response (Status {simResult.response_status})</div>
                      <pre className="mono text-[11px] whitespace-pre-wrap text-slate-600 dark:text-[#C7CDD6]">
                        {simResult.response_body || '(empty body)'}
                      </pre>
                    </div>
                  )}

                  {simResult.logs && simResult.logs.length > 0 && (
                    <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-950 text-slate-100 p-2.5 mono text-[11px] space-y-0.5">
                      <div className="text-slate-400 text-[10px] uppercase mb-1">
                        Container Logs ({simResult.log_bytes ?? 0} B)
                      </div>
                      {simResult.logs.map((line, i) => (
                        <div key={i}>{line}</div>
                      ))}
                    </div>
                  )}
                </div>
              </Panel>
            )}
          </div>

          <div className="xl:col-span-5">
            <Panel title="Simulated HTTP Request">
              <div className="space-y-3">
                <div className="grid grid-cols-3 gap-2.5">
                  <Field label="HTTP Method">
                    <Select value={simMethod} onChange={(e) => setSimMethod(e.target.value)}>
                      {HTTP_METHODS.map((m) => (
                        <option key={m} value={m}>
                          {m}
                        </option>
                      ))}
                    </Select>
                  </Field>
                  <div className="col-span-2">
                    <Field label="Path">
                      <Input value={simPath} onChange={(e) => setSimPath(e.target.value)} className="mono text-xs" />
                    </Field>
                  </div>
                </div>

                <div className="grid grid-cols-2 gap-2.5">
                  <Field label="Query">
                    <Input
                      value={simQuery}
                      onChange={(e) => setSimQuery(e.target.value)}
                      placeholder="a=1&b=2"
                      className="mono text-xs"
                    />
                  </Field>
                  <Field label="Client IP">
                    <Input
                      value={simClientIp}
                      onChange={(e) => setSimClientIp(e.target.value)}
                      className="mono text-xs"
                    />
                  </Field>
                </div>

                <Field label="Request Headers (JSON)">
                  <textarea
                    rows={3}
                    value={simHeadersJson}
                    onChange={(e) => setSimHeadersJson(e.target.value)}
                    className="w-full rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#141619] px-2.5 py-1.5 mono text-xs text-[#24292E] dark:text-[#F0F2F5]"
                  />
                </Field>

                <Field label="Request Body">
                  <textarea
                    rows={3}
                    value={simBody}
                    onChange={(e) => setSimBody(e.target.value)}
                    className="w-full rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#141619] px-2.5 py-1.5 mono text-xs text-[#24292E] dark:text-[#F0F2F5]"
                  />
                </Field>

                <Button
                  variant="primary"
                  className="w-full"
                  disabled={simulating || (!simSha && !localWasmBase64)}
                  onClick={() => void handleSimulate()}
                >
                  <Activity className="w-3.5 h-3.5" />
                  {simulating ? 'Simulating…' : 'Run Simulation (200 iterations)'}
                </Button>
              </div>
            </Panel>
          </div>
        </div>
      )}
    </div>
  );
}
