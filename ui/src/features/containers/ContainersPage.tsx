import { useCallback, useEffect, useMemo, useState, type ChangeEvent } from 'react';
import { Link, useNavigate, useSearchParams } from 'react-router-dom';
import {
  Activity,
  Box,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Copy,
  ExternalLink,
  GitBranch,
  Package,
  Play,
  Plus,
  RefreshCw,
  Trash2,
  Upload,
  XCircle,
} from 'lucide-react';
import { apiRequest } from '../../api/client';
import { useAuth } from '../../auth/AuthContext';
import { Badge, Button, ConfirmDialog, Field, Input, Panel, Select } from '../../components/ui';
import { KvMapEditor, NumberInput } from '../plugins/editors';
import { DeployTab } from './DeployTab';
import {
  BODY_CONTRACTS,
  DEFAULT_CONTAINER_LIMITS,
  HEADER_CONTRACTS,
  HTTP_METHODS,
  formatBytes,
  formatLatencyUs,
  type ArtifactMetaItem,
  type ContainerLimits,
  type SimulateResult,
} from './types';

interface PluginSummary {
  id: string;
  kind: string;
  config?: { artifact_sha256?: string };
}

type ActiveTab = 'deploy' | 'artifacts' | 'simulator';

function sourceBadge(src?: string) {
  switch (src) {
    case 'ci_push':
      return <Badge tone="blue">CI Push</Badge>;
    case 'github_release':
      return <Badge tone="purple">GitHub Release</Badge>;
    default:
      return <Badge tone="neutral">Upload</Badge>;
  }
}

