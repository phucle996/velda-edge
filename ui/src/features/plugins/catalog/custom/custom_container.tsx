import { useEffect, useState, type ChangeEvent } from 'react';
import { toast } from 'sonner';
import {
  AlertTriangle,
  CheckCircle2,
  Code2,
  Cpu,
  Flame,
  Hammer,
  Play,
  Upload,
} from 'lucide-react';
import { apiRequest } from '../../../../api/client';
import { Badge, Button, Field, Input, Select } from '../../../../components/ui';
import { KvMapEditor, NumberInput, SubSection } from '../../editors';
import {
  asNumber,
  asString,
  asStringMap,
  type PluginDefinition,
  type PluginFormProps,
} from '../types';

interface ToolchainInfo {
  id: string;
  name: string;
  mode: string;
  ready: boolean;
  version: string;
  note: string;
}

interface ArtifactMetaItem {
  sha256: string;
  language: string;
  meta: {
    abi_version: number;
    header_mode: string;
    body_mode: string;
    header_max_bytes: number;
    body_max_bytes: number;
  };
  raw_size_bytes: number;
  compressed_size_bytes: number;
  created_by: string;
  created_at: string;
  has_source: boolean;
}

interface SimulateResult {
  ok: boolean;
  error?: string;
  sha256?: string;
  meta?: {
    abi_version: number;
    header_mode: string;
    body_mode: string;
    header_max_bytes: number;
    body_max_bytes: number;
  };
  compile_ms: number;
  aot_compile_ms: number;
  raw_size_bytes: number;
  compressed_size_bytes: number;
  native_code_bytes?: number;
  backend?: string;
  stored?: boolean;
  action: string;
  response_status?: number;
  response_body?: string;
  final_status?: number;
  final_headers: Record<string, string>;
  final_body: string;
  header_diff?: {
    added: Record<string, string>;
    modified: Record<string, [string, string]>;
    removed: string[];
  };
  fuel_used: number;
  fuel_limit: number;
  host_calls?: number;
  header_reads?: number;
  header_writes?: number;
  dirty_pages?: number;
  memory_bytes: number;
  rodata_bytes?: number;
  log_bytes?: number;
  log_truncated?: boolean;
  trapped?: string;
  logs: string[];
  latency?: {
    iterations: number;
    min_us: number;
    p50_us: number;
    p95_us: number;
    p99_us: number;
    max_us: number;
  };
}

const TEMPLATES: Record<
  string,
  { label: string; language: string; source: string; method: string; path: string; headers: string; body: string }
