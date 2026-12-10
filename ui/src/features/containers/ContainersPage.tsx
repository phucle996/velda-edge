import { useCallback, useEffect, useMemo, useState, type ChangeEvent } from 'react';
import { Link, useNavigate, useSearchParams } from 'react-router-dom';
import { toast } from 'sonner';
import {
  AlertTriangle,
  ArrowUpRight,
  Box,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Code2,
  Copy,
  Cpu,
  Eye,
  Flame,
  Hammer,
  Package,
  Play,
  Puzzle,
  RefreshCw,
  Rocket,
  Search,
  SlidersHorizontal,
  Trash2,
  Upload,
} from 'lucide-react';
import { apiRequest, formatRelativeTime } from '../../api/client';
import type { ListResponse, Plugin } from '../../api/types';
import { useAuth } from '../../auth/AuthContext';
import {
  Badge,
  Button,
  ConfirmDialog,
  EmptyState,
  Field,
  Input,
  Modal,
  PageHeader,
  Panel,
  Select,
  StatCard,
  TabBar,
  Table,
  sortRows,
  type SortState,
} from '../../components/ui';
import { KvMapEditor, NumberInput } from '../plugins/editors';
import { BuildsTab } from './BuildsTab';
import {
  CONTAINER_TEMPLATES,
  DEFAULT_CONTAINER_LIMITS,
  HTTP_METHODS,
  formatBytes,
  type ArtifactDetail,
  type ArtifactMetaItem,
  type BuildRecord,
  type ContainerLimits,
  type SimulateResult,
  type ToolchainInfo,
} from './types';

type ContainerTab = 'workspace' | 'builds' | 'artifacts';

