export interface Actor {
  id: string;
  username: string;
  first_name?: string;
  last_name?: string;
  email?: string;
  phone?: string;
  department?: string;
  bio?: string;
  has_avatar?: boolean;
  avatar_etag?: string;
  totp_enabled?: boolean;
  role: string;
  permissions: string[];
  must_change_password: boolean;
  auth_type: string;
}

export interface User {
  id: string;
  username: string;
  first_name?: string;
  last_name?: string;
  email?: string;
  phone?: string;
  department?: string;
  bio?: string;
  has_avatar?: boolean;
  avatar_etag?: string;
  totp_enabled?: boolean;
  role: string;
  manageable?: boolean;
  permissions: string[];
  enabled: boolean;
  must_change_password: boolean;
  created_at: string;
  updated_at: string;
}

export interface SessionInfo {
  id: string;
  remote_ip: string;
  user_agent: string;
  current: boolean;
  created_at: string;
  expires_at: string;
}

export interface OIDCProvider {
  id: string;
  slug: string;
  name: string;
  provider_type: 'oidc' | 'google' | 'github' | 'custom';
  issuer_url: string;
  auth_url: string;
  token_url: string;
  userinfo_url: string;
  client_id: string;
  has_client_secret: boolean;
  scopes: string;
  enabled: boolean;
  created_at: string;
  updated_at: string;
}

export interface PublicOIDCProvider {
  id: string;
  slug: string;
  name: string;
  provider_type: 'oidc' | 'google' | 'github' | 'custom';
}

export interface UserIdentity {
  id: string;
  user_id: string;
  provider_id: string;
  provider_slug: string;
  provider_name: string;
  provider_type: string;
  subject: string;
  external_email: string;
  external_name: string;
  linked_at: string;
  last_login_at?: string | null;
}

export interface Role {
  id: string;
  name: string;
  description: string;
  is_system: boolean;
  assignable?: boolean;
  permissions?: string[];
  created_at: string;
  updated_at: string;
}

export interface APIToken {
  id: string;
  name: string;
  api_key: string;
  manageable?: boolean;
  created_by: string;
  expires_at?: string | null;
  last_used_at?: string | null;
  created_at: string;
}

export interface ChangeCommit {
  id: string;
  author_id: string;
  author_name: string;
  base_revision: number;
  mode: string;
  message: string;
  payload?: unknown;
  payload_hash: string;
  summary: string;
  merged_pr_id?: string | null;
  created_at: string;
}

export interface PRCheck {
  id: string;
  name: string;
  status: 'pass' | 'warn' | 'fail';
  detail: string;
}

export interface PRPreview {
  base_revision: number;
  diff: DiffSummary;
  commits: ChangeCommit[];
  checks: PRCheck[];
  can_create: boolean;
  summary: string;
  content_hash?: string;
}

export interface ListResponse<T> {
  items: T[];
  total: number;
}

export type ListenerProtocol =
  | 'tcp'
  | 'udp'
  | 'http'
  | 'http3'
  | 'grpc_h2'
  | 'grpc_h3'
  | 'etp'
  | 'ai';

export type XdpZeroCopyMode = 'copy' | 'zero_copy' | 'auto';

export interface ListenerXdpConfig {
  interface: string;
  engine: 'pass_filter' | 'af_xdp';
  attach_mode: 'skb' | 'drv' | 'hw';
  zero_copy_mode?: XdpZeroCopyMode;
  frame_count?: number;
  drop_ipv4?: string[];
}

export interface Listener {
  id: string;
  address: string;
  protocol: ListenerProtocol;
  streaming: ('client' | 'server')[];
  tls_enabled: boolean;
  telemetry_sampling?: { rate: number } | null;
  xdp?: ListenerXdpConfig | null;
  protocol_config: Record<string, unknown>;
  enabled: boolean;
  version: number;
  created_at: string;
  updated_at: string;
}

export interface Endpoint {
  address: string;
  weight: number;
}

export interface LlmHeader {
  name: string;
}

export interface LlmUpstream {
  id: string;
  transport: 'http1' | 'http2' | 'rdma';
  base_path?: string;
  endpoints: Endpoint[];
  headers: LlmHeader[];
  kv_cache_affinity: boolean;
  max_inflight_per_endpoint: number;
  ttft_timeout_ms: number;
  owner_id: string;
  owner_level: number;
  enabled: boolean;
  version: number;
  created_at: string;
  updated_at: string;
}