> = {
  webdav_propfind: {
    label: 'WebDAV PROPFIND + XML Inspector (Rust)',
    language: 'rust',
    source: `// #velda.header.clone_mut(16384)
// #velda.body.clone(65536)

fn handle(ctx: &mut Context) -> Action<'static> {
    println!("inspecting webdav request path={}", ctx.path);
    if ctx.method == Method::PROPFIND && ctx.body.contains(b"<d:allprop/>") {
        if let Some(depth) = ctx.headers.get_str("depth") {
            if depth == "1" {
                ctx.headers.set("x-velda-dav", "allprop-depth-1");
                ctx.headers.del("x-strip-me");
            }
        }
    }
    Action::Continue
}
`,
    method: 'PROPFIND',
    path: '/dav/projects',
    headers: '{"Depth": "1", "Content-Type": "application/xml", "X-Strip-Me": "remove-me"}',
    body: '<?xml version="1.0"?><d:propfind xmlns:d="DAV:"><d:allprop/></d:propfind>',
  },
  zero_copy_ref: {
    label: 'Zero-Copy Header Tagger (Rust ref_mut)',
    language: 'rust',
    source: `// #velda.header.ref_mut()
// #velda.body.none()

fn handle(ctx: &mut Context) -> Action<'static> {
    let mut env_buf = [0u8; 64];
    let env_val = ctx.param("env", &mut env_buf).unwrap_or("edge");
    ctx.headers.set("x-velda-custom", env_val);
    Action::Continue
}
`,
    method: 'GET',
    path: '/api/v1/orders',
    headers: '{"Host": "api.velda.io"}',
    body: '',
  },
  purge_guard: {
    label: 'CDN PURGE Secret Guard (Rust)',
    language: 'rust',
    source: `// #velda.header.ref()
// #velda.body.none()

fn handle(ctx: &mut Context) -> Action<'static> {
    if ctx.method == Method::PURGE {
        let mut tok = [0u8; 64];
        let got = ctx.headers.get("x-purge-token", &mut tok);
        if got != Some(b"secret-purge-key") {
            return Action::Reject {
                status: 403,
                message: b"Forbidden: invalid purge token",
            };
        }
    }
    Action::Continue
}
`,
    method: 'PURGE',
    path: '/cdn/assets/app.js',
    headers: '{"X-Purge-Token": "wrong-token"}',
    body: '',
  },
  wat_minimal: {
    label: 'Minimal Header Tag (WAT)',
    language: 'wat',
    source: `;; #velda.header.ref_mut()
;; #velda.body.none()
(module
  (import "velda" "header_set" (func $hdr_set (param i32 i32 i32 i32) (result i32)))
  (memory (export "memory") 2 2)
  (data (i32.const 1024) "x-wat-edge")
  (data (i32.const 1056) "native-aot")
  (func (export "velda_arena_ptr") (result i32) (i32.const 65536))
  (func (export "velda_arena_len") (result i32) (i32.const 32768))
  (func (export "velda_handle") (param $ctx i32) (result i32)
    (drop (call $hdr_set (i32.const 1024) (i32.const 10) (i32.const 1056) (i32.const 10)))
    (i32.const 0)
  )
)
`,
    method: 'GET',
    path: '/wat-test',
    headers: '{}',
    body: '',
  },
};

const HTTP_METHODS = [
  'GET',
  'POST',
  'PUT',
  'DELETE',
  'PATCH',
  'HEAD',
  'OPTIONS',
  'PROPFIND',
  'PROPPATCH',
  'MKCOL',
  'COPY',
  'MOVE',
  'LOCK',
  'UNLOCK',
  'REPORT',
  'SEARCH',
  'MKCALENDAR',
  'BIND',
  'UNBIND',
  'REBIND',
  'ORDERPATCH',
  'PURGE',
];

