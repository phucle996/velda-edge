export const CONTAINER_MEMORY_PRESETS = [
  { label: '2 MiB', bytes: 2 * 1024 * 1024 },
  { label: '4 MiB', bytes: 4 * 1024 * 1024 },
  { label: '8 MiB', bytes: 8 * 1024 * 1024 },
  { label: '16 MiB', bytes: 16 * 1024 * 1024 },
  { label: '32 MiB', bytes: 32 * 1024 * 1024 },
  { label: '64 MiB', bytes: 64 * 1024 * 1024 },
] as const;

export interface ContainerLimits {
  max_memory_bytes: number;
  max_log_bytes: number;
}

export const DEFAULT_CONTAINER_LIMITS: ContainerLimits = {
  max_memory_bytes: 4194304,
  max_log_bytes: 4096,
};

export interface ContainerConfig {
  fail_mode: 'fail_closed' | 'fail_open';
  env: Record<string, string>;
  etps: string[];
  max_memory_bytes: number;
  max_log_bytes: number;
  max_concurrency_per_core: number;
  idle_ttl_ms: number;
  reset_memory_on_reuse: boolean;
}

export const DEFAULT_CONTAINER_CONFIG: ContainerConfig = {
  fail_mode: 'fail_closed',
  env: {},
  etps: [],
  max_memory_bytes: 4194304,
  max_log_bytes: 4096,
  max_concurrency_per_core: 8,
  idle_ttl_ms: 60000,
  reset_memory_on_reuse: false,
};

export function hydrateContainerConfig(raw?: Record<string, unknown>): ContainerConfig {
  const num = (v: unknown, def: number) => (typeof v === 'number' && Number.isFinite(v) ? v : def);
  const envRaw = (raw?.env && typeof raw.env === 'object' ? raw.env : {}) as Record<string, unknown>;
  const env: Record<string, string> = {};
  for (const [k, v] of Object.entries(envRaw)) {
    if (typeof v === 'string') env[k] = v;
  }
  const etps = Array.isArray(raw?.etps)
    ? raw.etps.filter((x): x is string => typeof x === 'string' && x.trim().length > 0)
    : [];
  return {
    fail_mode: raw?.fail_mode === 'fail_open' ? 'fail_open' : 'fail_closed',
    env,
    etps,
    max_memory_bytes: num(raw?.max_memory_bytes, DEFAULT_CONTAINER_CONFIG.max_memory_bytes),
    max_log_bytes: num(raw?.max_log_bytes, DEFAULT_CONTAINER_CONFIG.max_log_bytes),
    max_concurrency_per_core: num(
      raw?.max_concurrency_per_core,
      DEFAULT_CONTAINER_CONFIG.max_concurrency_per_core,
    ),
    idle_ttl_ms: num(raw?.idle_ttl_ms, DEFAULT_CONTAINER_CONFIG.idle_ttl_ms),
    reset_memory_on_reuse: raw?.reset_memory_on_reuse === true,
  };
}

export interface ArtifactProvenance {
  source?: string;
  filename?: string;
  git_repo?: string;
  git_ref?: string;
  git_commit?: string;
  ci_run_url?: string;
}

export interface VeldaMeta {
  abi_version?: number;
  header_mode?: string;
  body_mode?: string;
  header_max_bytes?: number;
  body_max_bytes?: number;
  provenance?: ArtifactProvenance;
}

export interface ArtifactMetaItem {
  sha256: string;
  language: string;
  meta: VeldaMeta;
  raw_size_bytes: number;
  compressed_size_bytes: number;
  created_by: string;
  created_at: string;
}

export interface UploadArtifactResult {
  ok: boolean;
  error?: string;
  sha256?: string;
  meta?: VeldaMeta;
  backend?: string;
  raw_size_bytes?: number;
  compressed_size_bytes?: number;
  native_code_bytes?: number;
  rodata_bytes?: number;
  linear_memory_bytes?: number;
  aot_compile_ms?: number;
  stored?: boolean;
}

export interface SimulateResult {
  ok: boolean;
  error?: string;
  sha256?: string;
  meta?: VeldaMeta;
  backend?: string;
  aot_compile_ms?: number;
  raw_size_bytes?: number;
  compressed_size_bytes?: number;
  native_code_bytes?: number;
  action: string;
  response_status?: number;
  response_body?: string;
  final_status?: number;
  final_headers?: Record<string, string>;
  final_body?: string;
  header_diff?: {
    added: Record<string, string>;
    modified: Record<string, [string, string]>;
    removed: string[];
  };
  fuel_used: number;
  fuel_limit: number;
  host_calls: number;
  header_reads: number;
  header_writes: number;
  dirty_pages: number;
  memory_bytes: number;
  rodata_bytes: number;
  log_bytes?: number;
  log_truncated?: boolean;
  trapped?: string;
  logs?: string[];
  latency?: {
    iterations: number;
    min_us: number;
    p50_us: number;
    p95_us: number;
    p99_us: number;
    max_us: number;
  };
}

export const HTTP_METHODS = [
  'GET',
  'POST',
  'PUT',
  'PATCH',
  'DELETE',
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
  'PURGE',
] as const;

export function formatBytes(n?: number): string {
  if (!n || n <= 0) return '0 B';
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KiB`;
  return `${(n / (1024 * 1024)).toFixed(2)} MiB`;
}

export function formatLatencyUs(us: number): string {
  if (us < 1) return `${(us * 1000).toFixed(0)} ns`;
  if (us < 1000) return `${us.toFixed(1)} µs`;
  return `${(us / 1000).toFixed(2)} ms`;
}