export interface AiGuardrailConfig {
  enabled: boolean;
  action?: 'block' | 'redact';
  scan_output: boolean;
  detect_secrets: boolean;
  detect_pii: boolean;
  detect_prompt_injection: boolean;
  blocked_terms?: string[];
}

export interface AiCacheConfig {
  enabled: boolean;
  exact_max_bytes?: number;
  ttl_secs?: number;
  semantic_enabled: boolean;
  embedding_upstream_id?: string;
  embedding_model?: string;
  vector_etp_id?: string;
  similarity_threshold?: number;
  max_semantic_candidates?: number;
  charge_quota_on_hit: boolean;
}

export interface AiModel {
  id: string;
  model_name: string;
  llm_upstream_id: string;
  guardrail?: AiGuardrailConfig | null;
  cache?: AiCacheConfig | null;
  tokens_5h_limit: number;
  tokens_7d_limit: number;
  max_inflight: number;
  owner_id: string;
  owner_level: number;
  enabled: boolean;
  version: number;
  created_at: string;
  updated_at: string;
}

export interface AiKey {
  key_hash: string;
  name: string;
  key_prefix: string;
  allowed_models: string[];
  tokens_5h_limit: number;
  tokens_7d_limit: number;
  max_inflight: number;
  expires_at?: string | null;
  owner_id: string;
  owner_level: number;
  created_at: string;
}

export interface AiKeySecretResponse {
  key: AiKey;
  plaintext_key: string;
}

export interface Upstream {
  id: string;
  mode: 'endpoints' | 'dns';
  transport_protocol: 'tcp' | 'udp' | 'quic' | 'rdma';
  application_protocol: 'tcp' | 'udp' | 'http1' | 'http2' | 'http3' | 'grpc_h2' | 'grpc_h3';
  streaming: ('client' | 'server')[];
  target?: Record<string, unknown> | null;
  resolver?: Record<string, unknown> | null;
  endpoints: Endpoint[];
  load_balancer: Record<string, unknown>;
  timeouts: Record<string, unknown>;
  health_check?: Record<string, unknown> | null;
  tls?: Record<string, unknown> | null;
  pool?: Record<string, unknown> | null;
  buffer?: Record<string, unknown> | null;
  enabled: boolean;
  version: number;
  created_at: string;
  updated_at: string;
}

export interface MatchRule {
  host?: string | null;
  path?: string | null;
  path_prefix?: string | null;
  protocol?: string | null;
}

export interface PhasedPlugins {
  pre_route?: string[];
  pre_upstream?: string[];
  post_response?: string[];
}

export interface Container {
  id: string;
  artifact_sha256: string;
  config: Record<string, unknown>;
  enabled: boolean;
  version: number;
  created_at: string;
  updated_at: string;
}

export interface Route {
  id: string;
  kind: 'l7' | 'l4';
  listener_id: string;
  upstream_id?: string;
  container_id?: string;
  etp_id?: string;
  match: MatchRule;
  timeouts: Record<string, unknown>;
  session_affinity?: Record<string, unknown> | null;
  plugins: PhasedPlugins;
  enabled: boolean;
  version: number;
  created_at: string;
  updated_at: string;
}

export interface PluginCatalogEntry {
  kind: string;
  phase: 'pre_route' | 'pre_upstream' | 'post_response' | 'background' | 'custom';
  category: string;
  description: string;
  default_config: Record<string, unknown>;
}

export interface Plugin {
  id: string;
  kind: string;
  phase: 'pre_route' | 'pre_upstream' | 'post_response' | 'background' | 'custom';
  config: Record<string, unknown>;
  enabled: boolean;
  version: number;
  created_at: string;
  updated_at: string;
}

export interface ETPCatalogEntry {
  kind: string;
  category: string;
  description: string;
  default_settings: Record<string, unknown>;
}

export type EtpSecurityMode = 'plain' | 'tls' | 'mtls' | 'start_tls';