function CustomContainerForm({ config, onChange }: PluginFormProps) {
  const artifactSha = asString(config.artifact_sha256);
  const maxFuel = asNumber(config.max_fuel, 100000);
  const maxRodataBytes = asNumber(config.max_rodata_bytes, 262144);
  const maxStackBytes = asNumber(config.max_stack_bytes, 65536);
  const maxHeapBytes = asNumber(config.max_heap_bytes, 1048576);
  const maxLogBytes = asNumber(config.max_log_bytes, 4096);
  const maxCallDepth = asNumber(config.max_call_depth, 64);
  const maxCodeBytes = asNumber(config.max_code_bytes, 1048576);
  const failMode = asString(config.fail_mode, 'fail_closed');
  const params = asStringMap(config.params);
  const containerLimits = {
    max_rodata_bytes: maxRodataBytes,
    max_stack_bytes: maxStackBytes,
    max_heap_bytes: maxHeapBytes,
    max_log_bytes: maxLogBytes,
    max_call_depth: maxCallDepth,
    max_fuel: maxFuel,
    max_code_bytes: maxCodeBytes,
  };

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });

  const [toolchains, setToolchains] = useState<ToolchainInfo[]>([]);
  const [artifacts, setArtifacts] = useState<ArtifactMetaItem[]>([]);
  const [language, setLanguage] = useState<string>('rust');
  const [source, setSource] = useState<string>(TEMPLATES.webdav_propfind.source);
  const [wasmBase64, setWasmBase64] = useState<string>('');
  const [wasmFileName, setWasmFileName] = useState<string>('');

  const [simPhase, setSimPhase] = useState<string>('pre_upstream');
  const [simMethod, setSimMethod] = useState<string>(TEMPLATES.webdav_propfind.method);
  const [simPath, setSimPath] = useState<string>(TEMPLATES.webdav_propfind.path);
  const [simQuery, setSimQuery] = useState<string>('');
  const [simClientIp, setSimClientIp] = useState<string>('10.0.0.42');
  const [simHeadersJson, setSimHeadersJson] = useState<string>(TEMPLATES.webdav_propfind.headers);
  const [simBody, setSimBody] = useState<string>(TEMPLATES.webdav_propfind.body);
  const [simRespStatus, setSimRespStatus] = useState<number>(200);

  const [running, setRunning] = useState<boolean>(false);
  const [result, setResult] = useState<SimulateResult | null>(null);

  const refreshArtifacts = () => {
    apiRequest<{ items: ArtifactMetaItem[] }>('/api/v1/plugins/custom/artifacts')
      .then((res) => setArtifacts(res.items ?? []))
      .catch(() => {});
  };

  useEffect(() => {
    apiRequest<ToolchainInfo[]>('/api/v1/plugins/custom/toolchains')
      .then((list) => setToolchains(Array.isArray(list) ? list : []))
      .catch(() => {});
    refreshArtifacts();
  }, []);

  useEffect(() => {
    if (artifactSha.length === 64) {
      apiRequest<{ language?: string; source?: string }>(
        `/api/v1/plugins/custom/artifacts/${encodeURIComponent(artifactSha)}`,
      )
        .then((art) => {
          if (art.language) setLanguage(art.language);
          if (art.source) setSource(art.source);
        })
        .catch(() => {});
    }
  }, [artifactSha]);

  const applyTemplate = (key: string) => {
    const tpl = TEMPLATES[key];
    if (!tpl) return;
    setLanguage(tpl.language);
    setSource(tpl.source);
    setSimMethod(tpl.method);
    setSimPath(tpl.path);
    setSimHeadersJson(tpl.headers);
    setSimBody(tpl.body);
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
    setRunning(true);
    try {
      const res = await apiRequest<{
        ok: boolean;
        sha256?: string;
        meta?: SimulateResult['meta'];
        raw_size_bytes: number;
        compressed_size_bytes: number;
        compile_ms: number;
        aot_compile_ms: number;
        error?: string;
      }>('/api/v1/plugins/custom/compile', {
        method: 'POST',
        body: {
          language,
          source: language === 'wasm_binary' ? '' : source,
          wasm_base64: language === 'wasm_binary' ? wasmBase64 : '',
          limits: containerLimits,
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
          fuel_limit: maxFuel,
          memory_bytes: 0,
          logs: [],
        });
        toast.error('Compilation failed');
        return;
      }
      if (res.sha256) {
        patch({ artifact_sha256: res.sha256 });
        refreshArtifacts();
        toast.success(`Compiled & stored artifact ${res.sha256.slice(0, 12)}…`);
      }
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Compile request failed');
    } finally {
      setRunning(false);
    }
  };

  const runSimulate = async () => {
    const hdrs = parseHeadersMap();
    if (!hdrs) return;
    setRunning(true);
    try {
      const res = await apiRequest<SimulateResult>('/api/v1/plugins/custom/simulate', {
        method: 'POST',
        body: {
          language,
          source: language === 'wasm_binary' ? '' : source,
          wasm_base64: language === 'wasm_binary' ? wasmBase64 : '',
          artifact_sha256: artifactSha,
          limits: containerLimits,
          fail_mode: failMode,
          params,
          phase: simPhase,
          bench_iterations: 200,
          store: true,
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
        patch({ artifact_sha256: res.sha256 });
        refreshArtifacts();
        toast.success(`Simulated OK (p50 ${res.latency?.p50_us ?? 0} µs) & stored artifact`);
      } else if (!res.ok) {
        toast.error(res.error || 'Simulation failed');
      }
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Simulate request failed');
    } finally {
      setRunning(false);
    }
  };

  const selectedToolchain = toolchains.find((t) => t.id === language);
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
      <SubSection
        title="1. Source / Wasm Artifact Studio"
        description="Mandatory top-of-file directives: #velda.header.{none|ref|ref_mut|clone(BYTES)|clone_mut(BYTES)} and #velda.body.{none|clone(BYTES)|clone_mut(BYTES)}. Compiled to .wasm (Zstd in DB) and AOT-compiled to native machine code per edge node."
      >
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
                className={`w-1.5 h-1.5 rounded-full ${tc.ready ? 'bg-emerald-500' : 'bg-slate-300 dark:bg-slate-600'}`}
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
              {Object.entries(TEMPLATES).map(([k, t]) => (
                <option key={k} value={k}>
                  {t.label}
                </option>
              ))}
            </Select>
          </Field>

          <Field label="Or Pick Stored Artifact (SHA-256)">
            <Select
              value={artifactSha}
              onChange={(e) => {
                if (e.target.value) patch({ artifact_sha256: e.target.value });
              }}
            >
              <option value="">Select existing artifact from DB…</option>
              {artifacts.map((a) => (
                <option key={a.sha256} value={a.sha256}>
                  {a.sha256.slice(0, 12)}… · {a.language} · {a.meta?.header_mode}/{a.meta?.body_mode} ({a.compressed_size_bytes} B zstd)
                </option>
              ))}
            </Select>
          </Field>
        </div>

        {language === 'wasm_binary' ? (
          <Field label="Upload Pre-compiled .wasm Binary">
            <label className="flex items-center justify-center gap-2 rounded-md border border-dashed border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] px-4 py-6 text-xs text-slate-600 dark:text-[#8E95A5] cursor-pointer hover:border-[var(--velda-accent)]">
              <Upload className="w-4 h-4" />
              <span>{wasmFileName || 'Choose .wasm file containing velda_meta custom section…'}</span>
              <input type="file" accept=".wasm" onChange={handleWasmUpload} className="hidden" />
            </label>
          </Field>
        ) : (
          <Field label="Plugin Source Code">
            <textarea
              value={source}
              onChange={(e) => setSource(e.target.value)}
              rows={13}
              spellCheck={false}
              className="w-full rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-950 text-slate-100 font-mono text-xs p-3 leading-5 focus:outline-none focus:ring-2 focus:ring-[var(--velda-accent)]"
            />
          </Field>
        )}

        <Field label="Active Artifact SHA-256" required hint="Populated automatically after Compile or Simulate">
          <Input
            value={artifactSha}
            onChange={(e) => patch({ artifact_sha256: e.target.value.trim() })}
            placeholder="64-char hex SHA-256 of compiled .wasm artifact"
            className="mono text-xs"
          />
        </Field>
      </SubSection>

      <SubSection
        title="2. Sandbox Simulator & Latency Profiler"
        description="Runs the exact Velda Wasmtime AOT engine, HeaderWorkspace, and fuel meter on Control Plane before publishing."
      >
        <div className="grid grid-cols-1 md:grid-cols-4 gap-3">
          <Field label="Simulated Phase">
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
          <Field label="Path">
            <Input value={simPath} onChange={(e) => setSimPath(e.target.value)} className="mono text-xs" />
          </Field>
          <Field label="Client IP">
            <Input value={simClientIp} onChange={(e) => setSimClientIp(e.target.value)} className="mono text-xs" />
          </Field>
        </div>

        <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
          <Field label="Query String">
            <Input
              value={simQuery}
              onChange={(e) => setSimQuery(e.target.value)}
              placeholder="foo=1&bar=2"
              className="mono text-xs"
            />
          </Field>
          {simPhase === 'post_response' && (
            <Field label="Upstream Response Status">
              <NumberInput value={simRespStatus} onChange={(v) => setSimRespStatus(v ?? 200)} min={100} max={599} />
            </Field>
          )}
        </div>

        <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
          <Field label="Headers (JSON)">
            <textarea
              value={simHeadersJson}
              onChange={(e) => setSimHeadersJson(e.target.value)}
              rows={4}
              spellCheck={false}
              className="w-full rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#141619] font-mono text-xs p-2.5"
            />
          </Field>
          <Field label="Payload Body">
            <textarea
              value={simBody}
              onChange={(e) => setSimBody(e.target.value)}
              rows={4}
              spellCheck={false}
              className="w-full rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#141619] font-mono text-xs p-2.5"
            />
          </Field>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <Button type="button" variant="primary" disabled={running} onClick={runSimulate}>
            <Play className="w-3.5 h-3.5" />
            {running ? 'Compiling & Simulating…' : 'Compile & Simulate (200x Bench)'}
          </Button>
          <Button type="button" variant="secondary" disabled={running} onClick={runCompile}>
            <Hammer className="w-3.5 h-3.5" />
            Compile & Store Only
          </Button>
        </div>

        {result && (
          <div className="rounded-md border border-[#DCE1E7] dark:border-[#2C3235] bg-slate-50 dark:bg-[#141619] p-3.5 space-y-3">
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
                  action: {result.action}
                  {result.response_status ? ` (${result.response_status})` : ''}
                </Badge>
              </div>
              {result.meta && (
                <div className="flex flex-wrap items-center gap-1.5 text-[11px] mono">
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
              <pre className="rounded bg-rose-950/80 text-rose-200 p-2.5 text-[11px] mono whitespace-pre-wrap overflow-x-auto">
                {result.error}
              </pre>
            )}

            {result.ok && (
              <>
                <div className="grid grid-cols-2 md:grid-cols-4 gap-2 text-xs">
                  <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] p-2">
                    <div className="text-[10px] text-slate-400 uppercase flex items-center gap-1">
                      <Cpu className="w-3 h-3" /> Latency (p50 / p99)
                    </div>
                    <div className="mono font-semibold mt-0.5">
                      {result.latency ? `${result.latency.p50_us} µs / ${result.latency.p99_us} µs` : '—'}
                    </div>
                  </div>
                  <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] p-2">
                    <div className="text-[10px] text-slate-400 uppercase flex items-center gap-1">
                      <Flame className="w-3 h-3" /> CPU Fuel
                    </div>
                    <div className="mono font-semibold mt-0.5">
                      {result.fuel_used.toLocaleString()} / {result.fuel_limit.toLocaleString()}
                    </div>
                    <div className="h-1 mt-1 rounded bg-slate-200 dark:bg-slate-700 overflow-hidden">
                      <div className="h-full bg-emerald-500" style={{ width: `${fuelPct}%` }} />
                    </div>
                  </div>
                  <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] p-2">
                    <div className="text-[10px] text-slate-400 uppercase">Artifact Size (Zstd)</div>
                    <div className="mono font-semibold mt-0.5">
                      {result.compressed_size_bytes} B{' '}
                      <span className="text-emerald-600 dark:text-emerald-400 text-[10px]">
                        (-{zstdSavings}%)
                      </span>
                    </div>
                  </div>
                  <div className="rounded border border-[#DCE1E7] dark:border-[#2C3235] bg-white dark:bg-[#181B1F] p-2">
                    <div className="text-[10px] text-slate-400 uppercase">Container Engine / Mem</div>
                    <div className="mono font-semibold mt-0.5">
                      {result.backend ?? 'velda-container'} · {Math.round(result.memory_bytes / 1024)} KiB
                      {typeof result.dirty_pages === 'number' ? ` · ${result.dirty_pages}p dirty` : ''}
                    </div>
                  </div>
                </div>

                {result.header_diff && (
                  <div className="space-y-1 text-xs">
                    <div className="text-[11px] font-medium text-slate-500">Header Diff</div>
                    <div className="rounded bg-white dark:bg-[#181B1F] border border-[#DCE1E7] dark:border-[#2C3235] p-2 mono text-[11px] space-y-0.5">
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
                    <pre className="mt-1 rounded bg-white dark:bg-[#181B1F] border border-[#DCE1E7] dark:border-[#2C3235] p-2 mono text-[11px]">
                      {result.response_body}
                    </pre>
                  </div>
                )}

                {result.logs.length > 0 && (
                  <div className="text-xs">
                    <div className="text-[11px] font-medium text-slate-500">
                      Container Logs ({result.log_bytes ?? 0} B{result.log_truncated ? ' · truncated' : ''})
                    </div>
                    <pre className="mt-1 rounded bg-slate-950 text-slate-200 p-2 mono text-[11px]">
                      {result.logs.join('\n')}
                    </pre>
                  </div>
                )}
              </>
            )}
          </div>
        )}
      </SubSection>

      <SubSection
        title="3. Velda Container Limits & Static Params"
        description="Explicit per-container ArenaRegion bounds (4 KiB page multiples). Single ContainerInstance per worker thread (zero slot pool)."
      >
        <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
          <Field label="Max RODATA (bytes, 4KiB step)">
            <NumberInput
              value={maxRodataBytes}
              onChange={(v) => patch({ max_rodata_bytes: v ?? 262144 })}
              min={4096}
              max={4194304}
              step={4096}
            />
          </Field>
          <Field label="Max Stack (bytes, 4KiB step)">
            <NumberInput
              value={maxStackBytes}
              onChange={(v) => patch({ max_stack_bytes: v ?? 65536 })}
              min={4096}
              max={1048576}
              step={4096}
            />
          </Field>
          <Field label="Max Heap (bytes, 4KiB step)">
            <NumberInput
              value={maxHeapBytes}
              onChange={(v) => patch({ max_heap_bytes: v ?? 1048576 })}
              min={4096}
              max={16777216}
              step={4096}
            />
          </Field>
          <Field label="Max Log Buffer (bytes, 0 = off, 4KiB step)">
            <NumberInput
              value={maxLogBytes}
              onChange={(v) => patch({ max_log_bytes: v ?? 4096 })}
              min={0}
              max={65536}
              step={4096}
            />
          </Field>
          <Field label="Max Call Depth">
            <NumberInput
              value={maxCallDepth}
              onChange={(v) => patch({ max_call_depth: v ?? 64 })}
              min={4}
              max={256}
            />
          </Field>
          <Field label="Max Fuel (CPU Budget)">
            <NumberInput
              value={maxFuel}
              onChange={(v) => patch({ max_fuel: v ?? 100000 })}
              min={1000}
              max={50000000}
            />
          </Field>
          <Field label="Max Code Size (bytes, 4KiB step)">
            <NumberInput
              value={maxCodeBytes}
              onChange={(v) => patch({ max_code_bytes: v ?? 1048576 })}
              min={4096}
              max={4194304}
              step={4096}
            />
          </Field>
          <Field label="Trap Fail Mode">
            <Select value={failMode} onChange={(e) => patch({ fail_mode: e.target.value })}>
              <option value="fail_closed">fail_closed (return 500 on trap)</option>
              <option value="fail_open">fail_open (continue on trap)</option>
            </Select>
          </Field>
        </div>

        <Field label="Static Runtime Params (readable via ctx.param)">
          <KvMapEditor
            value={params}
            onChange={(next) => patch({ params: next })}
            keyPlaceholder="param key (e.g. env)"
            valPlaceholder="value (e.g. prod)"
          />
        </Field>
      </SubSection>
    </div>
  );
}

