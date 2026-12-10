export interface ToolchainInfo {
  id: string;
  name: string;
  mode: string;
  ready: boolean;
  version: string;
  note: string;
}

export interface VeldaContainerMeta {
  abi_version: number;
  header_mode: string;
  body_mode: string;
  header_max_bytes: number;
  body_max_bytes: number;
}

export interface ArtifactMetaItem {
  sha256: string;
  language: string;
  meta: VeldaContainerMeta;
  raw_size_bytes: number;
  compressed_size_bytes: number;
  created_by: string;
  created_at: string;
  has_source: boolean;
}

export interface ArtifactDetail extends ArtifactMetaItem {
  source?: string;
}

export interface BuildRecord {
  id: string;
  source_type: string;
  language: string;
  git_repo?: string;
  git_ref?: string;
  git_commit_sha?: string;
  root_dir?: string;
  build_cmd?: string;
  status: 'queued' | 'building' | 'succeeded' | 'failed' | string;
  artifact_sha256?: string;
  build_log?: string;
  error?: string;
  created_by: string;
  created_at: string;
  finished_at?: string;
}

export const DEPLOY_LANGUAGES = [
  { id: 'rust', label: 'Rust' },
  { id: 'tinygo', label: 'Go (TinyGo)' },
  { id: 'zig', label: 'Zig' },
  { id: 'c', label: 'C (Clang)' },
  { id: 'assemblyscript', label: 'TypeScript (AssemblyScript)' },
  { id: 'wasm_binary', label: 'Pre-built Binary' },
];

export const HEADER_CONTRACTS = [
  { value: '', label: 'From velda.toml / embedded' },
  { value: 'none', label: 'none (no header access)' },
  { value: 'ref', label: 'ref (zero-copy read)' },
  { value: 'ref_mut', label: 'ref_mut (zero-copy read/write)' },
  { value: 'clone(16384)', label: 'clone(16384) — 16 KiB isolated read' },
  { value: 'clone_mut(16384)', label: 'clone_mut(16384) — 16 KiB isolated read/write' },
  { value: 'clone_mut(65536)', label: 'clone_mut(65536) — 64 KiB isolated read/write' },
];

export const BODY_CONTRACTS = [
  { value: '', label: 'From velda.toml / embedded' },
  { value: 'none', label: 'none (no body access)' },
  { value: 'clone(65536)', label: 'clone(65536) — 64 KiB read' },
  { value: 'clone_mut(65536)', label: 'clone_mut(65536) — 64 KiB read/write' },
  { value: 'clone_mut(524288)', label: 'clone_mut(524288) — 512 KiB read/write' },
];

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

export interface SimulateResult {
  ok: boolean;
  error?: string;
  sha256?: string;
  meta?: VeldaContainerMeta;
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

export interface ContainerTemplate {
  label: string;
  language: string;
  source: string;
  method: string;
  path: string;
  headers: string;
  body: string;
}

export const CONTAINER_TEMPLATES: Record<string, ContainerTemplate> = {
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

export const HTTP_METHODS = [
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

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B';
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MiB`;
}