export interface ETP {
  id: string;
  kind: string;
  security: EtpSecurityMode;
  pool: Record<string, unknown>;
  tls?: Record<string, unknown> | null;
  settings: Record<string, unknown>;
  connection_key?: string;
  owner_id?: string;
  staged?: boolean;
  enabled: boolean;
  version: number;
  created_at: string;
  updated_at: string;
}

export interface TLSCertInfo {
  subject: string;
  issuer: string;
  not_before: string;
  not_after: string;
  days_remaining: number;
  status: 'valid' | 'expiring_soon' | 'critical' | 'expired';
}

export interface TLSProfile {
  id: string;
  sni: string[];
  cert_pem: string;
  key_pem: string;
  client_ca_pem?: string | null;
  versions: string[];
  alpn: string[];
  enabled: boolean;
  version: number;
  cert_info?: TLSCertInfo;
  created_at: string;
  updated_at: string;
}

export interface Release {
  revision: number;
  config_hash: string;
  manifest_json?: Record<string, unknown>;
  domains_json?: Record<string, unknown>;
  summary: string;
  source_pr_id?: string | null;
  created_by: string;
  is_active: boolean;
  created_at: string;
}

export interface SyncStatus {
  active_release: Release | null;
  has_unpublished_changes: boolean;
  draft_validation_error?: string;
}

export interface DomainDiff {
  added: string[];
  modified: string[];
  removed: string[];
}

export interface DiffItem {
  resource: string;
  id: string;
  action: 'added' | 'modified' | 'removed';
  before?: unknown;
  after?: unknown;
}

export interface DiffSummary {
  base_revision: number;
  has_changes: boolean;
  added: number;
  modified: number;
  removed: number;
  items: DiffItem[];
  domains: Record<string, DomainDiff>;
  current_domains_json?: Record<string, unknown>;
  proposed_domains_json?: Record<string, unknown>;
}

export interface PRComment {
  id: number;
  pr_id: string;
  author_id: string;
  author_name: string;
  body: string;
  created_at: string;
}

export interface ChangeRequest {
  id: string;
  kind: 'draft_release' | 'commit_bundle';
  title: string;
  description: string;
  status: 'open' | 'approved' | 'merged' | 'rejected';
  mode: string;
  base_revision: number;
  commit_ids: string[];
  payload?: unknown;
  payload_hash: string;
  diff?: DiffSummary;
  summary: string;
  author_id: string;
  author_name: string;
  reviewer_id?: string | null;
  reviewer_name?: string | null;
  review_comment: string;
  applied_revision?: number | null;
  comment_count: number;
  created_at: string;
  updated_at: string;
  reviewed_at?: string | null;
  merged_at?: string | null;
}

export interface ChangeRequestDetail extends ChangeRequest {
  live_revision: number;
  stale_base: boolean;
  diff_summary?: DiffSummary;
  comments: PRComment[];
  commits?: ChangeCommit[];
  checks?: PRCheck[];
}

export interface DiscussionComment {
  id: number;
  discussion_id: string;
  author_id: string;
  author_name: string;
  body: string;
  created_at: string;
}

export interface Discussion {
  id: string;
  title: string;
  body: string;
  status: 'open' | 'closed';
  labels: string[];
  linked_pr_id?: string | null;
  author_id: string;
  author_name: string;
  comment_count: number;
  created_at: string;
  updated_at: string;
  closed_at?: string | null;
}

export interface DiscussionDetail extends Discussion {
  comments: DiscussionComment[];
}

export interface AuditEntry {
  id: number;
  request_id: string;
  actor_id: string;
  actor_name: string;
  method: string;
  path: string;
  status_code: number;
  remote_ip: string;
  duration_us?: number;
  duration_ms: number;
  detail: string;
  created_at: string;
}

export type ObsProvider =
  | 'prometheus'
  | 'victoriametrics'
  | 'mimir'
  | 'loki'
  | 'tempo'
  | 'jaeger'
  | 'clickhouse'
  | 'elasticsearch';

export type ObsSignal = 'metrics' | 'logs' | 'traces';

export interface ObsConnection {
  id: string;
  name: string;
  signal: ObsSignal;
  provider: ObsProvider;
  endpoint: string;
  auth: Record<string, unknown>;
  tls: Record<string, unknown>;
  settings?: Record<string, unknown>;
  is_default: boolean;
  enabled: boolean;
  created_at: string;
  updated_at: string;
}