export function ContainersPage() {
  const { can } = useAuth();
  const navigate = useNavigate();
  const [searchParams, setSearchParams] = useSearchParams();

  const canWrite = can('containers:write');
  const canCreatePlugin = can('plugins:write');
  const canReadPlugins = can('plugins:read');

  const rawTab = searchParams.get('tab');
  const initialTab: ContainerTab =
    rawTab === 'artifacts' ? 'artifacts' : rawTab === 'builds' ? 'builds' : 'workspace';
  const [tab, setTab] = useState<ContainerTab>(initialTab);

  const [toolchains, setToolchains] = useState<ToolchainInfo[]>([]);
  const [artifacts, setArtifacts] = useState<ArtifactMetaItem[]>([]);
  const [builds, setBuilds] = useState<BuildRecord[]>([]);
  const [plugins, setPlugins] = useState<Plugin[]>([]);
  const [loadingList, setLoadingList] = useState(false);

  const [language, setLanguage] = useState<string>('rust');
  const [source, setSource] = useState<string>(CONTAINER_TEMPLATES.webdav_propfind.source);
  const [wasmBase64, setWasmBase64] = useState<string>('');
  const [wasmFileName, setWasmFileName] = useState<string>('');
  const [activeSha, setActiveSha] = useState<string>(searchParams.get('artifact') ?? '');

  const [limitsOpen, setLimitsOpen] = useState(false);
  const [limits, setLimits] = useState<ContainerLimits>({ ...DEFAULT_CONTAINER_LIMITS });
  const [failMode, setFailMode] = useState<string>('fail_closed');
  const [params, setParams] = useState<Record<string, string>>({});
  const [envVars, setEnvVars] = useState<Record<string, string>>({});
  const [testSecrets, setTestSecrets] = useState<Record<string, string>>({});

  const [simPhase, setSimPhase] = useState<string>('pre_upstream');
  const [simMethod, setSimMethod] = useState<string>(CONTAINER_TEMPLATES.webdav_propfind.method);
  const [simPath, setSimPath] = useState<string>(CONTAINER_TEMPLATES.webdav_propfind.path);
  const [simQuery, setSimQuery] = useState<string>('');
  const [simClientIp, setSimClientIp] = useState<string>('10.0.0.42');
  const [simHeadersJson, setSimHeadersJson] = useState<string>(CONTAINER_TEMPLATES.webdav_propfind.headers);
  const [simBody, setSimBody] = useState<string>(CONTAINER_TEMPLATES.webdav_propfind.body);
  const [simRespStatus, setSimRespStatus] = useState<number>(200);

  const [running, setRunning] = useState<boolean>(false);
  const [result, setResult] = useState<SimulateResult | null>(null);

  const [artifactQuery, setArtifactQuery] = useState('');
  const [sort, setSort] = useState<SortState | null>(null);
  const [inspectTarget, setInspectTarget] = useState<ArtifactDetail | null>(null);
  const [inspectLoading, setInspectLoading] = useState(false);
  const [deleteTarget, setDeleteTarget] = useState<ArtifactMetaItem | null>(null);
  const [deleting, setDeleting] = useState(false);

  const loadData = useCallback(async () => {
    setLoadingList(true);
    try {
      const [tcRes, artRes, buildRes, plgRes] = await Promise.all([
        apiRequest<ToolchainInfo[]>('/api/v1/containers/toolchains').catch(() => [] as ToolchainInfo[]),
        apiRequest<{ items: ArtifactMetaItem[] }>('/api/v1/containers/artifacts').catch(() => ({
          items: [] as ArtifactMetaItem[],
        })),
        apiRequest<{ items: BuildRecord[] }>('/api/v1/containers/builds').catch(() => ({
          items: [] as BuildRecord[],
        })),
        canReadPlugins
          ? apiRequest<ListResponse<Plugin>>('/api/v1/plugins?limit=500').catch(() => ({
              items: [] as Plugin[],
            }))
          : Promise.resolve({ items: [] as Plugin[] }),
      ]);
      setToolchains(Array.isArray(tcRes) ? tcRes : []);
      setArtifacts(artRes.items ?? []);
      setBuilds(buildRes.items ?? []);
      setPlugins(plgRes.items ?? []);
    } finally {
      setLoadingList(false);
    }
  }, [canReadPlugins]);

  useEffect(() => {
    void loadData();
  }, [loadData]);

  const loadArtifactIntoWorkspace = useCallback(async (sha: string, switchToWorkspace = true) => {
    if (sha.length !== 64) return;
    try {
      const detail = await apiRequest<ArtifactDetail>(
        `/api/v1/containers/artifacts/${encodeURIComponent(sha)}`,
      );
      setActiveSha(detail.sha256);
      setLanguage(detail.language || 'wasm_binary');
      if (detail.source) {
        setSource(detail.source);
      } else if (detail.language === 'wasm_binary') {
        setWasmFileName(`${detail.sha256.slice(0, 12)}… (stored binary)`);
      }
      setResult(null);
      if (switchToWorkspace) {
        setTab('workspace');
        setSearchParams({ tab: 'workspace', artifact: detail.sha256 }, { replace: true });
      }
      toast.success(`Loaded artifact ${detail.sha256.slice(0, 12)}… into workspace`);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to load artifact');
    }
  }, [setSearchParams]);

  useEffect(() => {
    const paramSha = searchParams.get('artifact');
    if (paramSha && paramSha.length === 64) {
      void loadArtifactIntoWorkspace(paramSha, false);
    }
  }, [loadArtifactIntoWorkspace, searchParams]);

  const switchTab = (next: ContainerTab) => {
    setTab(next);
    const nextParams: Record<string, string> = { tab: next };
    if (next === 'workspace' && activeSha.length === 64) {
      nextParams.artifact = activeSha;
    }
    setSearchParams(nextParams, { replace: true });
  };

  const bindingsBySha = useMemo(() => {
    const map = new Map<string, Plugin[]>();
    for (const p of plugins) {
      if (p.kind !== 'custom_container') continue;
      const sha = typeof p.config?.artifact_sha256 === 'string' ? p.config.artifact_sha256.toLowerCase() : '';
      if (!sha) continue;
      const list = map.get(sha) ?? [];
      list.push(p);
      map.set(sha, list);
    }
    return map;
  }, [plugins]);

  const artifactStats = useMemo(() => {
    let rawTotal = 0;
    let zstdTotal = 0;
    let boundCount = 0;
    for (const a of artifacts) {
      rawTotal += a.raw_size_bytes || 0;
      zstdTotal += a.compressed_size_bytes || 0;
      if ((bindingsBySha.get(a.sha256)?.length ?? 0) > 0) boundCount++;
    }
    const savedPct = rawTotal > 0 ? Math.round((1 - zstdTotal / rawTotal) * 100) : 0;
    const readyToolchains = toolchains.filter((t) => t.ready).length;
    return { rawTotal, zstdTotal, savedPct, boundCount, readyToolchains };
  }, [artifacts, bindingsBySha, toolchains]);

  const filteredArtifacts = useMemo(() => {
    const q = artifactQuery.trim().toLowerCase();
    const base = q
      ? artifacts.filter((a) => {
          const boundNames = (bindingsBySha.get(a.sha256) ?? []).map((p) => p.id).join(' ');
          return (
            a.sha256.toLowerCase().includes(q) ||
            a.language.toLowerCase().includes(q) ||
            (a.created_by || '').toLowerCase().includes(q) ||
            (a.meta?.header_mode || '').toLowerCase().includes(q) ||
            (a.meta?.body_mode || '').toLowerCase().includes(q) ||
            boundNames.toLowerCase().includes(q)
          );
        })
      : artifacts;
    return sortRows(base, sort, {
      sha256: (r) => r.sha256,
      language: (r) => r.language,
      size: (r) => r.compressed_size_bytes,
      created: (r) => r.created_at,
    });
  }, [artifactQuery, artifacts, bindingsBySha, sort]);

  const applyTemplate = (key: string) => {
    const tpl = CONTAINER_TEMPLATES[key];
    if (!tpl) return;
    setLanguage(tpl.language);
    setSource(tpl.source);
    setSimMethod(tpl.method);
    setSimPath(tpl.path);
    setSimHeadersJson(tpl.headers);
    setSimBody(tpl.body);
    setActiveSha('');
    setResult(null);
  };

  const handleWasmUpload = (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (!file) return;
    setWasmFileName(file.name);
    const reader = new FileReader();
    reader.onload = () => {
      const buf = new Uint8Array(reader.result as ArrayBuffer);
      let bin = '';
      for (let i = 0; i < buf.length; i++) bin += String.fromCharCode(buf[i]);
      setWasmBase64(btoa(bin));
      setActiveSha('');
    };
    reader.readAsArrayBuffer(file);
  };

  const parseHeadersMap = (): Record<string, string> | null => {
    try {
      const parsed = JSON.parse(simHeadersJson.trim() || '{}');
      if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
        toast.error('Simulated headers must be a JSON object');
        return null;
      }
      const out: Record<string, string> = {};
      for (const [k, v] of Object.entries(parsed)) out[k] = String(v ?? '');
      return out;
    } catch (err) {
      toast.error(`Invalid headers JSON: ${err instanceof Error ? err.message : 'parse error'}`);
      return null;
    }
  };

  const runCompile = async () => {
    if (!canWrite) {
      toast.error('You need containers:write permission to compile & store artifacts');
      return;
    }
    setRunning(true);
    try {
      const res = await apiRequest<{
        ok: boolean;
        sha256?: string;
        meta?: SimulateResult['meta'];
        backend?: string;
        raw_size_bytes: number;
        compressed_size_bytes: number;
        native_code_bytes?: number;
        compile_ms: number;
        aot_compile_ms: number;
        error?: string;
      }>('/api/v1/containers/compile', {
        method: 'POST',
        body: {
          language,
          source: language === 'wasm_binary' ? '' : source,
          wasm_base64: language === 'wasm_binary' ? wasmBase64 : '',
          limits,
          store: true,
        },
      });
      if (!res.ok) {
        setResult({
          ok: false,
          error: res.error || 'Compilation failed',
          compile_ms: res.compile_ms,
          aot_compile_ms: res.aot_compile_ms,
          raw_size_bytes: 0,
          compressed_size_bytes: 0,
          action: 'compile_error',
          final_headers: {},
          final_body: '',
          fuel_used: 0,
          fuel_limit: limits.max_fuel,
          memory_bytes: 0,
          logs: [],
        });
        toast.error('Compilation failed');
        return;
      }
      if (res.sha256) {
        setActiveSha(res.sha256);
        setResult(null);
        void loadData();
        toast.success(`Compiled & stored artifact ${res.sha256.slice(0, 12)}… (${res.backend ?? 'native'})`);
      }
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Compile request failed');
    } finally {
      setRunning(false);
    }
  };

  const runSimulate = async (storeArtifact: boolean) => {
    const hdrs = parseHeadersMap();
    if (!hdrs) return;
    setRunning(true);
    try {
      const res = await apiRequest<SimulateResult>('/api/v1/containers/simulate', {
        method: 'POST',
        body: {
          language,
          source: language === 'wasm_binary' ? '' : source,
          wasm_base64: language === 'wasm_binary' ? wasmBase64 : '',
          artifact_sha256: activeSha,
          limits,
          fail_mode: failMode,
          params,
          env: envVars,
          secrets: testSecrets,
          phase: simPhase,
          bench_iterations: 200,
          store: storeArtifact && canWrite,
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
              ? { status: simRespStatus, headers: hdrs, body: simBody }
              : undefined,
        },
      });
      setResult(res);
      if (res.ok && res.sha256) {
        setActiveSha(res.sha256);
        if (storeArtifact && canWrite) {
          void loadData();
        }
        toast.success(
          `Simulated OK (p50 ${res.latency?.p50_us ?? 0} µs)${res.stored ? ' & stored artifact' : ''}`,
        );
      } else if (!res.ok) {
        toast.error(res.error || 'Simulation failed');
      }
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Simulate request failed');
    } finally {
      setRunning(false);
    }
  };

  const inspectArtifact = async (sha: string) => {
    setInspectLoading(true);
    try {
      const detail = await apiRequest<ArtifactDetail>(
        `/api/v1/containers/artifacts/${encodeURIComponent(sha)}`,
      );
      setInspectTarget(detail);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to inspect artifact');
    } finally {
      setInspectLoading(false);
    }
  };

  const confirmDeleteArtifact = async () => {
    if (!deleteTarget) return;
    setDeleting(true);
    try {
      await apiRequest(`/api/v1/containers/artifacts/${encodeURIComponent(deleteTarget.sha256)}`, {
        method: 'DELETE',
      });
      toast.success(`Deleted artifact ${deleteTarget.sha256.slice(0, 12)}…`);
      if (activeSha === deleteTarget.sha256) setActiveSha('');
      setDeleteTarget(null);
      void loadData();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete artifact');
    } finally {
      setDeleting(false);
    }
  };

  const copySha = (sha: string) => {
    navigator.clipboard
      .writeText(sha)
      .then(() => toast.success(`Copied SHA-256 ${sha.slice(0, 12)}…`))
      .catch(() => toast.error('Copy failed'));
  };

  const deployToPlugin = (sha: string) => {
    navigate(`/plugins/new/custom_container?artifact=${encodeURIComponent(sha)}`);
  };

  const selectedToolchain = toolchains.find((tc) => tc.id === language);
  const fuelPct =
    result && result.fuel_limit > 0
      ? Math.min(100, (result.fuel_used / result.fuel_limit) * 100)
      : 0;
  const zstdSavings =
    result && result.raw_size_bytes > 0
      ? Math.round((1 - result.compressed_size_bytes / result.raw_size_bytes) * 100)
      : 0;

  return (
    <div className="space-y-4">
      <PageHeader
        title="Containers"
        subtitle="Zero-GC isolated Velda Container runtime workspace, 6-layer sandboxed builds (Upload / GitHub), and content-addressed artifact registry compiled to native machine code per edge CPU."
        actions={
          <div className="flex items-center gap-2">
            {activeSha.length === 64 && canCreatePlugin && (
              <Button size="sm" variant="primary" onClick={() => deployToPlugin(activeSha)}>
                <Puzzle className="w-3.5 h-3.5" /> Run in Plugin
                <ArrowUpRight className="w-3.5 h-3.5" />
              </Button>
            )}
            <Button size="sm" variant="secondary" disabled={loadingList} onClick={() => void loadData()}>
              <RefreshCw className={`w-3.5 h-3.5 ${loadingList ? 'animate-spin' : ''}`} /> Refresh
            </Button>
          </div>
        }
      />

      <TabBar<ContainerTab>
        active={tab}
        onChange={switchTab}
        tabs={[
          { key: 'workspace', label: 'Workspace', icon: Code2 },
          { key: 'builds', label: 'Deploy & Builds', icon: Rocket, count: builds.length },
          { key: 'artifacts', label: 'Artifacts', icon: Package, count: artifacts.length },
        ]}
      />

      {tab === 'builds' ? (
        <BuildsTab
          builds={builds}
          canWrite={canWrite}
          canCreatePlugin={canCreatePlugin}
          onRefresh={() => void loadData()}
          onOpenWorkspace={(sha) => void loadArtifactIntoWorkspace(sha, true)}
          onDeployPlugin={deployToPlugin}
        />
      ) : tab === 'workspace' ? (
        <div className="space-y-4">
          <Panel
            title="Compiler Toolchain & Actions"
            actions={
              <div className="flex flex-wrap items-center gap-2">
                <Button
                  size="sm"
                  variant="primary"
                  disabled={running}
                  onClick={() => void runSimulate(true)}
                >
                  <Play className="w-3.5 h-3.5" />
                  {running ? 'Running…' : canWrite ? 'Compile & Simulate (200x)' : 'Simulate (200x)'}
                </Button>
                {canWrite && (
                  <Button size="sm" variant="secondary" disabled={running} onClick={() => void runCompile()}>
                    <Hammer className="w-3.5 h-3.5" /> Compile & Store Artifact
                  </Button>
                )}
              </div>
            }
          >
            <div className="space-y-3">
              <div className="flex flex-wrap items-center gap-1.5">
                {toolchains.map((tc) => (
                  <button
                    key={tc.id}
                    type="button"
                    onClick={() => setLanguage(tc.id)}
                    className={`inline-flex items-center gap-1.5 px-2.5 py-1 rounded text-xs font-medium border transition-colors cursor-pointer ${
                      language === tc.id
                        ? 'border-[var(--velda-accent)] bg-[var(--velda-accent)]/10 text-[var(--velda-accent)] dark:text-[#6EA8FE]'
                        : 'border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#141619] text-slate-600 dark:text-[#8E95A5]'
                    }`}
                    title={tc.note}
                  >
                    <Code2 className="w-3 h-3" />
                    <span>{tc.id}</span>
                    <span
                      className={`w-1.5 h-1.5 rounded-full ${
                        tc.ready ? 'bg-emerald-500' : 'bg-slate-300 dark:bg-slate-600'
                      }`}
                    />
                  </button>
                ))}
              </div>

              {selectedToolchain && (
                <div className="text-[11px] text-slate-500 dark:text-[#8E95A5] flex flex-wrap items-center gap-2">
                  <Badge tone={selectedToolchain.ready ? 'emerald' : 'amber'}>
                    {selectedToolchain.ready ? 'Compiler Ready' : 'Not Installed'}
                  </Badge>
                  <span className="mono">{selectedToolchain.version}</span>
                  <span>— {selectedToolchain.note}</span>
                </div>
              )}

              <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
                <Field label="Starter Template">
                  <Select
                    value=""
                    onChange={(e) => {
                      if (e.target.value) applyTemplate(e.target.value);
                    }}
                  >
                    <option value="">Load starter template…</option>
                    {Object.entries(CONTAINER_TEMPLATES).map(([k, tpl]) => (
                      <option key={k} value={k}>
                        {tpl.label}
                      </option>
                    ))}
                  </Select>
                </Field>
                <Field label="Load Stored Artifact into Workspace">
                  <Select
                    value={activeSha}
                    onChange={(e) => {
                      if (e.target.value) void loadArtifactIntoWorkspace(e.target.value, false);
                    }}
                  >
                    <option value="">Select artifact from registry…</option>
                    {artifacts.map((a) => (
                      <option key={a.sha256} value={a.sha256}>
                        {a.sha256.slice(0, 12)}… · {a.language} · {a.meta?.header_mode}/{a.meta?.body_mode} (
                        {formatBytes(a.compressed_size_bytes)} zstd)
                      </option>
                    ))}
                  </Select>
                </Field>
              </div>
            </div>
          </Panel>

          <div className="grid grid-cols-1 xl:grid-cols-12 gap-4 items-start">
            <div className="xl:col-span-7 space-y-4">
              <Panel
                title="Container Source"
                actions={
                  <span className="text-[11px] text-slate-500 dark:text-[#8E95A5] mono">
                    #velda.header.* &amp; #velda.body.* required
                  </span>
                }
              >
                <div className="space-y-3">
                  {language === 'wasm_binary' ? (
                    <label className="flex flex-col items-center justify-center gap-2 rounded-md border border-dashed border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] px-4 py-12 text-xs text-slate-600 dark:text-[#8E95A5] cursor-pointer hover:border-[var(--velda-accent)]">
                      <Upload className="w-5 h-5" />
                      <span className="font-medium">
                        {wasmFileName || 'Drop or choose a .wasm binary containing a velda_meta custom section'}
                      </span>
                      <span className="text-[11px] text-slate-400">
                        Control Plane validates ABI &amp; stores Zstd; Edge Data Plane compiles to native CPU machine code
                      </span>
                      <input type="file" accept=".wasm" onChange={handleWasmUpload} className="hidden" />
                    </label>
                  ) : (
                    <textarea
                      value={source}
                      onChange={(e) => setSource(e.target.value)}
                      rows={20}
                      spellCheck={false}
                      className="w-full rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-[#0D1117] text-slate-100 font-mono text-xs p-3.5 leading-5 focus:outline-none focus:ring-2 focus:ring-[var(--velda-accent)]"
                    />
                  )}

                  {activeSha.length === 64 && (
                    <div className="flex flex-wrap items-center justify-between gap-2 rounded-md border border-emerald-500/30 bg-emerald-500/5 px-3 py-2">
                      <div className="min-w-0 flex items-center gap-2 text-xs">
                        <Box className="w-4 h-4 text-emerald-500 shrink-0" />
                        <span className="text-slate-500 dark:text-[#8E95A5] shrink-0">Artifact SHA-256:</span>
                        <code className="mono text-[11px] text-[#24292E] dark:text-[#F0F2F5] truncate">
                          {activeSha}
                        </code>
                      </div>
                      <div className="flex items-center gap-1.5 shrink-0">
                        <Button size="sm" variant="secondary" onClick={() => copySha(activeSha)}>
                          <Copy className="w-3 h-3" /> Copy
                        </Button>
                        {canCreatePlugin && (
                          <Button size="sm" variant="primary" onClick={() => deployToPlugin(activeSha)}>
                            <Puzzle className="w-3 h-3" /> Bind to Plugin
                          </Button>
                        )}
                      </div>
                    </div>
                  )}
                </div>
              </Panel>

              <Panel
                title="Sandbox Arena Limits & Test Params"
                actions={
                  <div className="flex items-center gap-2">
                    <span className="text-[11px] mono text-slate-500 dark:text-[#8E95A5]">
                      stack {Math.round(limits.max_stack_bytes / 1024)}K · heap{' '}
                      {Math.round(limits.max_heap_bytes / 1024)}K · log {Math.round(limits.max_log_bytes / 1024)}K ·
                      fuel {limits.max_fuel.toLocaleString()}
                    </span>
                    <Button size="sm" variant="secondary" onClick={() => setLimitsOpen((o) => !o)}>
                      {limitsOpen ? <ChevronDown className="w-3.5 h-3.5" /> : <ChevronRight className="w-3.5 h-3.5" />}
                      <SlidersHorizontal className="w-3.5 h-3.5" />
                      {limitsOpen ? 'Hide' : 'Configure'}
                    </Button>
                  </div>
                }
              >
                {limitsOpen ? (
                  <div className="space-y-3">
                    <div className="grid grid-cols-2 md:grid-cols-4 gap-3">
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
                      <Field label="Max Log Buf (B)">
                        <NumberInput
                          value={limits.max_log_bytes}
                          onChange={(v) => setLimits((l) => ({ ...l, max_log_bytes: v ?? 4096 }))}
                          min={0}
                          max={65536}
                          step={4096}
                        />
                      </Field>
                      <Field label="Max Call Depth">
                        <NumberInput
                          value={limits.max_call_depth}
                          onChange={(v) => setLimits((l) => ({ ...l, max_call_depth: v ?? 64 }))}
                          min={4}
                          max={256}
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
                      <Field label="Max Code (B)">
                        <NumberInput
                          value={limits.max_code_bytes}
                          onChange={(v) => setLimits((l) => ({ ...l, max_code_bytes: v ?? 1048576 }))}
                          min={4096}
                          max={4194304}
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
                    <Field label="Simulated Static Params (ctx.param)">
                      <KvMapEditor
                        value={params}
                        onChange={setParams}
                        keyPlaceholder="param key (e.g. env)"
                        valPlaceholder="value (e.g. prod)"
                      />
                    </Field>
                    <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
                      <Field label="Test Env Vars (baked into rodata: ctx.env)">
                        <KvMapEditor
                          value={envVars}
                          onChange={setEnvVars}
                          keyPlaceholder="APP_ENV"
                          valPlaceholder="production"
                        />
                      </Field>
                      <Field label="Test Secrets (baked into rodata: ctx.secret)">
                        <KvMapEditor
                          value={testSecrets}
                          onChange={setTestSecrets}
                          keyPlaceholder="STRIPE_KEY"
                          valPlaceholder="sk_test_…"
                        />
                      </Field>
                    </div>
                  </div>
                ) : (
                  <div className="text-xs text-slate-500 dark:text-[#8E95A5]">
                    Expand to customize ArenaRegion page budgets (4 KiB steps), fuel ceiling, trap policy, and test{' '}
                    <code className="mono">ctx.param</code> values during simulation.
                  </div>
                )}
              </Panel>
            </div>

            <div className="xl:col-span-5 space-y-4">
              <Panel title="Sandbox Request Simulator">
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

                  <div className="grid grid-cols-2 gap-2.5">
                    <Field label="Path">
                      <Input value={simPath} onChange={(e) => setSimPath(e.target.value)} className="mono text-xs" />
                    </Field>
                    <Field label="Client IP">
                      <Input
                        value={simClientIp}
                        onChange={(e) => setSimClientIp(e.target.value)}
                        className="mono text-xs"
                      />
                    </Field>
                  </div>

                  <div className="grid grid-cols-2 gap-2.5">
                    <Field label="Query String">
                      <Input
                        value={simQuery}
                        onChange={(e) => setSimQuery(e.target.value)}
                        placeholder="foo=1&bar=2"
                        className="mono text-xs"
                      />
                    </Field>
                    {simPhase === 'post_response' && (
                      <Field label="Upstream Status">
                        <NumberInput
                          value={simRespStatus}
                          onChange={(v) => setSimRespStatus(v ?? 200)}
                          min={100}
                          max={599}
                        />
                      </Field>
                    )}
                  </div>

                  <Field label="Headers (JSON)">
                    <textarea
                      value={simHeadersJson}
                      onChange={(e) => setSimHeadersJson(e.target.value)}
                      rows={3}
                      spellCheck={false}
                      className="w-full rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#141619] font-mono text-xs p-2"
                    />
                  </Field>

                  <Field label="Payload Body">
                    <textarea
                      value={simBody}
                      onChange={(e) => setSimBody(e.target.value)}
                      rows={3}
                      spellCheck={false}
                      className="w-full rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#141619] font-mono text-xs p-2"
                    />
                  </Field>
                </div>
              </Panel>

              <Panel title="Execution & Native AOT Profile">
                {!result ? (
                  <div className="py-8 text-center text-xs text-slate-500 dark:text-[#8E95A5]">
                    Click <strong className="text-[#24292E] dark:text-[#F0F2F5]">Compile &amp; Simulate</strong> to run
                    the exact <code className="mono">velda-container</code> native AOT engine, inspect header mutations,
                    fuel consumption, and container logs.
                  </div>
                ) : (
                  <div className="space-y-3">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex items-center gap-2">
                        {result.ok ? (
                          <CheckCircle2 className="w-4 h-4 text-emerald-500" />
                        ) : (
                          <AlertTriangle className="w-4 h-4 text-rose-500" />
                        )}
                        <span className="text-xs font-semibold">
                          {result.ok ? 'Simulation Succeeded' : 'Compilation / Execution Failed'}
                        </span>
                        <Badge tone={result.action === 'continue' ? 'emerald' : 'amber'} className="mono">
                          {result.action}
                          {result.response_status ? ` (${result.response_status})` : ''}
                        </Badge>
                      </div>
                      {result.meta && (
                        <div className="flex flex-wrap items-center gap-1 text-[11px] mono">
                          <Badge tone="blue">
                            hdr: {result.meta.header_mode}
                            {result.meta.header_max_bytes > 0 ? `(${result.meta.header_max_bytes}B)` : ''}
                          </Badge>
                          <Badge tone="purple">
                            body: {result.meta.body_mode}
                            {result.meta.body_max_bytes > 0 ? `(${result.meta.body_max_bytes}B)` : ''}
                          </Badge>
                        </div>
                      )}
                    </div>

                    {result.error && (
                      <pre className="rounded bg-rose-950/80 text-rose-200 p-2.5 text-[11px] mono whitespace-pre-wrap overflow-x-auto max-h-60">
                        {result.error}
                      </pre>
                    )}

                    {result.ok && (
                      <>
                        <div className="grid grid-cols-2 gap-2 text-xs">
                          <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] p-2.5">
                            <div className="text-[10px] text-slate-500 uppercase flex items-center gap-1">
                              <Cpu className="w-3 h-3" /> Latency (p50 / p99)
                            </div>
                            <div className="mono font-semibold mt-0.5">
                              {result.latency ? `${result.latency.p50_us} µs / ${result.latency.p99_us} µs` : '—'}
                            </div>
                          </div>
                          <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] p-2.5">
                            <div className="text-[10px] text-slate-500 uppercase flex items-center gap-1">
                              <Flame className="w-3 h-3" /> CPU Fuel
                            </div>
                            <div className="mono font-semibold mt-0.5">
                              {result.fuel_used.toLocaleString()} / {result.fuel_limit.toLocaleString()}
                            </div>
                            <div className="h-1 mt-1 rounded bg-slate-200 dark:bg-slate-700 overflow-hidden">
                              <div className="h-full bg-emerald-500" style={{ width: `${fuelPct}%` }} />
                            </div>
                          </div>
                          <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] p-2.5">
                            <div className="text-[10px] text-slate-500 uppercase">Artifact Size (Zstd)</div>
                            <div className="mono font-semibold mt-0.5">
                              {formatBytes(result.compressed_size_bytes)}{' '}
                              <span className="text-emerald-600 dark:text-emerald-400 text-[10px]">
                                (-{zstdSavings}%)
                              </span>
                            </div>
                          </div>
                          <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] p-2.5">
                            <div className="text-[10px] text-slate-500 uppercase">Engine &amp; Arena</div>
                            <div className="mono font-semibold mt-0.5 truncate">
                              {result.backend ?? 'velda-container'} · {Math.round(result.memory_bytes / 1024)} KiB
                              {typeof result.dirty_pages === 'number' ? ` · ${result.dirty_pages}p` : ''}
                            </div>
                          </div>
                        </div>

                        {result.header_diff && (
                          <div className="space-y-1 text-xs">
                            <div className="text-[11px] font-medium text-slate-500">Header Diff</div>
                            <div className="rounded bg-slate-50 dark:bg-[#141619] border border-[#DCE1E7] dark:border-[#2C3235] p-2 mono text-[11px] space-y-0.5">
                              {Object.entries(result.header_diff.added).map(([k, v]) => (
                                <div key={`add-${k}`} className="text-emerald-600 dark:text-emerald-400">
                                  + {k}: {v}
                                </div>
                              ))}
                              {Object.entries(result.header_diff.modified).map(([k, [oldV, newV]]) => (
                                <div key={`mod-${k}`} className="text-amber-600 dark:text-amber-400">
                                  ~ {k}: {oldV} → {newV}
                                </div>
                              ))}
                              {result.header_diff.removed.map((k) => (
                                <div key={`del-${k}`} className="text-rose-600 dark:text-rose-400">
                                  - {k}
                                </div>
                              ))}
                              {Object.keys(result.header_diff.added).length === 0 &&
                                Object.keys(result.header_diff.modified).length === 0 &&
                                result.header_diff.removed.length === 0 && (
                                  <div className="text-slate-400">(no header mutations)</div>
                                )}
                            </div>
                          </div>
                        )}

                        {result.response_body && (
                          <div className="text-xs">
                            <div className="text-[11px] font-medium text-slate-500">Short-Circuit Response Body</div>
                            <pre className="mt-1 rounded bg-slate-50 dark:bg-[#141619] border border-[#DCE1E7] dark:border-[#2C3235] p-2 mono text-[11px] overflow-x-auto">
                              {result.response_body}
                            </pre>
                          </div>
                        )}

                        {result.logs.length > 0 && (
                          <div className="text-xs">
                            <div className="text-[11px] font-medium text-slate-500">
                              Container Logs ({result.log_bytes ?? 0} B{result.log_truncated ? ' · truncated' : ''})
                            </div>
                            <pre className="mt-1 rounded bg-[#0D1117] text-slate-200 p-2.5 mono text-[11px] whitespace-pre-wrap break-all">
                              {result.logs.join('\n')}
                            </pre>
                          </div>
                        )}
                      </>
                    )}
                  </div>
                )}
              </Panel>
            </div>
          </div>
        </div>
      ) : (
        <div className="space-y-4">
          <div className="grid grid-cols-2 lg:grid-cols-4 gap-3">
            <StatCard
              label="Stored Artifacts"
              value={artifacts.length}
              sub="Content-addressed by SHA-256"
              tone="blue"
            />
            <StatCard
              label="Compressed Storage"
              value={formatBytes(artifactStats.zstdTotal)}
              sub={
                artifactStats.rawTotal > 0
                  ? `${formatBytes(artifactStats.rawTotal)} raw (-${artifactStats.savedPct}% Zstd)`
                  : 'No binaries stored'
              }
              tone="green"
            />
            <StatCard
              label="Bound to Plugins"
              value={artifactStats.boundCount}
              sub={`of ${artifacts.length} artifacts active in plugins`}
              tone={artifactStats.boundCount > 0 ? 'blue' : 'neutral'}
            />
            <StatCard
              label="Ready Toolchains"
              value={`${artifactStats.readyToolchains} / ${toolchains.length}`}
              sub="Control Plane Wasm32 compilers"
              tone={artifactStats.readyToolchains > 0 ? 'green' : 'amber'}
            />
          </div>

          <Panel
            title="Container Artifacts Registry"
            actions={
              <div className="flex items-center gap-2">
                <div className="relative w-64">
                  <Search className="w-3.5 h-3.5 text-slate-400 absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
                  <Input
                    value={artifactQuery}
                    onChange={(e) => setArtifactQuery(e.target.value)}
                    placeholder="Filter SHA-256, lang, plugin…"
                    className="pl-8 h-8 text-xs"
                  />
                </div>
                <Button size="sm" variant="primary" onClick={() => switchTab('workspace')}>
                  <Code2 className="w-3.5 h-3.5" /> New in Workspace
                </Button>
              </div>
            }
          >
            {filteredArtifacts.length === 0 ? (
              <EmptyState
                title={artifacts.length === 0 ? 'No container artifacts yet' : 'No matching artifacts'}
                description={
                  artifacts.length === 0
                    ? 'Compile Rust, WAT, C, Zig, TinyGo, or upload a .wasm module in the Workspace tab to publish your first immutable container artifact.'
                    : 'Try clearing the search query.'
                }
                action={
                  artifacts.length === 0 ? (
                    <Button size="sm" variant="primary" onClick={() => switchTab('workspace')}>
                      <Code2 className="w-3.5 h-3.5" /> Open Workspace
                    </Button>
                  ) : undefined
                }
              />
            ) : (
              <Table
                sort={sort}
                onSort={setSort}
                headers={[
                  { label: 'Artifact SHA-256', sortKey: 'sha256' },
                  { label: 'Language', sortKey: 'language' },
                  { label: 'Memory Contract' },
                  { label: 'Size (Zstd / Raw)', sortKey: 'size' },
                  { label: 'Used By Plugins' },
                  { label: 'Created', sortKey: 'created' },
                  { label: 'Actions' },
                ]}
              >
                {filteredArtifacts.map((art) => {
                  const bound = bindingsBySha.get(art.sha256) ?? [];
                  const pct =
                    art.raw_size_bytes > 0
                      ? Math.round((1 - art.compressed_size_bytes / art.raw_size_bytes) * 100)
                      : 0;
                  return (
                    <tr key={art.sha256} className="hover:bg-slate-50/70 dark:hover:bg-[#1E2228]/60">
                      <td className="px-4 py-2.5">
                        <div className="flex items-center gap-1.5">
                          <code className="mono text-xs font-medium text-[#24292E] dark:text-[#F0F2F5]">
                            {art.sha256.slice(0, 16)}…
                          </code>
                          <button
                            type="button"
                            onClick={() => copySha(art.sha256)}
                            className="p-1 rounded text-slate-400 hover:text-slate-700 dark:hover:text-slate-200 cursor-pointer"
                            title="Copy full SHA-256"
                          >
                            <Copy className="w-3 h-3" />
                          </button>
                        </div>
                      </td>
                      <td className="px-4 py-2.5">
                        <div className="flex items-center gap-1.5">
                          <Badge tone="blue" className="mono">
                            {art.language}
                          </Badge>
                          {art.has_source ? (
                            <span className="text-[11px] text-slate-400">source</span>
                          ) : (
                            <span className="text-[11px] text-slate-400">binary</span>
                          )}
                        </div>
                      </td>
                      <td className="px-4 py-2.5">
                        <div className="flex flex-wrap items-center gap-1 mono text-[11px]">
                          <Badge tone="neutral">
                            hdr:{art.meta?.header_mode ?? 'none'}
                            {art.meta?.header_max_bytes ? `(${art.meta.header_max_bytes}B)` : ''}
                          </Badge>
                          <Badge tone="purple">
                            body:{art.meta?.body_mode ?? 'none'}
                            {art.meta?.body_max_bytes ? `(${art.meta.body_max_bytes}B)` : ''}
                          </Badge>
                        </div>
                      </td>
                      <td className="px-4 py-2.5 mono text-xs whitespace-nowrap">
                        <span>{formatBytes(art.compressed_size_bytes)}</span>
                        <span className="text-slate-400"> / {formatBytes(art.raw_size_bytes)}</span>
                        {pct > 0 && (
                          <span className="ml-1 text-[10px] text-emerald-600 dark:text-emerald-400">(-{pct}%)</span>
                        )}
                      </td>
                      <td className="px-4 py-2.5">
                        {bound.length === 0 ? (
                          <span className="text-xs text-slate-400">Unused</span>
                        ) : (
                          <div className="flex flex-wrap gap-1">
                            {bound.map((p) => (
                              <Link
                                key={p.id}
                                to={`/plugins/${encodeURIComponent(p.id)}`}
                                className="inline-flex items-center gap-1 rounded bg-[var(--velda-accent-soft)] px-1.5 py-0.5 text-[11px] font-medium text-[var(--velda-accent)] dark:text-[#73A7FF] hover:underline"
                              >
                                <Puzzle className="w-3 h-3" />
                                {p.id}
                              </Link>
                            ))}
                          </div>
                        )}
                      </td>
                      <td className="px-4 py-2.5 text-xs text-slate-500 dark:text-[#8E95A5] whitespace-nowrap">
                        <div>{art.created_by || 'system'}</div>
                        <div className="text-[11px] text-slate-400">{formatRelativeTime(art.created_at)}</div>
                      </td>
                      <td className="px-4 py-2.5 text-right whitespace-nowrap">
                        <div className="inline-flex items-center gap-1">
                          <Button
                            size="sm"
                            variant="secondary"
                            onClick={() => void loadArtifactIntoWorkspace(art.sha256, true)}
                            title="Open in Workspace"
                          >
                            <Code2 className="w-3.5 h-3.5" /> Workspace
                          </Button>
                          <Button
                            size="sm"
                            variant="secondary"
                            disabled={inspectLoading}
                            onClick={() => void inspectArtifact(art.sha256)}
                            title="Inspect artifact metadata & source"
                          >
                            <Eye className="w-3.5 h-3.5" />
                          </Button>
                          {canCreatePlugin && (
                            <Button
                              size="sm"
                              variant="secondary"
                              onClick={() => deployToPlugin(art.sha256)}
                              title="Create a custom_container plugin bound to this artifact"
                            >
                              <Puzzle className="w-3.5 h-3.5" />
                            </Button>
                          )}
                          {canWrite && (
                            <Button
                              size="sm"
                              variant="ghost"
                              disabled={bound.length > 0}
                              onClick={() => setDeleteTarget(art)}
                              title={
                                bound.length > 0
                                  ? `In use by ${bound.map((p) => p.id).join(', ')}`
                                  : 'Delete unused artifact'
                              }
                            >
                              <Trash2 className="w-3.5 h-3.5 text-rose-500" />
                            </Button>
                          )}
                        </div>
                      </td>
                    </tr>
                  );
                })}
              </Table>
            )}
          </Panel>
        </div>
      )}

      <Modal
        open={Boolean(inspectTarget)}
        onClose={() => setInspectTarget(null)}
        title="Container Artifact Details"
        subtitle={inspectTarget ? inspectTarget.sha256 : ''}
        width="max-w-3xl"
      >
        {inspectTarget && (
          <div className="space-y-4 text-xs">
            <div className="grid grid-cols-2 md:grid-cols-4 gap-2.5">
              <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] p-2.5">
                <div className="text-[10px] uppercase text-slate-400">Language</div>
                <div className="mono font-semibold mt-0.5">{inspectTarget.language}</div>
              </div>
              <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] p-2.5">
                <div className="text-[10px] uppercase text-slate-400">Raw Wasm</div>
                <div className="mono font-semibold mt-0.5">{formatBytes(inspectTarget.raw_size_bytes)}</div>
              </div>
              <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] p-2.5">
                <div className="text-[10px] uppercase text-slate-400">Stored Zstd</div>
                <div className="mono font-semibold mt-0.5">{formatBytes(inspectTarget.compressed_size_bytes)}</div>
              </div>
              <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] p-2.5">
                <div className="text-[10px] uppercase text-slate-400">Created By</div>
                <div className="font-semibold mt-0.5">{inspectTarget.created_by || 'system'}</div>
              </div>
            </div>

            <div>
              <div className="text-[11px] font-medium text-slate-500 mb-1">velda_meta Contract</div>
              <pre className="rounded bg-slate-50 dark:bg-[#141619] border border-[#DCE1E7] dark:border-[#2C3235] p-2.5 mono text-[11px] overflow-x-auto">
                {JSON.stringify(inspectTarget.meta, null, 2)}
              </pre>
            </div>

            <div>
              <div className="text-[11px] font-medium text-slate-500 mb-1">Stored Source Code</div>
              {inspectTarget.source ? (
                <pre className="rounded bg-[#0D1117] text-slate-100 p-3 mono text-[11px] overflow-x-auto max-h-80 leading-5">
                  {inspectTarget.source}
                </pre>
              ) : (
                <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] p-3 text-slate-500">
                  Uploaded as pre-compiled <code className="mono">.wasm</code> binary (no source stored).
                </div>
              )}
            </div>

            <div className="flex justify-end gap-2 pt-2 border-t border-[#DCE1E7] dark:border-[#2C3235]">
              <Button
                size="sm"
                variant="secondary"
                onClick={() => {
                  const sha = inspectTarget.sha256;
                  setInspectTarget(null);
                  void loadArtifactIntoWorkspace(sha, true);
                }}
              >
                <Code2 className="w-3.5 h-3.5" /> Open in Workspace
              </Button>
              {canCreatePlugin && (
                <Button size="sm" variant="primary" onClick={() => deployToPlugin(inspectTarget.sha256)}>
                  <Puzzle className="w-3.5 h-3.5" /> Bind to Plugin
                </Button>
              )}
            </div>
          </div>
        )}
      </Modal>

      <ConfirmDialog
        open={Boolean(deleteTarget)}
        title="Delete container artifact?"
        message={
          deleteTarget
            ? `Permanently remove artifact ${deleteTarget.sha256.slice(0, 16)}… (${deleteTarget.language}, ${formatBytes(deleteTarget.compressed_size_bytes)} zstd) from Control Plane storage?`
            : ''
        }
        confirmLabel="Delete Artifact"
        danger
        busy={deleting}
        onCancel={() => setDeleteTarget(null)}
        onConfirm={() => void confirmDeleteArtifact()}
      />
    </div>
  );
}
