export interface ContainerLimits {
  max_rodata_bytes: number;
  max_stack_bytes: number;
  max_heap_bytes: number;
  max_log_bytes: number;
  max_call_depth: number;
  max_fuel: number;
  max_code_bytes: number;
}

export const DEFAULT_CONTAINER_LIMITS: ContainerLimits = {
  max_rodata_bytes: 262144,
  max_stack_bytes: 65536,
  max_heap_bytes: 1048576,
  max_log_bytes: 4096,
  max_call_depth: 64,
  max_fuel: 100000,
  max_code_bytes: 1048576,
};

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

export const HEADER_CONTRACTS = [
  { value: '', label: 'Use embedded velda_meta (auto)' },
  { value: 'none', label: 'none (no header access)' },
  { value: 'ref', label: 'ref (read-only headers)' },
  { value: 'ref_mut', label: 'ref_mut (read & mutate headers)' },
  { value: 'clone(16384)', label: 'clone(16384) — 16 KiB snapshot' },
  { value: 'clone_mut(16384)', label: 'clone_mut(16384) — 16 KiB mutable' },
] as const;

export const BODY_CONTRACTS = [
  { value: '', label: 'Use embedded velda_meta (auto)' },
  { value: 'none', label: 'none (no body access)' },
  { value: 'clone(65536)', label: 'clone(65536) — 64 KiB read-only' },
  { value: 'clone_mut(65536)', label: 'clone_mut(65536) — 64 KiB mutable' },
  { value: 'clone(262144)', label: 'clone(262144) — 256 KiB read-only' },
  { value: 'clone_mut(262144)', label: 'clone_mut(262144) — 256 KiB mutable' },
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