export function ContainersPage() {
  const { can } = useAuth();
  const canWrite = can('containers:write');
  const navigate = useNavigate();
  const [searchParams, setSearchParams] = useSearchParams();

  const initialTab = (() => {
    const t = searchParams.get('tab');
    if (t === 'artifacts' || t === 'simulator') return t;
    return 'deploy';
  })();
  const [activeTab, setActiveTab] = useState<ActiveTab>(initialTab);

  const [artifacts, setArtifacts] = useState<ArtifactMetaItem[]>([]);
  const [plugins, setPlugins] = useState<PluginSummary[]>([]);
  const [loading, setLoading] = useState(true);
  const [copiedSha, setCopiedSha] = useState<string | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<ArtifactMetaItem | null>(null);

  // Simulator state
  const [simSha, setSimSha] = useState<string>(searchParams.get('artifact') ?? '');
  const [localWasmName, setLocalWasmName] = useState('');
  const [localWasmBase64, setLocalWasmBase64] = useState('');
  const [simHeaderContract, setSimHeaderContract] = useState('');
  const [simBodyContract, setSimBodyContract] = useState('');
  const [limitsOpen, setLimitsOpen] = useState(false);
  const [limits, setLimits] = useState<ContainerLimits>({ ...DEFAULT_CONTAINER_LIMITS });
  const [failMode, setFailMode] = useState('fail_closed');
  const [envVars, setEnvVars] = useState<Record<string, string>>({});

  const [simPhase, setSimPhase] = useState('pre_upstream');
  const [simMethod, setSimMethod] = useState('GET');
  const [simPath, setSimPath] = useState('/api/v1/demo');
  const [simQuery, setSimQuery] = useState('');
  const [simClientIp, setSimClientIp] = useState('10.0.0.42');
  const [simHeadersJson, setSimHeadersJson] = useState('{"Host": "api.velda.io"}');
  const [simBody, setSimBody] = useState('');
  const [simRespStatus, setSimRespStatus] = useState(200);
  const [simRespHeadersJson, setSimRespHeadersJson] = useState('{"Content-Type": "application/json"}');
  const [simRespBody, setSimRespBody] = useState('{"ok":true}');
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
      const [artRes, plgRes] = await Promise.all([
        apiRequest<{ items: ArtifactMetaItem[] }>('/api/v1/containers/artifacts').catch(() => ({
          items: [] as ArtifactMetaItem[],
        })),
        apiRequest<{ items: PluginSummary[] }>('/api/v1/plugins').catch(() => ({
          items: [] as PluginSummary[],
        })),
      ]);
      const items = artRes.items ?? [];
      setArtifacts(items);
      setPlugins(plgRes.items ?? []);
      setSimSha((cur) => cur || items[0]?.sha256 || '');
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void fetchAll();
  }, [fetchAll]);

  const pluginsByArtifact = useMemo(() => {
    const map = new Map<string, string[]>();
    for (const p of plugins) {
      if (p.kind !== 'custom_container') continue;
      const sha = p.config?.artifact_sha256?.toLowerCase();
      if (!sha) continue;
      const list = map.get(sha) ?? [];
      list.push(p.id);
      map.set(sha, list);
    }
    return map;
  }, [plugins]);

  const handleCopy = (sha: string) => {
    void navigator.clipboard.writeText(sha);
    setCopiedSha(sha);
    setTimeout(() => setCopiedSha(null), 1500);
  };

  const openSimulator = (sha: string) => {
    setSimSha(sha);
    setLocalWasmBase64('');
    setLocalWasmName('');
    setSimResult(null);
    setSimError(null);
    switchTab('simulator', sha);
  };

  const bindToPlugin = (sha: string) => {
    navigate(`/plugins/new/custom_container?artifact=${encodeURIComponent(sha)}`);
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
      let respHdrs: Record<string, string> = {};
      if (simPhase === 'post_response' && simRespHeadersJson.trim()) {
        respHdrs = JSON.parse(simRespHeadersJson) as Record<string, string>;
      }
      const contract =
        localWasmBase64 && (simHeaderContract || simBodyContract)
          ? { header: simHeaderContract || 'none', body: simBodyContract || 'none' }
          : undefined;
      const res = await apiRequest<SimulateResult>('/api/v1/containers/simulate', {
        method: 'POST',
        body: {
          artifact_sha256: localWasmBase64 ? '' : simSha,
          wasm_base64: localWasmBase64 || undefined,
          contract,
          limits,
          fail_mode: failMode,
          env: envVars,
          phase: simPhase,
          bench_iterations: 200,
          request: {
            method: simMethod,
            path: simPath,
            query: simQuery,
            client_ip: simClientIp,
            headers: hdrs,
            body: simBody,
          },
          response:
            simPhase === 'post_response'
              ? { status: simRespStatus, headers: respHdrs, body: simRespBody }
              : undefined,
        },
      });
      setSimResult(res);
    } catch (e) {
      setSimError(e instanceof Error ? e.message : 'Simulation failed');
    } finally {
      setSimulating(false);
    }
  };

  const handleDeleteArtifact = async () => {
    if (!deleteTarget) return;
    try {
      await apiRequest(`/api/v1/containers/artifacts/${encodeURIComponent(deleteTarget.sha256)}`, {
        method: 'DELETE',
      });
      setArtifacts((prev) => prev.filter((a) => a.sha256 !== deleteTarget.sha256));
      if (simSha === deleteTarget.sha256) setSimSha('');
    } finally {
      setDeleteTarget(null);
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
            Upload CI-built <code className="mono">.wasm</code> artifacts, pull from GitHub Releases, simulate with
            sandboxed <code className="mono">ctx.env</code>, and bind to <code className="mono">custom_container</code>{' '}
            plugins.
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
          onClick={() => switchTab('deploy')}
          className={`inline-flex items-center gap-1.5 px-3.5 py-2 text-xs font-medium border-b-2 -mb-px transition-colors ${
            activeTab === 'deploy'
              ? 'border-[var(--velda-accent)] text-[#24292E] dark:text-[#F0F2F5]'
              : 'border-transparent text-slate-500 dark:text-[#8E95A5] hover:text-[#24292E] dark:hover:text-[#F0F2F5]'
          }`}
        >
          <Upload className="w-3.5 h-3.5" />
          Deploy & CI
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

      {activeTab === 'deploy' && (
        <DeployTab
          canWrite={canWrite}
          onArtifactStored={(sha) => {
            setSimSha(sha);
            void fetchAll();
          }}
          onSimulateArtifact={openSimulator}
          onBindPlugin={bindToPlugin}
        />
      )}

      {activeTab === 'artifacts' && (
        <Panel
          title="Immutable Container Artifact Registry"
          subtitle="Artifacts are content-addressed by SHA-256, stored zstd-compressed, and compiled to native CPU machine code on velda-edge."
          actions={
            <Button size="sm" variant="primary" onClick={() => switchTab('deploy')}>
              <Upload className="w-3.5 h-3.5" /> Upload / Import .wasm
            </Button>
          }
        >
          {artifacts.length === 0 ? (
            <div className="py-10 text-center space-y-2">
              <Package className="w-8 h-8 text-slate-400 mx-auto" />
              <p className="text-sm font-medium text-[#24292E] dark:text-[#F0F2F5]">No container artifacts yet</p>
              <p className="text-xs text-slate-500 dark:text-[#8E95A5]">
                Upload a pre-built <code className="mono">.wasm</code> file, pull from a GitHub Release, or push from
                your CI workflow.
              </p>
            </div>
          ) : (
            <div className="overflow-x-auto">
              <table className="w-full text-xs">
                <thead>
                  <tr className="border-b border-[#DCE1E7] dark:border-[#2C3235] text-left text-[11px] uppercase tracking-wider text-slate-500 dark:text-[#8E95A5]">
                    <th className="py-2 pr-3">Artifact SHA-256</th>
                    <th className="py-2 pr-3">Origin / CI</th>
                    <th className="py-2 pr-3">Contract</th>
                    <th className="py-2 pr-3">Size</th>
                    <th className="py-2 pr-3">Bound Plugins</th>
                    <th className="py-2 pr-3">Created</th>
                    <th className="py-2 text-right">Actions</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-[#DCE1E7] dark:divide-[#2C3235]">
                  {artifacts.map((a) => {
                    const bound = pluginsByArtifact.get(a.sha256.toLowerCase()) ?? [];
                    const prov = a.meta?.provenance;
                    return (
                      <tr key={a.sha256} className="hover:bg-slate-50/70 dark:hover:bg-[#1C1F23]/60">
                        <td className="py-2.5 pr-3">
                          <div className="flex items-center gap-1.5">
                            <code className="mono font-medium text-[#24292E] dark:text-[#F0F2F5]">
                              {a.sha256.slice(0, 14)}…
                            </code>
                            <button
                              type="button"
                              onClick={() => handleCopy(a.sha256)}
                              className="text-slate-400 hover:text-[var(--velda-accent)]"
                              title="Copy full SHA-256"
                            >
                              <Copy className="w-3 h-3" />
                            </button>
                            {copiedSha === a.sha256 && (
                              <span className="text-[10px] text-emerald-500">copied</span>
                            )}
                          </div>
                          {prov?.filename && (
                            <div className="text-[11px] mono text-slate-500 dark:text-[#8E95A5] mt-0.5">
                              {prov.filename} · {a.language}
                            </div>
                          )}
                        </td>
                        <td className="py-2.5 pr-3">
                          <div className="flex flex-wrap items-center gap-1.5">
                            {sourceBadge(prov?.source)}
                            {prov?.git_repo && (
                              <span className="inline-flex items-center gap-1 mono text-[11px] text-slate-600 dark:text-[#C7CDD6]">
                                <GitBranch className="w-3 h-3" />
                                {prov.git_repo}
                                {prov.git_ref ? `@${prov.git_ref}` : ''}
                              </span>
                            )}
                            {prov?.ci_run_url && (
                              <a
                                href={prov.ci_run_url}
                                target="_blank"
                                rel="noreferrer"
                                className="text-[var(--velda-accent)] hover:underline inline-flex items-center gap-0.5"
                              >
                                <ExternalLink className="w-3 h-3" />
                              </a>
                            )}
                          </div>
                          {prov?.git_commit && (
                            <div className="mono text-[10px] text-slate-500 dark:text-[#8E95A5] mt-0.5">
                              commit {prov.git_commit.slice(0, 10)}
                            </div>
                          )}
                        </td>
                        <td className="py-2.5 pr-3">
                          <div className="flex flex-wrap gap-1">
                            <Badge tone="neutral" className="mono">
                              hdr:{a.meta?.header_mode ?? 'none'}
                              {a.meta?.header_max_bytes ? `(${a.meta.header_max_bytes}B)` : ''}
                            </Badge>
                            <Badge tone="purple" className="mono">
                              body:{a.meta?.body_mode ?? 'none'}
                              {a.meta?.body_max_bytes ? `(${a.meta.body_max_bytes}B)` : ''}
                            </Badge>
                          </div>
                        </td>
                        <td className="py-2.5 pr-3 mono text-[11px] text-slate-600 dark:text-[#C7CDD6]">
                          <div>{formatBytes(a.compressed_size_bytes)} zstd</div>
                          <div className="text-slate-400">{formatBytes(a.raw_size_bytes)} raw</div>
                        </td>
                        <td className="py-2.5 pr-3">
                          {bound.length === 0 ? (
                            <span className="text-slate-400">—</span>
                          ) : (
                            <div className="flex flex-wrap gap-1">
                              {bound.map((pid) => (
                                <Link
                                  key={pid}
                                  to={`/plugins/${encodeURIComponent(pid)}`}
                                  className="mono text-[11px] text-[var(--velda-accent)] hover:underline"
                                >
                                  {pid}
                                </Link>
                              ))}
                            </div>
                          )}
                        </td>
                        <td className="py-2.5 pr-3 text-[11px] text-slate-500 dark:text-[#8E95A5]">
                          <div>{a.created_by || 'system'}</div>
                          <div>{new Date(a.created_at).toLocaleString()}</div>
                        </td>
                        <td className="py-2.5 text-right">
                          <div className="inline-flex items-center gap-1">
                            <Button size="sm" variant="ghost" onClick={() => openSimulator(a.sha256)} title="Simulate">
                              <Play className="w-3.5 h-3.5" />
                            </Button>
                            <Button
                              size="sm"
                              variant="secondary"
                              onClick={() => bindToPlugin(a.sha256)}
                              title="Create a custom_container plugin bound to this artifact"
                            >
                              <Plus className="w-3.5 h-3.5" /> Bind
                            </Button>
                            {canWrite && (
                              <Button
                                size="sm"
                                variant="ghost"
                                disabled={bound.length > 0}
                                title={
                                  bound.length > 0 ? 'Unbind from plugins before deleting' : 'Delete artifact'
                                }
                                onClick={() => setDeleteTarget(a)}
                              >
                                <Trash2 className="w-3.5 h-3.5 text-rose-500" />
                              </Button>
                            )}
                          </div>
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}
        </Panel>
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
                        {a.sha256.slice(0, 12)}… · {a.meta?.provenance?.filename || a.language} · hdr:
                        {a.meta?.header_mode}/body:{a.meta?.body_mode}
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

                {localWasmBase64 && (
                  <div className="grid grid-cols-2 gap-2.5">
                    <Field label="Header Contract (if not embedded)">
                      <Select value={simHeaderContract} onChange={(e) => setSimHeaderContract(e.target.value)}>
                        {HEADER_CONTRACTS.map((o) => (
                          <option key={o.value} value={o.value}>
                            {o.label}
                          </option>
                        ))}
                      </Select>
                    </Field>
                    <Field label="Body Contract (if not embedded)">
                      <Select value={simBodyContract} onChange={(e) => setSimBodyContract(e.target.value)}>
                        {BODY_CONTRACTS.map((o) => (
                          <option key={o.value} value={o.value}>
                            {o.label}
                          </option>
                        ))}
                      </Select>
                    </Field>
                  </div>
                )}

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
                    <div className="grid grid-cols-2 md:grid-cols-3 gap-2.5 mt-3">
                      <Field label="Max RODATA (B)">
                        <NumberInput
                          value={limits.max_rodata_bytes}
                          onChange={(v) => setLimits((l) => ({ ...l, max_rodata_bytes: v ?? 262144 }))}
                          min={4096}
                          max={4194304}
                          step={4096}
                        />
                      </Field>
                      <Field label="Max Stack (B)">
                        <NumberInput
                          value={limits.max_stack_bytes}
                          onChange={(v) => setLimits((l) => ({ ...l, max_stack_bytes: v ?? 65536 }))}
                          min={4096}
                          max={1048576}
                          step={4096}
                        />
                      </Field>
                      <Field label="Max Heap (B)">
                        <NumberInput
                          value={limits.max_heap_bytes}
                          onChange={(v) => setLimits((l) => ({ ...l, max_heap_bytes: v ?? 1048576 }))}
                          min={4096}
                          max={16777216}
                          step={4096}
                        />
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
                      <Field label="Max Fuel">
                        <NumberInput
                          value={limits.max_fuel}
                          onChange={(v) => setLimits((l) => ({ ...l, max_fuel: v ?? 100000 }))}
                          min={1000}
                          max={50000000}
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
                      <div className="font-medium">Short-Circuit Response (HTTP {simResult.response_status})</div>
                      <pre className="mono text-[11px] whitespace-pre-wrap text-slate-600 dark:text-[#C7CDD6]">
                        {simResult.response_body || '(empty body)'}
                      </pre>
                    </div>
                  )}

                  {simResult.header_diff &&
                    (Object.keys(simResult.header_diff.added).length > 0 ||
                      Object.keys(simResult.header_diff.modified).length > 0 ||
                      simResult.header_diff.removed.length > 0) && (
                      <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] p-2.5 space-y-1 mono text-[11px]">
                        <div className="font-sans font-medium text-xs mb-1">Header Mutations</div>
                        {Object.entries(simResult.header_diff.added).map(([k, v]) => (
                          <div key={`+${k}`} className="text-emerald-600 dark:text-emerald-400">
                            + {k}: {v}
                          </div>
                        ))}
                        {Object.entries(simResult.header_diff.modified).map(([k, [oldV, newV]]) => (
                          <div key={`~${k}`} className="text-amber-600 dark:text-amber-400">
                            ~ {k}: {oldV} → {newV}
                          </div>
                        ))}
                        {simResult.header_diff.removed.map((k) => (
                          <div key={`-${k}`} className="text-rose-600 dark:text-rose-400">
                            - {k}
                          </div>
                        ))}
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
                <div className="grid grid-cols-2 gap-2.5">
                  <Field label="Phase">
                    <Select value={simPhase} onChange={(e) => setSimPhase(e.target.value)}>
                      <option value="pre_route">pre_route</option>
                      <option value="pre_upstream">pre_upstream</option>
                      <option value="post_response">post_response</option>
                    </Select>
                  </Field>
                  <Field label="HTTP Method">
                    <Select value={simMethod} onChange={(e) => setSimMethod(e.target.value)}>
                      {HTTP_METHODS.map((m) => (
                        <option key={m} value={m}>
                          {m}
                        </option>
                      ))}
                    </Select>
                  </Field>
                </div>

                <div className="grid grid-cols-3 gap-2.5">
                  <div className="col-span-2">
                    <Field label="Path">
                      <Input value={simPath} onChange={(e) => setSimPath(e.target.value)} className="mono text-xs" />
                    </Field>
                  </div>
                  <Field label="Query">
                    <Input
                      value={simQuery}
                      onChange={(e) => setSimQuery(e.target.value)}
                      placeholder="a=1&b=2"
                      className="mono text-xs"
                    />
                  </Field>
                </div>

                <Field label="Client IP">
                  <Input
                    value={simClientIp}
                    onChange={(e) => setSimClientIp(e.target.value)}
                    className="mono text-xs"
                  />
                </Field>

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

                {simPhase === 'post_response' && (
                  <div className="pt-2 border-t border-[#DCE1E7] dark:border-[#2C3235] space-y-2.5">
                    <Field label="Upstream Response Status">
                      <NumberInput
                        value={simRespStatus}
                        onChange={(v) => setSimRespStatus(v ?? 200)}
                        min={100}
                        max={599}
                      />
                    </Field>
                    <Field label="Upstream Response Headers (JSON)">
                      <textarea
                        rows={2}
                        value={simRespHeadersJson}
                        onChange={(e) => setSimRespHeadersJson(e.target.value)}
                        className="w-full rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#141619] px-2.5 py-1.5 mono text-xs"
                      />
                    </Field>
                    <Field label="Upstream Response Body">
                      <textarea
                        rows={2}
                        value={simRespBody}
                        onChange={(e) => setSimRespBody(e.target.value)}
                        className="w-full rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#141619] px-2.5 py-1.5 mono text-xs"
                      />
                    </Field>
                  </div>
                )}

                <Button
                  variant="primary"
                  className="w-full"
                  disabled={(!simSha && !localWasmBase64) || simulating}
                  onClick={() => void handleSimulate()}
                >
                  <Activity className="w-3.5 h-3.5" />
                  {simulating ? 'Simulating (200 iterations)…' : 'Run Simulation'}
                </Button>
              </div>
            </Panel>
          </div>
        </div>
      )}

      <ConfirmDialog
        open={Boolean(deleteTarget)}
        title="Delete Container Artifact"
        message={
          deleteTarget
            ? `Permanently delete immutable artifact ${deleteTarget.sha256.slice(0, 16)}…?`
            : ''
        }
        confirmLabel="Delete"
        danger
        onConfirm={() => void handleDeleteArtifact()}
        onCancel={() => setDeleteTarget(null)}
      />
    </div>
  );
}