export const customContainerPlugin: PluginDefinition = {
  kind: 'custom_container',
  name: 'Velda Container Plugin',
  phase: 'custom',
  category: 'Custom',
  description:
    'In-process isolated Velda Container compiled locally to native machine code per edge CPU on ArenaRegion (0 WASI, 0 FD/socket). Attachable to any phase in FIFO order.',
  defaultId: 'custom-container-filter',
  defaultConfig: {
    artifact_sha256: '',
    task_weight: 0,
    run_in_background: false,
    fail_mode: 'fail_closed',
    params: {},
    max_rodata_bytes: 262144,
    max_stack_bytes: 65536,
    max_heap_bytes: 1048576,
    max_log_bytes: 4096,
    max_call_depth: 64,
    max_fuel: 100000,
    max_code_bytes: 1048576,
  },
  summarize: (cfg) => {
    const sha = asString(cfg.artifact_sha256);
    const fuel = asNumber(cfg.max_fuel, 100000);
    const stackKb = Math.round(asNumber(cfg.max_stack_bytes, 65536) / 1024);
    const heapKb = Math.round(asNumber(cfg.max_heap_bytes, 1048576) / 1024);
    const mode = asString(cfg.fail_mode, 'fail_closed');
    return `${sha ? `${sha.slice(0, 10)}…` : 'no artifact'} · ${stackKb}K/${heapKb}K · fuel ${fuel.toLocaleString()} · ${mode}`;
  },
  Form: CustomContainerForm,
};
