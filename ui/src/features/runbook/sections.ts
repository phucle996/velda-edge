import archImg from '../../assets/runbook/arch.jpg';
import listenersImg from '../../assets/runbook/listeners.jpg';
import upstreamsImg from '../../assets/runbook/upstreams.jpg';
import routesImg from '../../assets/runbook/routes.jpg';
import pluginsImg from '../../assets/runbook/plugins.jpg';
import containersImg from '../../assets/runbook/containers.jpg';
import etpsImg from '../../assets/runbook/etps.jpg';
import tlsImg from '../../assets/runbook/tls.jpg';
import llmUpstreamsImg from '../../assets/runbook/llm-upstreams.jpg';
import aiKeysImg from '../../assets/runbook/ai-keys.jpg';
import obsMetricsImg from '../../assets/runbook/obs-metrics.jpg';
import obsLogsImg from '../../assets/runbook/obs-logs.jpg';
import obsTracingImg from '../../assets/runbook/obs-tracing.jpg';
import obsAlertsImg from '../../assets/runbook/obs-alerts.jpg';
import obsConnectionsImg from '../../assets/runbook/obs-connections.jpg';
import changesImg from '../../assets/runbook/changes.jpg';
import releasesImg from '../../assets/runbook/releases.jpg';
import configOpsImg from '../../assets/runbook/config-ops.jpg';
import auditImg from '../../assets/runbook/audit.jpg';
import accessImg from '../../assets/runbook/access.jpg';

export type RunbookTabId =
  | 'arch'
  | 'listeners'
  | 'upstreams'
  | 'routes'
  | 'plugins'
  | 'containers'
  | 'etps'
  | 'tls'
  | 'llm-upstreams'
  | 'ai-keys'
  | 'obs-metrics'
  | 'obs-logs'
  | 'obs-tracing'
  | 'obs-alerts'
  | 'obs-connections'
  | 'changes'
  | 'releases'
  | 'config-ops'
  | 'audit'
  | 'access';

export type RunbookGroupId = 'overview' | 'mesh' | 'ai' | 'obs' | 'gov';

export interface RunbookGroup {
  id: RunbookGroupId;
  label: string;
  count: number;
}

export interface RunbookPillar {
  title: string;
  body: string;
}

export interface RunbookInvariant {
  label: string;
  detail: string;
}

export interface RunbookRelation {
  targetTab: RunbookTabId;
  label: string;
  direction: 'feeds' | 'depends' | 'syncs' | 'governs';
  summary: string;
}

export interface RunbookSection {
  id: RunbookTabId;
  group: RunbookGroupId;
  navLabel: string;
  title: string;
  subtitle: string;
  routeTo?: string;
  routeLabel?: string;
  diagram: string;
  diagramTitle: string;
  diagramCaption: string;
  pillars: RunbookPillar[];
  invariants: RunbookInvariant[];
  relationships: RunbookRelation[];
}

export const RUNBOOK_GROUPS: RunbookGroup[] = [
  { id: 'overview', label: 'Architecture', count: 1 },
  { id: 'mesh', label: 'Gateway Mesh', count: 7 },
  { id: 'ai', label: 'AI Gateway', count: 2 },
  { id: 'obs', label: 'Observability', count: 5 },
  { id: 'gov', label: 'Governance', count: 5 },
];

export const LEGACY_TAB_MAP: Record<string, RunbookTabId> = {
  overview: 'arch',
  ingress: 'listeners',
  routing: 'routes',
  governance: 'changes',
  operations: 'releases',
};

export const RUNBOOK_SECTIONS: RunbookSection[] = [
  {
    id: 'arch',
    group: 'overview',
    navLabel: 'Architecture',
    title: 'Velda Edge Hourglass & Autonomous Data Plane Architecture',
    subtitle: 'Separating Control Plane governance, stateless pull sync, and zero-IO per-core Rust request execution',
    routeTo: '/',
    routeLabel: 'Open Dashboard',
    diagram: archImg,
    diagramTitle: 'Flat Request Pipeline — Zero-IO Hot Path & Shadow Logistics',
    diagramCaption:
      'Every CPU core pairs a Frontline Worker executing the flat request pipeline with a SCHED_IDLE Shadow Worker that handles telemetry export, connection pre-warming, active health probes, and atomic LKG swaps off the hot path.',
    pillars: [
      {
        title: '1. Hourglass & Zero-IO Hot Path',
        body: 'Top cone (pre-bound Ingress) narrows into a razor-thin in-memory Router waist, then fans out to autonomous Upstreams, Wasm Containers, ETPs, or AI pools. velda-edge never parses JSON, reads config files, or calls the Control Plane while serving traffic.',
      },
      {
        title: '2. Frontline vs Shadow Core Pairing',
        body: 'Frontline workers execute flat, zero-coordination serving loops (<10ns local pool leases). Companion SCHED_IDLE shadow workers own active health probes, 2-second pool pre-warming, async quota ledger flushes, and batch telemetry export.',
      },
      {
        title: '3. Stateless Pull Sync & Autonomous LKG',
        body: 'velda-sync polls GET /api/v1/sync/snapshot carrying X-Velda-Config-Hash. Unchanged nodes get 304 Not Modified from an atomic RAM pointer (0 DB writes). Compiled runtime/*.bin LKG artifacts keep velda-edge serving even if the Control Plane is offline.',
      },
    ],
    invariants: [
      {
        label: 'No Dynamic Protocol Sniffing',
        detail: 'Listeners declare one of 8 canonical protocols upfront (tcp, udp, http, http3, grpc_h2, grpc_h3, etp, ai) so pipelines stay strictly isolated with zero payload inspection.',
      },
      {
        label: 'Single Ingress Header Enrichment',
        detail: 'x-forwarded-* and x-real-ip headers are finalized exactly once at downstream ingress before route matching and plugins — never duplicated in upstream pipes.',
      },
      {
        label: 'RAM-Only Secret Unsealing',
        detail: 'TLS keys, ETP credentials, container ctx.env secrets, and LLM provider keys travel inside X25519 vseal:v1 envelopes and are unsealed exclusively inside Data Plane RAM.',
      },
      {
        label: 'Upstream vs Protocol Boundary',
        detail: 'velda-upstream decides WHO and WHEN (LB, health, pool leasing); protocol crates (velda-http1/2/3, velda-grpc, velda-sock, velda-rdma) exclusively own HOW (sockets, TLS, wire codecs).',
      },
    ],
    relationships: [
      { targetTab: 'listeners', label: 'Listeners (Ingress)', direction: 'feeds', summary: 'Top cone of the Hourglass: binds NIC ports via Socket or XDP and dispatches into isolated pipelines.' },
      { targetTab: 'routes', label: 'Routes (Router Waist)', direction: 'feeds', summary: 'In-memory Radix / L4 waist mapping ingress requests to Upstreams, Wasm Containers, or ETPs.' },
      { targetTab: 'llm-upstreams', label: 'AI Gateway Plane', direction: 'feeds', summary: 'Dedicated OpenAI-compatible SSE streaming plane running alongside Traffic, Containers, and ETPs.' },
      { targetTab: 'releases', label: 'Releases & Sync', direction: 'syncs', summary: 'Compiles immutable Control Plane revisions into atomic runtime/*.bin LKG artifacts.' },
      { targetTab: 'obs-metrics', label: 'Observability Plane', direction: 'feeds', summary: 'Per-core lock-free telemetry rings drained asynchronously by Shadow Workers.' },
      { targetTab: 'changes', label: 'Governance & PRs', direction: 'governs', summary: 'All configuration mutations pass Working Draft validation, PR review, and RBAC audit.' },
    ],
  },
  {
    id: 'listeners',
    group: 'mesh',
    navLabel: 'Listeners',
    title: 'Listeners — Ingress Binding, Socket vs XDP & Protocol Isolation',
    subtitle: 'Declarative port bindings choosing kernel Socket (velda-sock) or eBPF XDP (velda-xdp) and one of 8 canonical pipelines',
    routeTo: '/listeners',
    routeLabel: 'Open Listeners',
    diagram: listenersImg,
    diagramTitle: 'Ingress Engine Selection & Declared 8-Protocol Pipeline Dispatch',
    diagramCaption:
      'Traffic enters NIC queues through either velda-sock (kernel TCP/UDP stack) or velda-xdp (pass_filter / AF_XDP kernel bypass), then dispatches straight into its declared protocol pipeline with zero dynamic sniffing.',
    pillars: [
      {
        title: 'Single Canonical Protocol Field',
        body: 'Each listener declares one flat protocol: tcp, udp, http (H1+H2), http3 (QUIC), grpc_h2, grpc_h3, etp, or ai. Transport family (TCP vs UDP) is implied directly, eliminating impossible protocol/transport combinations.',
      },
      {
        title: 'Socket Engine (velda-sock)',
        body: 'Kernel-accelerated network intake with SO_REUSEPORT per core, TCP_FASTOPEN, BBR congestion control, TCP_NOTSENT_LOWAT, and UDP GRO/GSO — battle-tested default across all cloud and bare-metal NICs.',
      },
      {
        title: 'XDP Engine (velda-xdp) & 3-Way Zero-Copy',
        body: 'Supports pass_filter (eBPF DDoS/allowlist at NIC driver before sk_buff) and af_xdp (UMEM userspace rings). Attach modes: skb | drv | hw. zero_copy_mode enforces explicit copy, strict fail-close zero_copy, or auto (with WARN fallback).',
      },
    ],
    invariants: [
      {
        label: 'No Port Collisions per Transport',
        detail: 'Two enabled listeners cannot bind the same IP:PORT on the same transport family (TCP vs UDP). HTTP/2 (TCP :443) and HTTP/3 (UDP :443) cleanly share port 443.',
      },
      {
        label: 'Mandatory TLS for QUIC',
        detail: 'http3 and grpc_h3 require tls_enabled: true and at least one active TLS profile with matching ALPN ("h3").',
      },
      {
        label: 'Explicit Streaming Ceiling',
        detail: 'streaming ([] | ["client"] | ["server"] | ["client","server"]) sets the maximum streaming capability; attached routes and upstreams must be a subset.',
      },
      {
        label: 'Fail-Closed Strict Zero-Copy',
        detail: 'Setting zero_copy_mode="zero_copy" refuses silent fallback on NIC drivers lacking XDP_ZEROCOPY so latency SLOs are never silently degraded.',
      },
    ],
    relationships: [
      { targetTab: 'tls', label: 'TLS / mTLS', direction: 'depends', summary: 'Supplies SNI certificates, ALPN lists, and client CA bundles whenever tls_enabled=true.' },
      { targetTab: 'routes', label: 'Routes', direction: 'feeds', summary: 'Routes attach to a listener_id to match Host/Path/L4 traffic and select targets.' },
      { targetTab: 'llm-upstreams', label: 'LLM Upstreams', direction: 'feeds', summary: 'AI listeners (protocol="ai") bypass HTTP routes and map exact model names straight to LLM Upstreams.' },
      { targetTab: 'etps', label: 'ETP Transports', direction: 'feeds', summary: 'Direct protocol="etp" listeners bridge L4 connections into ETP registry backends; AI listeners require a Quota ETP.' },
      { targetTab: 'obs-tracing', label: 'Tracing', direction: 'feeds', summary: 'Per-listener telemetry_sampling.rate controls W3C traceparent head-based sampling.' },
    ],
  },
  {
    id: 'upstreams',
    group: 'mesh',
    navLabel: 'Upstreams',
    title: 'Upstreams — 4-Stage Topology, Health, Load Balancing & Per-Core Pools',
    subtitle: 'Protocol-blind lifecycle engine coordinating discovery, passive/active health, zero-alloc LB, and sharded connection pools',
    routeTo: '/upstreams',
    routeLabel: 'Open Upstreams',
    diagram: upstreamsImg,
    diagramTitle: '4-Stage Autonomous Upstream Pipeline & Shadow Pre-Warm Loop',
    diagramCaption:
      'velda-discovery resolves targets, velda-upstream tracks health and circuit-breaking, velda-lb picks an endpoint in O(1) without allocations, and velda-connection-pool leases a warm local-core handle in <10ns.',
    pillars: [
      {
        title: 'Strict Lifecycle vs Mechanics Split',
        body: 'velda-upstream is 100% protocol-blind: zero socket syscalls, zero setsockopt, zero TLS handshakes. Protocol connectors (http1, http2, http3, grpc_h2, grpc_h3, tcp, udp, rdma) supply opaque handles.',
      },
      {
        title: 'Per-Core Sharded Pool (<10ns Lease)',
        body: 'Each Frontline worker leases exclusively from its own core shard with zero cross-core lock contention. Shadow workers replenish warm connections every 2s via prewarm_lane().',
      },
      {
        title: 'Dual Passive + Active Health Checks',
        body: 'Passive checks eject failing endpoints immediately on live transport errors or 5xx bursts; Shadow active probes (HTTP/TCP) verify recovery before re-admitting endpoints into rotation.',
      },
    ],
    invariants: [
      {
        label: 'Canonical Endpoint Vocabulary',
        detail: 'Endpoint strictly means a physical backend target { address: "IP:PORT", weight: 1..65535 } — never a listener or route path.',
      },
      {
        label: 'Protocol Compatibility Validation',
        detail: 'Control Plane & Rust validator enforce listener-to-upstream compatibility (e.g., http/http3 ↔ http1/2/3, grpc_h2/h3 ↔ grpc_h2/h3, tcp ↔ tcp, udp ↔ udp).',
      },
      {
        label: 'Explicit Full Sub-Blocks',
        detail: 'timeouts, pool, health_check (both passive and active), and L7 buffer blocks must be explicitly declared — zero hidden defaults in production.',
      },
      {
        label: 'Zero DNS I/O on Hot Path',
        detail: 'mode="dns" resolves A/AAAA records asynchronously in background discovery workers with LKG cache resilience if upstream DNS fails.',
      },
    ],
    relationships: [
      { targetTab: 'routes', label: 'Routes', direction: 'depends', summary: 'L7/L4 routes reference upstream_id (as well as canary and request_mirror plugins).' },
      { targetTab: 'tls', label: 'Upstream TLS', direction: 'depends', summary: 'Re-encrypts backend connections with custom CA verification, SNI override, or mTLS client certificates.' },
      { targetTab: 'plugins', label: 'Plugins', direction: 'depends', summary: 'Canary traffic splits and request mirroring target secondary upstreams during pre_upstream.' },
      { targetTab: 'obs-metrics', label: 'Metrics', direction: 'feeds', summary: 'Exports velda_pool_lease_hits_total, active streams, and per-endpoint health transitions.' },
      { targetTab: 'llm-upstreams', label: 'LLM Upstreams', direction: 'syncs', summary: 'AI inference pools live in a dedicated LLM Upstreams table with KV-cache Maglev and TTFT semantics.' },
    ],
  },
  {
    id: 'routes',
    group: 'mesh',
    navLabel: 'Routes',
    title: 'Routes — Razor-Thin In-Memory Radix Waist & Multi-Target Dispatch',
    subtitle: 'Zero-allocation L7 and L4 request matching dispatching to Upstreams, Wasm Containers, or ETP services',
    routeTo: '/routes',
    routeLabel: 'Open Routes',
    diagram: routesImg,
    diagramTitle: 'In-Memory Router Waist — L7/L4 Match & 3 Target Dispatch Paths',
    diagramCaption:
      'Compiled into an immutable in-memory Radix tree per listener, Routes match Host, Path, Method, Headers, or L4 protocol, execute ordered plugin hooks, and dispatch to an Upstream pool, a Wasm Container, or an ETP service.',
    pillars: [
      {
        title: 'Deterministic L7 & L4 Matching',
        body: 'Exact path beats longest path_prefix; exact host beats wildcard host (*.example.com); method and header matchers refine selection with O(path_len) lookup and zero heap allocations.',
      },
      {
        title: 'Three First-Class Target Types',
        body: 'Routes cleanly unify edge execution by dispatching to target.type = upstream (backend pool), container (stateless .wasm JIT sandbox), or etp (direct external transport invocation).',
      },
      {
        title: 'Per-Route Phased Plugin Chains',
        body: 'Each route binds explicit ordered plugin ID lists for pre_route, pre_upstream, and post_response phases, keeping request behavior completely visible in one flat entity.',
      },
    ],
    invariants: [
      {
        label: 'HTTP vs gRPC Strict Isolation',
        detail: 'HTTP listeners only evaluate HttpRouter routes; gRPC listeners (grpc_h2 / grpc_h3) only evaluate GrpcRouter routes — zero cross-protocol leakage.',
      },
      {
        label: 'Compile-Time Cross-Domain Validation',
        detail: 'Every listener_id, target ID (upstream/container/etp), and plugin ID is cross-validated during Draft validation and PR pre-flight before a release can publish.',
      },
      {
        label: 'Mandatory Explicit Timeouts',
        detail: 'Every route declares downstream_idle_ms (> 0) and optional upstream_response_ms to prevent slowloris or hung connections from exhausting worker descriptors.',
      },
      {
        label: 'No Background Plugins on Routes',
        detail: 'Background plugins (log_exporter, metrics_exporter, trace_exporter, health_probe) run globally on Shadow Workers and are rejected if attached to route.plugins.',
      },
    ],
    relationships: [
      { targetTab: 'listeners', label: 'Listeners', direction: 'depends', summary: 'Every route binds to a specific listener_id and inherits its protocol & streaming ceiling.' },
      { targetTab: 'upstreams', label: 'Upstreams', direction: 'feeds', summary: 'Primary backend pool target for L7 HTTP/gRPC and L4 TCP/UDP forwarding.' },
      { targetTab: 'containers', label: 'Containers', direction: 'feeds', summary: 'Executes stateless .wasm edge functions directly inside the Data Plane when target.type="container".' },
      { targetTab: 'etps', label: 'ETP Transports', direction: 'feeds', summary: 'Dispatches directly to configured external infrastructure targets when target.type="etp".' },
      { targetTab: 'plugins', label: 'Plugins', direction: 'depends', summary: 'Executes ordered pre_route, pre_upstream, and post_response hooks around target invocation.' },
    ],
  },
  {
    id: 'plugins',
    group: 'mesh',
    navLabel: 'Plugins',
    title: 'Plugins — 33 Built-In Zero-Alloc Hooks Across 4 Execution Phases',
    subtitle: 'Deterministic request/response interception with constrained Action::{Continue, Respond, Reject} authority',
    routeTo: '/plugins',
    routeLabel: 'Open Plugins',
    diagram: pluginsImg,
    diagramTitle: '4-Phase Plugin Lifecycle & Constrained Hook Actions',
    diagramCaption:
      'Hot-path plugins run deterministically in pre_route, pre_upstream, and post_response with strictly bounded Action outcomes; global background plugins execute off-hot-path on SCHED_IDLE Shadow Workers via ETPs.',
    pillars: [
      {
        title: 'Strict Phase Separation',
        body: 'pre_route defends before routing (IP filter, WAF, URI limits, HTTPS redirect); pre_upstream enforces Auth, Rate Limit, Cache, and Rewrites; post_response hardens headers, compresses, and masks responses.',
      },
      {
        title: 'Constrained Hook Authority',
        body: 'Hot-path hooks can only return Action::Continue, Action::Respond (e.g. cache hit / CORS preflight), or Action::Reject (401/403/429). They never mutate routing tables or own sockets.',
      },
      {
        title: 'Async Background Telemetry & Probes',
        body: 'metrics_exporter, log_exporter, trace_exporter, and health_probe run asynchronously on Shadow Workers so external sinks (Loki, OTLP, Kafka, S3) never add tail latency to live requests.',
      },
    ],
    invariants: [
      {
        label: 'Raw Pre-Normalized WAF Inspection',
        detail: 'waf_lite inspects raw URI bytes across H1/H2/H3 before path normalization so ../ traversal payloads cannot bypass security filters.',
      },
      {
        label: 'Identical CP & Rust Bounds Checks',
        detail: 'resource_limit, cors, https_redirect, jwt_auth, ip_filter, and csrf enforce identical validation bounds in Go Control Plane and Rust compiler.',
      },
      {
        label: 'Encrypted Plugin Secrets',
        detail: 'HMAC keys, JWT verification secrets, OAuth client secrets, and webhook tokens inside plugin config are AES-256-GCM encrypted in DB and vseal:v1 sealed for DP RAM.',
      },
    ],
    relationships: [
      { targetTab: 'routes', label: 'Routes', direction: 'depends', summary: 'Routes attach pre_route, pre_upstream, and post_response plugin IDs in explicit execution order.' },
      { targetTab: 'etps', label: 'ETP Transports', direction: 'depends', summary: 'Distributed rate_limit, response_cache, jwt_auth (external), and background exporters delegate I/O to pooled ETPs.' },
      { targetTab: 'obs-metrics', label: 'Metrics', direction: 'feeds', summary: 'metrics_exporter plugin exposes /metrics pull endpoints and pushes telemetry to Prometheus/OTLP.' },
      { targetTab: 'obs-logs', label: 'Logs', direction: 'feeds', summary: 'log_exporter plugin drains per-core TelemetryRecord rings to Loki, ClickHouse, Kafka, or S3.' },
      { targetTab: 'obs-tracing', label: 'Tracing', direction: 'feeds', summary: 'trace_exporter plugin batches sampled spans over OTLP gRPC/HTTP to Tempo or Jaeger.' },
    ],
  },
  {
    id: 'containers',
    group: 'mesh',
    navLabel: 'Containers',
    title: 'Containers — Stateless Edge Wasm JIT Runtime & Hardware Sandbox',
    subtitle: 'Native x86-64 JIT execution with MMU guard-page memory defense, per-core Arena, sealed ctx.env, and scale-to-zero',
    routeTo: '/containers',
    routeLabel: 'Open Containers',
    diagram: containersImg,
    diagramTitle: 'Per-Core Wasm JIT Sandbox — Hardware Guard Pages & ETP Allowlist',
    diagramCaption:
      'Compiled to native machine code at snapshot load, each container runs inside a per-core linear Arena fenced by OS MMU guard pages, accessing only allowlisted ETPs and RAM-unsealed ctx.env secrets.',
    pillars: [
      {
        title: 'Native x86-64 JIT & Shared-Clock Scale-to-Zero',
        body: 'Wasm modules compile ahead of serving into native machine code. Idle instances reclaim memory automatically on a shared per-core coarse clock with zero extra background timer threads.',
      },
      {
        title: 'Mathematical & Hardware MMU Defense',
        body: 'Linear memory arenas are bounded by unmapped OS MMU guard pages (PROT_NONE) plus static bounds verification — any out-of-bounds machine instruction traps immediately in hardware without escaping the sandbox.',
      },
      {
        title: 'Zero-Leak Secrets & Explicit ETP Allowlist',
        body: 'ctx.env secrets are write-only (never returned to UI or API reads) and unsealed strictly in Data Plane RAM. Network access is deny-by-default: containers can only invoke IDs declared in allowed_etps.',
      },
    ],
    invariants: [
      {
        label: 'Write-Only Sealed Environment Secrets',
        detail: 'Secret env entries are encrypted at rest in CP, sealed into vseal:v1 for Data Plane RAM, and strictly omitted/masked from all UI and API GET responses.',
      },
      {
        label: 'Multi-Container Per-Core Isolation',
        detail: 'Multiple containers share a CPU core safely via isolated container IDs and dedicated per-instance linear memory arenas — a trap in one container never affects sibling containers or traffic.',
      },
      {
        label: 'Full Container Observability',
        detail: 'Exports complete per-container Prometheus metrics: invocations, duration histograms, memory arena bytes, trap counts, ETP call latency, and scale-to-zero evictions.',
      },
    ],
    relationships: [
      { targetTab: 'routes', label: 'Routes', direction: 'depends', summary: 'L7 routes invoke containers directly when target.type="container" and container_id matches.' },
      { targetTab: 'etps', label: 'ETP Transports', direction: 'depends', summary: 'Containers perform external DB/cache/HTTP/Kafka calls exclusively through their explicit allowed_etps list.' },
      { targetTab: 'obs-metrics', label: 'Metrics', direction: 'feeds', summary: 'Publishes full per-container invocation, latency, memory, and hardware trap telemetry.' },
      { targetTab: 'changes', label: 'Change Requests', direction: 'governs', summary: 'Wasm binary uploads, env updates, and ETP allowlist edits flow through Working Draft & PR review.' },
    ],
  },
  {
    id: 'etps',
    group: 'mesh',
    navLabel: 'ETP Transports',
    title: 'ETP Transports — 44 Pooled External Protocol Connectors',
    subtitle: 'Centralized, zero-alloc registry connecting Velda Edge to caches, databases, log sinks, queues, cloud storage, and FaaS',
    routeTo: '/etps',
    routeLabel: 'Open ETP Transports',
    diagram: etpsImg,
    diagramTitle: 'Centralized ETP Registry Serving Plugins, Containers, AI & L4 Listeners',
    diagramCaption:
      'velda-etp maintains pooled, TLS-secured connectors for 44 external protocols so Plugins, Wasm Containers, AI Gateway Quota Ledgers, and Direct ETP Listeners reuse connections without per-request handshakes.',
    pillars: [
      {
        title: 'One Registry, Four Platform Consumers',
        body: 'Define a Valkey, PostgreSQL, Loki, Kafka, S3, or OTLP connector once and reuse it across distributed Plugins, Wasm Container allowlists, AI Gateway quota ledgers, and Direct ETP Listeners.',
      },
      {
        title: 'X25519 vseal:v1 Credential Protection',
        body: 'Passwords, API tokens, AWS/GCP keys, and TLS client keys are AES-256-GCM encrypted in Control Plane DB, X25519 sealed into snapshots, and unsealed strictly inside velda-edge RAM.',
      },
      {
        title: 'Per-Protocol Native Drivers & Connection Pools',
        body: 'Each ETP runs a native Rust protocol driver (RESP3, PostgreSQL wire, Kafka binary, ClickHouse HTTP, OTLP Protobuf, S3 SigV4) with configurable prewarm, connect timeout, and idle eviction.',
      },
    ],
    invariants: [
      {
        label: 'No Hot-Path Blocking on Background ETPs',
        detail: 'Observability and AI quota sync ETPs run asynchronously on Shadow Workers so downstream latency stays immune to external storage hiccups.',
      },
      {
        label: 'Mandatory AI Quota Ledger Support',
        detail: 'AI Gateway listeners require an enabled storage-capable ETP (e.g. Valkey, Redis, PostgreSQL) as the authoritative distributed token quota ledger.',
      },
      {
        label: 'Strict Reference Integrity',
        detail: 'Deleting or disabling an ETP referenced by an active Plugin, Container allowlist, Route, or AI Listener is blocked by Pre-flight validation.',
      },
    ],
    relationships: [
      { targetTab: 'plugins', label: 'Plugins', direction: 'feeds', summary: 'Powers distributed rate_limit, response_cache, external jwt_auth, and all background telemetry exporters.' },
      { targetTab: 'containers', label: 'Containers', direction: 'feeds', summary: 'Exposes allowlisted external databases, caches, and queues to stateless .wasm functions via ctx.etp.' },
      { targetTab: 'ai-keys', label: 'AI Keys & Quota', direction: 'feeds', summary: 'Acts as the mandatory persistent distributed token quota ledger for 5h and 7d AI key limits.' },
      { targetTab: 'listeners', label: 'Direct ETP Listeners', direction: 'depends', summary: 'Listeners with protocol="etp" bridge client traffic directly onto an ETP backend.' },
      { targetTab: 'obs-logs', label: 'Logs & Tracing', direction: 'feeds', summary: 'Delivers batched logs and OTLP traces to Loki, ClickHouse, Tempo, Kafka, and S3.' },
    ],
  },
  {
    id: 'tls',
    group: 'mesh',
    navLabel: 'TLS / mTLS',
    title: 'TLS / mTLS — Zero-Plaintext Envelope Encryption & Edge Termination',
    subtitle: 'SNI certificate management, ALPN negotiation (h3/h2/http/1.1), mutual TLS client verification, and automated expiry telemetry',
    routeTo: '/tls',
    routeLabel: 'Open TLS / mTLS',
    diagram: tlsImg,
    diagramTitle: 'End-to-End Secret Envelope Sealing & Edge TLS/mTLS Lifecycle',
    diagramCaption:
      'Private keys stay encrypted at rest in Control Plane DB (AES-256-GCM), travel across snapshots inside X25519 vseal:v1 envelopes, and unseal exclusively inside velda-tls RAM for atomic zero-downtime cert swaps.',
    pillars: [
      {
        title: 'SNI Auto-Extraction & ALPN Control',
        body: 'Uploading cert_pem automatically parses X.509 SANs, CN, issuer, and NotAfter. Configure explicit protocol versions (tls1.3, tls1.2) and ALPN priority (["h3", "h2", "http/1.1"]).',
      },
      {
        title: 'Mutual TLS (mTLS) Zero-Trust Ingress',
        body: 'Attach a client_ca_pem bundle to enforce mandatory client certificate verification on matching SNI domains for partner APIs, internal meshes, and zero-trust edge endpoints.',
      },
      {
        title: 'Proactive Expiry Monitoring & Atomic Rotation',
        body: 'Control Plane computes cert_info health (valid / expiring_soon / critical / expired) and exports velda_cp_tls_cert_expiry_seconds to Prometheus. Rotating a cert hot-swaps in RAM without dropping active connections.',
      },
    ],
    invariants: [
      {
        label: 'Zero Duplicate SNIs',
        detail: 'Two enabled TLS profiles cannot claim the same SNI hostname — rejected during Pre-flight validation.',
      },
      {
        label: 'Masked Private Keys Everywhere',
        detail: 'key_pem is never returned in plaintext via API, PR diffs, or JSON exports (always masked as ••••••••).',
      },
      {
        label: 'Upstream TLS Independence',
        detail: 'Downstream Listener TLS termination is completely decoupled from Upstream TLS re-encryption, allowing TLS-to-plain, plain-to-TLS, or full end-to-end mTLS.',
      },
    ],
    relationships: [
      { targetTab: 'listeners', label: 'Listeners', direction: 'feeds', summary: 'Every listener with tls_enabled=true (including mandatory QUIC http3/grpc_h3) terminates TLS using active SNI profiles.' },
      { targetTab: 'upstreams', label: 'Upstreams', direction: 'syncs', summary: 'Upstreams configure optional backend TLS/mTLS (ca_cert_pem, client_cert_pem, SNI override) for re-encryption.' },
      { targetTab: 'obs-alerts', label: 'Alerts', direction: 'feeds', summary: 'Seeded alert rules fire automatically when velda_cp_tls_cert_expiry_seconds drops below 14d or 7d.' },
      { targetTab: 'releases', label: 'Releases & Sync', direction: 'governs', summary: 'Certificate rotations publish as immutable revisions and swap atomically on velda-edge via ArcSwap.' },
    ],
  },
  {
    id: 'llm-upstreams',
    group: 'ai',
    navLabel: 'LLM Upstreams',
    title: 'LLM Upstreams — OpenAI-Compatible Inference Pools & KV-Cache Affinity',
    subtitle: 'Dedicated AI backend pools for vLLM, SGLang, TensorRT-LLM, and cloud providers over HTTP/1.1, HTTP/2, or RDMA',
    routeTo: '/ai/upstreams',
    routeLabel: 'Open LLM Upstreams',
    diagram: llmUpstreamsImg,
    diagramTitle: 'Dedicated AI Gateway Pipeline — Exact Model Map & KV-Cache Maglev Affinity',
    diagramCaption:
      'AI Listeners dispatch directly to velda-ai (bypassing HTTP routes), match exact model names with zero silent fallback, hash prompt prefixes with Maglev for GPU KV-cache reuse, and stream SSE responses with TTFT protection.',
    pillars: [
      {
        title: 'Dedicated OpenAI-Compatible Plane',
        body: 'Runs strictly on protocol="ai" listeners completely isolated from REST/HTTP traffic. Mandates streaming=true SSE responses to minimize memory footprint and expose real-time TTFT.',
      },
      {
        title: 'Exact Model Mapping — Zero Silent Fallback',
        body: 'No model aliases and no surprise model substitution. Each AI listener maps exact model IDs to dedicated LLM Upstream pools; unmapped or unhealthy models fail closed cleanly with 503 model_unavailable.',
      },
      {
        title: 'KV-Cache Maglev Affinity & Multi-Transport',
        body: 'Optional Maglev consistent hashing on prompt prefixes routes multi-turn conversations and shared system prompts to the same vLLM/SGLang GPU replica, slashing prefill latency. Supports HTTP/1.1, HTTP/2, and RoCEv2 RDMA.',
      },
    ],
    invariants: [
      {
        label: 'Write-Only DP-Sealed Provider Keys',
        detail: 'Upstream provider Bearer api_key is write-only, AES-256-GCM encrypted in DB, X25519 vseal:v1 sealed in snapshots, and never returned to UI.',
      },
      {
        label: 'TTFT & Max In-Flight GPU Guards',
        detail: 'ttft_timeout_ms aborts stalled inference prefill promptly; max_in_flight_per_endpoint prevents GPU batch OOM cascades.',
      },
      {
        label: 'Dedicated LLM Table Isolation',
        detail: 'LLM Upstreams are stored in a dedicated table separate from standard Gateway Mesh Upstreams so inference policies never pollute L4/L7 proxy configs.',
      },
    ],
    relationships: [
      { targetTab: 'listeners', label: 'AI Listeners', direction: 'depends', summary: 'Listeners with protocol="ai" bind exact model names to LLM Upstream pool IDs.' },
      { targetTab: 'ai-keys', label: 'AI Keys', direction: 'depends', summary: 'Client AI keys authorize access to specific model names and enforce token quotas before dispatch.' },
      { targetTab: 'obs-metrics', label: 'Metrics', direction: 'feeds', summary: 'Exports TTFT histograms, tokens/sec, KV-cache affinity routing stats, and in-flight stream counts.' },
      { targetTab: 'changes', label: 'Change Requests', direction: 'governs', summary: 'Adding GPU nodes, toggling KV-cache affinity, or rotating provider keys goes through PR review.' },
    ],
  },
  {
    id: 'ai-keys',
    group: 'ai',
    navLabel: 'AI Keys',
    title: 'AI Keys — Client Identity, Fail-Closed Model Scope & Micro-Sliced Token Quotas',
    subtitle: 'Data Plane vda_... Bearer keys isolated from Control Plane API tokens with per-core zero-lock 5h/7d token budgets',
    routeTo: '/ai/keys',
    routeLabel: 'Open AI Keys',
    diagram: aiKeysImg,
    diagramTitle: 'SHA-256 Key Auth, Fail-Closed Model Scope & Micro-Sliced ETP Quota Sync',
    diagramCaption:
      'Frontline workers authenticate vda_... keys via RAM SHA-256 lookup and deduct tokens from lock-free per-core micro-quota slices (up to 5% overdraft); Shadow Workers asynchronously sync batches with the mandatory Quota ETP ledger.',
    pillars: [
      {
        title: 'Strict Isolation from Control Plane API Keys',
        body: 'AI Keys (vda_...) exist purely for Data Plane LLM inference authentication and quota accounting. They carry zero Control Plane RBAC permissions and can never administer Velda Edge.',
      },
      {
        title: 'Fail-Closed Model Scope',
        body: 'When full_access is off and allowed_models is empty, the key blocks ALL models (403 Forbidden). Explicit allowlists guarantee new models are never accidentally exposed.',
      },
      {
        title: 'Per-Core Micro-Sliced 5h & 7d Quotas',
        body: 'To eliminate cross-core lock contention and hot-path Redis RTTs, Shadow Workers pull token quota batches from the mandatory ETP ledger and micro-slice them per core (with bounded 5% in-flight overdraft).',
      },
    ],
    invariants: [
      {
        label: 'Limit 0 vs Remaining 0 Semantics',
        detail: '0 in limit_5h_tokens / limit_7d_tokens means UNLIMITED. Once a positive limit is set, 0 remaining tokens fails closed immediately with HTTP 429.',
      },
      {
        label: 'Mandatory External Quota ETP (No Local-Only Mode)',
        detail: 'Local per-core counters are strictly a micro-slice cache. A durable ETP ledger (Valkey/Redis/PostgreSQL) is mandatory; if unreachable once local slices drain, requests fail closed.',
      },
      {
        label: 'One-Time Secret Reveal + SHA-256 RAM Lookup',
        detail: 'The plaintext vda_... token is displayed exactly once upon issuance. Only its SHA-256 digest is persisted and compiled into the Data Plane snapshot.',
      },
    ],
    relationships: [
      { targetTab: 'llm-upstreams', label: 'LLM Upstreams', direction: 'feeds', summary: 'Authorizes exact model names served by mapped LLM Upstreams on AI Listeners.' },
      { targetTab: 'etps', label: 'Quota ETP Ledger', direction: 'depends', summary: 'Mandatory backing store (Valkey, Redis, Postgres) synchronized asynchronously by Shadow Workers.' },
      { targetTab: 'listeners', label: 'AI Listeners', direction: 'depends', summary: 'AI Listeners bind quota_etp_id and enforce AI Key authentication on every inference call.' },
      { targetTab: 'access', label: 'Access & RBAC', direction: 'governs', summary: 'Control Plane RBAC governs who can issue/revoke AI Keys, while AI Keys themselves stay strictly isolated from CP auth.' },
    ],
  },
  {
    id: 'obs-metrics',
    group: 'obs',
    navLabel: 'Metrics',
    title: 'Metrics — Lock-Free Per-Core Telemetry & PromQL Console',
    subtitle: 'Zero-contention per-core counters and histograms aggregated off-hot-path for Prometheus, VictoriaMetrics, and Console charts',
    routeTo: '/obs/metrics',
    routeLabel: 'Open Metrics',
    diagram: obsMetricsImg,
    diagramTitle: 'Per-Core Lock-Free Metric Counters to PromQL Console & Alerts',
    diagramCaption:
      'Frontline workers increment cache-line-isolated per-core counters indexed by PipeKind LUT with zero atomics contention; Shadow Workers roll up series for /metrics scrape or OTLP push, queried by Console via Observability Connections.',
    pillars: [
      {
        title: 'Zero Multi-Core Cache-Line Contention',
        body: 'Hot-path metric increments write strictly to thread-local per-core arrays without shared atomic RMW ping-pong across CPU sockets, keeping L1/L2 cache lines hot for request payloads.',
      },
      {
        title: 'Dual Pull (/metrics) & Push (OTLP/StatsD) Export',
        body: 'Control Plane exposes native /metrics on :8080 and :8443; velda-edge exposes Data Plane metrics via the global metrics_exporter background plugin (Prometheus pull or OTLP/Datadog ETP push).',
      },
      {
        title: 'Full Platform Coverage',
        body: 'Covers HTTP/gRPC/L4 RPS & latency quantiles, XDP drop/RX rates, upstream pool lease hit ratios, Wasm container invocations/traps, AI TTFT & token throughput, and TLS certificate expiry.',
      },
    ],
    invariants: [
      {
        label: 'Bounded Cardinality via PipeKind LUT',
        detail: 'Static lookup tables and bounded label sets prevent unbounded metric cardinality explosions under DDoS or random URL scans.',
      },
      {
        label: 'Internal-Only /metrics Exposure',
        detail: 'Always firewall :8080/metrics, :8443/metrics, and Data Plane :9100/metrics to internal Prometheus scrapers or enable bearer/mTLS auth on metrics_exporter.',
      },
    ],
    relationships: [
      { targetTab: 'obs-connections', label: 'Obs Connections', direction: 'depends', summary: 'Console Metrics executes PromQL queries through a configured Prometheus or VictoriaMetrics Connection.' },
      { targetTab: 'plugins', label: 'metrics_exporter', direction: 'depends', summary: 'Global background plugin on Shadow Workers that exposes Data Plane /metrics or pushes OTLP.' },
      { targetTab: 'obs-alerts', label: 'Alerts', direction: 'feeds', summary: 'Alert rules evaluate live PromQL expressions against the same Metrics Connection.' },
      { targetTab: 'containers', label: 'Containers & AI', direction: 'depends', summary: 'Collects dedicated per-container JIT/trap metrics and AI Gateway TTFT/token counters.' },
    ],
  },
  {
    id: 'obs-logs',
    group: 'obs',
    navLabel: 'Logs',
    title: 'Logs — Zero-Alloc TelemetryRecord Ring Buffer & LogQL Explorer',
    subtitle: 'Fixed-size per-core SPSC log rings drained by Shadow Workers to Loki, ClickHouse, Kafka, S3/R2, or Syslog',
    routeTo: '/obs/logs',
    routeLabel: 'Open Logs',
    diagram: obsLogsImg,
    diagramTitle: 'Zero-Alloc SPSC Access Log Ring Buffer & Multi-Sink Export',
    diagramCaption:
      'Requests emit fixed-size TelemetryRecord structs into a per-core SPSC ring buffer (zero heap allocation on hot path). Shadow Workers format and batch records to Loki/ClickHouse/Kafka/S3, searchable in Console Logs via LogQL.',
    pillars: [
      {
        title: 'Fixed-Size SPSC Ring with Drop-Oldest Backpressure',
        body: 'Frontline workers write structured access telemetry into pre-allocated per-core ring slots in nanoseconds. If external log sinks stall, drop-oldest backpressure protects request serving latency.',
      },
      {
        title: 'Multi-Format Batch Export',
        body: 'Shadow log_exporter supports JSON, Protobuf (Loki/OTLP), NDJSON, and compact text formats with configurable flush_interval_ms and max_batch_size across multiple simultaneous targets.',
      },
      {
        title: 'Trace-Correlated LogQL Investigation',
        body: 'Every access log record includes W3C trace_id, listener_id, route_id, upstream endpoint, wire protocol, and status — enabling one-click jumps between Console Logs and Tracing waterfalls.',
      },
    ],
    invariants: [
      {
        label: 'Never Block Serving on Log Sinks',
        detail: 'All network formatting, gzip/snappy compression, and HTTP/TCP retries happen strictly inside Shadow Workers.',
      },
      {
        label: 'Zero Secret Logging',
        detail: 'Authorization headers, AI keys, cookies, and sealed env payloads are excluded or masked before serialization.',
      },
    ],
    relationships: [
      { targetTab: 'obs-connections', label: 'Obs Connections', direction: 'depends', summary: 'Console Logs queries Loki or ClickHouse backends through a registered Observability Connection.' },
      { targetTab: 'plugins', label: 'log_exporter', direction: 'depends', summary: 'Global background plugin configuring target ETPs, wire format, and batching intervals.' },
      { targetTab: 'etps', label: 'ETP Transports', direction: 'depends', summary: 'Provides pooled Loki, ClickHouse, Kafka, S3/R2, Datadog, and Syslog connectors.' },
      { targetTab: 'obs-tracing', label: 'Tracing', direction: 'syncs', summary: 'Shared trace_id links access log lines directly to full distributed span waterfalls.' },
      { targetTab: 'obs-alerts', label: 'Alerts', direction: 'feeds', summary: 'Log-based alert rules trigger on error rate spikes or critical patterns in Loki/ClickHouse.' },
    ],
  },
  {
    id: 'obs-tracing',
    group: 'obs',
    navLabel: 'Tracing',
    title: 'Tracing — W3C Trace Context Propagation & Span Waterfall',
    subtitle: 'Per-listener head-based sampling with zero-overhead unsampled paths and OTLP batch export to Tempo / Jaeger',
    routeTo: '/obs/tracing',
    routeLabel: 'Open Tracing',
    diagram: obsTracingImg,
    diagramTitle: 'Per-Listener Trace Sampling, Upstream W3C Propagation & OTLP Export',
    diagramCaption:
      'Each L7/AI listener evaluates telemetry_sampling.rate on arrival, records Ingress → Plugin → Upstream/Wasm/AI spans, propagates W3C traceparent/tracestate downstream to backends, and exports OTLP batches via Shadow Workers.',
    pillars: [
      {
        title: 'Explicit Per-Listener Sampling Rate',
        body: 'Set telemetry_sampling.rate (0.0 to 1.0) individually per listener — e.g., 1.0 on staging or sensitive payment listeners and 0.01 on high-RPS edge ports. Unsampled requests incur near-zero overhead.',
      },
      {
        title: 'End-to-End W3C Context Propagation',
        body: 'Extracts incoming W3C traceparent / tracestate headers or mints a new 128-bit trace ID, then forwards updated child span context to Upstreams, Wasm Containers, and LLM backends.',
      },
      {
        title: 'Console Latency Waterfall',
        body: 'Inspect exact microsecond breakdowns across TLS handshake, pre_route/pre_upstream plugins, pool lease, upstream TTFB/TTFT, and post_response compression directly inside Console Tracing.',
      },
    ],
    invariants: [
      {
        label: 'Omitted on Raw L4 TCP/UDP Listeners',
        detail: 'L4 tcp and udp listeners have no L7 headers to carry W3C traceparent and cleanly omit telemetry_sampling.',
      },
      {
        label: 'Async OTLP Protobuf Batching',
        detail: 'Completed spans enqueue to a bounded ring drained by Shadow trace_exporter over OTLP gRPC or HTTP Protobuf.',
      },
    ],
    relationships: [
      { targetTab: 'listeners', label: 'Listeners', direction: 'depends', summary: 'Declares telemetry_sampling.rate controlling which requests generate distributed spans.' },
      { targetTab: 'plugins', label: 'trace_exporter', direction: 'depends', summary: 'Global background plugin batching spans to OTLP endpoints.' },
      { targetTab: 'obs-connections', label: 'Obs Connections', direction: 'depends', summary: 'Console Tracing queries Grafana Tempo or Jaeger via an Observability Connection.' },
      { targetTab: 'obs-logs', label: 'Logs', direction: 'syncs', summary: 'Every sampled trace_id correlates directly with structured access logs.' },
    ],
  },
  {
    id: 'obs-alerts',
    group: 'obs',
    navLabel: 'Alerts',
    title: 'Alerts — Seeded & Custom Rules, State Machine & Incident Dispatch',
    subtitle: 'Proactive threshold evaluation over Metrics and Logs Connections with hysteresis, cooldowns, and external notifications',
    routeTo: '/obs/alerts',
    routeLabel: 'Open Alerts',
    diagram: obsAlertsImg,
    diagramTitle: 'Alert Rule Evaluation State Machine & Multi-Channel Dispatch',
    diagramCaption:
      'Control Plane evaluates seeded and custom alert rules against configured Metrics/Logs Connections, transitions states cleanly (Normal → Pending → Firing → Resolved), and dispatches webhooks, Slack, PagerDuty, or Email alerts.',
    pillars: [
      {
        title: 'Built-In Production Seeded Rules',
        body: 'Ships ready with critical edge rules covering TLS certificate expiry (<14d / <7d), 5xx spike ratio, P99 latency breach, Control Plane sync errors, and upstream endpoint health loss.',
      },
      {
        title: 'Hysteresis & Anti-Flap Controls',
        body: 'for_duration_secs prevents transient 1-second blips from paging on-call; cooldown_secs and silence windows suppress duplicate alert storms during active mitigation.',
      },
      {
        title: 'Multi-Channel Incident Routing',
        body: 'Route critical vs warning alerts to Console Alerts feed, signed HTTPS Webhooks, Slack, PagerDuty, or SMTP email channels with direct deep links into affected Metrics/Logs.',
      },
    ],
    invariants: [
      {
        label: 'Control Plane Evaluates — Data Plane Stays Pure',
        detail: 'Alert evaluation runs strictly inside the Control Plane against Observability Connections so velda-edge hot paths never run query engines.',
      },
      {
        label: 'Audit Trail on Rule Changes',
        detail: 'Creating, silencing, acknowledging, or modifying alert rules and notification channels records immutable Audit Log entries.',
      },
    ],
    relationships: [
      { targetTab: 'obs-connections', label: 'Obs Connections', direction: 'depends', summary: 'Alert rules execute queries against registered Prometheus, VictoriaMetrics, Loki, or ClickHouse Connections.' },
      { targetTab: 'obs-metrics', label: 'Metrics', direction: 'depends', summary: 'Uses PromQL expressions over Data Plane and Control Plane metrics.' },
      { targetTab: 'obs-logs', label: 'Logs', direction: 'depends', summary: 'Evaluates log error rate and pattern match queries.' },
      { targetTab: 'tls', label: 'TLS Expiry', direction: 'depends', summary: 'Monitors velda_cp_tls_cert_expiry_seconds to catch expiring certs before outages.' },
      { targetTab: 'audit', label: 'Audit Logs', direction: 'feeds', summary: 'Logs every rule edit, acknowledge, silence, and channel update.' },
    ],
  },
  {
    id: 'obs-connections',
    group: 'obs',
    navLabel: 'Connections',
    title: 'Observability Connections — Encrypted Query Proxy Registry',
    subtitle: 'Centralized Control Plane proxy credentials powering Console Metrics, Logs, Tracing, and Alerts without exposing backend secrets to browsers',
    routeTo: '/obs/connections',
    routeLabel: 'Open Connections',
    diagram: obsConnectionsImg,
    diagramTitle: 'Control Plane Observability Query Proxy & Encrypted Credential Store',
    diagramCaption:
      'Console never talks directly to internal Prometheus, Loki, Tempo, or ClickHouse APIs. Control Plane proxies every query server-side using AES-256-GCM encrypted credentials and enforces RBAC per domain.',
    pillars: [
      {
        title: 'Zero Browser Exposure of Backend Credentials',
        body: 'Bearer tokens, Basic Auth passwords, custom headers, and client TLS keys stay encrypted at rest in Control Plane DB (VELDA_CP_SECRET_KEY) — browsers only call authenticated Control Plane proxy APIs.',
      },
      {
        title: 'Built-In Health Testing & Default Selection',
        body: 'Test connectivity, TLS verification, and auth credentials directly from the setup page before marking a connection as the default backend for Metrics, Logs, or Tracing.',
      },
      {
        title: 'Clear Separation from ETP Transports',
        body: 'ETP Transports are Data Plane WRITE sinks (velda-edge pushing logs/traces/metrics). Observability Connections are Control Plane READ sources (Console & Alerts querying stored telemetry).',
      },
    ],
    invariants: [
      {
        label: 'RBAC-Enforced Query Proxy',
        detail: 'Users require specific observability:*:read permissions to query connections and observability:connections:write to manage credentials.',
      },
      {
        label: 'Encrypted Credentials at Rest',
        detail: 'All connection secrets are encrypted via AES-256-GCM and redacted on read, export, and audit logs.',
      },
    ],
    relationships: [
      { targetTab: 'obs-metrics', label: 'Metrics', direction: 'feeds', summary: 'Supplies the Prometheus / VictoriaMetrics query endpoint for Console dashboards.' },
      { targetTab: 'obs-logs', label: 'Logs', direction: 'feeds', summary: 'Supplies the Loki / ClickHouse query endpoint for LogQL search and live tail.' },
      { targetTab: 'obs-tracing', label: 'Tracing', direction: 'feeds', summary: 'Supplies the Tempo / Jaeger API for trace search and span waterfall rendering.' },
      { targetTab: 'obs-alerts', label: 'Alerts', direction: 'feeds', summary: 'Provides the backend query connections evaluated by scheduled alert rules.' },
      { targetTab: 'etps', label: 'ETP Transports', direction: 'syncs', summary: 'Complementary write side: ETPs ship data OUT of velda-edge; Connections query that data IN Console.' },
    ],
  },
  {
    id: 'changes',
    group: 'gov',
    navLabel: 'Change Requests',
    title: 'Change Requests (PRs) — Working Draft, Pre-Flight Compiler & Peer Review',
    subtitle: 'Git-style governance ensuring every Mesh and AI mutation is cross-validated, diff-reviewed, and atomically committed',
    routeTo: '/changes',
    routeLabel: 'Open Change Requests',
    diagram: changesImg,
    diagramTitle: 'Working Draft Overlay to Pre-Flight Compiler & Atomic PR Merge',
    diagramCaption:
      'Edits across Listeners, Upstreams, Routes, Plugins, Containers, ETPs, TLS, and AI Gateway stage safely in a Working Draft overlay, pass Pre-flight cross-domain validation, and publish as an immutable Release upon PR merge.',
    pillars: [
      {
        title: 'Safe Working Draft Overlay',
        body: 'Live Data Plane traffic is NEVER affected while editing resources. All creates, updates, and deletes accumulate in the Working Draft with live spec diffs against the active release.',
      },
      {
        title: 'Pre-Flight Cross-Domain Compiler',
        body: 'Before opening or merging a PR, Control Plane runs the exact same cross-domain checks as Rust (port conflicts, protocol/streaming compatibility, TLS SNI uniqueness, dangling IDs, plugin bounds).',
      },
      {
        title: 'Stale-Base Protection & One-Click Rebase',
        body: 'If another PR or Rollback advances the live revision while your PR is open, merging returns 409 stale_pr_base so you never blindly overwrite a teammate’s production change. Rebase recomputes diffs cleanly.',
      },
    ],
    invariants: [
      {
        label: 'Separation of Duties (No Self-Approve)',
        detail: 'Editor roles create drafts and open PRs; Reviewer / Operator / Admin roles inspect masked diffs, discuss inline, approve, and merge.',
      },
      {
        label: 'Masked Secret Diffs',
        detail: 'TLS private keys, ETP credentials, container secret env vars, and LLM API keys appear strictly as masked placeholders in PR diffs.',
      },
      {
        label: 'Transactional Commit + Release',
        detail: 'Merging a PR atomically commits the revision snapshot, updates the RAM sync pointer, broadcasts PostgreSQL LISTEN/NOTIFY (in HA mode), and writes an Audit Log entry.',
      },
    ],
    relationships: [
      { targetTab: 'releases', label: 'Releases', direction: 'feeds', summary: 'Every merged Change Request mints a new monotonic immutable Release with a SHA-256 config hash.' },
      { targetTab: 'config-ops', label: 'Import / Export', direction: 'depends', summary: 'Bulk JSON bundle imports land safely in Working Draft so they can be reviewed via Change Requests.' },
      { targetTab: 'audit', label: 'Audit Logs', direction: 'feeds', summary: 'Records PR open, review comment, approval, rebase, and merge events permanently.' },
      { targetTab: 'access', label: 'Access & RBAC', direction: 'depends', summary: 'Enforces changes:write, changes:review, and changes:merge permissions plus peer isolation.' },
    ],
  },
  {
    id: 'releases',
    group: 'gov',
    navLabel: 'Releases',
    title: 'Releases & Fleet Sync — Immutable Revisions, Stateless Pull & Instant Rollback',
    subtitle: 'Zero-DB-write snapshot distribution via X-Velda-Config-Hash (304 Not Modified), binary compile, and zero-downtime hot reload',
    routeTo: '/releases',
    routeLabel: 'Open Releases',
    diagram: releasesImg,
    diagramTitle: 'Immutable Release Distribution — Stateless Pull Sync & Atomic LKG Hot Reload',
    diagramCaption:
      'Control Plane serves the active Release from an atomic RAM pointer on port :8443. velda-sync polls with X-Velda-Config-Hash, compiles candidate binary artifacts (*.bin), swaps LKG atomically, and signals velda-edge over UDS.',
    pillars: [
      {
        title: '100% Stateless Pull Sync (Scales to 10,000+ Nodes)',
        body: 'Sync port :8443 compares X-Velda-Config-Hash against an atomic in-memory pointer. Unchanged nodes return 304 Not Modified in microseconds with zero database queries or writes.',
      },
      {
        title: 'Stage → Validate → Atomic LKG Swap',
        body: 'velda-sync writes candidate binary domain artifacts into VELDA_STAGING_DIR, validates every invariant, atomically swaps VELDA_STORAGE_DIR/runtime/*.bin, and notifies velda-edge via Unix Domain Socket.',
      },
      {
        title: 'One-Click Monotonic Rollback',
        body: 'Rolling back to rev #N publishes a new monotonic revision containing rev #N’s exact immutable snapshot AND restores Working Draft tables so draft and live stay synchronized.',
      },
    ],
    invariants: [
      {
        label: 'Autonomous Edge When CP Is Offline',
        detail: 'velda-edge boots and serves continuously from local persisted LKG *.bin artifacts even during full Control Plane outages.',
      },
      {
        label: 'Safe Fallback on Candidate Rejection',
        detail: 'If velda-sync ever rejects a candidate snapshot, it logs the exact offending field and preserves LKG untouched — live traffic experiences zero disruption.',
      },
      {
        label: 'mTLS + Scoped Sync Token',
        detail: 'Production deployments lock :8443 with client CA mTLS plus a least-privilege sync-agent API Token (releases:sync only).',
      },
    ],
    relationships: [
      { targetTab: 'changes', label: 'Change Requests', direction: 'depends', summary: 'Merged PRs produce new immutable Release revisions.' },
      { targetTab: 'arch', label: 'Data Plane LKG', direction: 'feeds', summary: 'Compiled *.bin artifacts power the zero-IO Hourglass hot path in velda-edge.' },
      { targetTab: 'access', label: 'Sync API Tokens', direction: 'depends', summary: 'velda-sync authenticates using a dedicated sync-agent token (vda_ak_ / vda_sk_) with releases:sync.' },
      { targetTab: 'audit', label: 'Audit Logs', direction: 'feeds', summary: 'Every release publication and rollback is immutably logged with actor and revision hash.' },
    ],
  },
  {
    id: 'config-ops',
    group: 'gov',
    navLabel: 'Import / Export',
    title: 'Import / Export — Portable JSON Bundles, GitOps & Disaster Recovery',
    subtitle: 'Full-mesh declarative backup, merge vs replace staging, dry-run validation, and multi-environment promotion',
    routeTo: '/config-ops',
    routeLabel: 'Open Import / Export',
    diagram: configOpsImg,
    diagramTitle: 'Declarative JSON Bundle Export, Schema Validation & Safe Draft Import',
    diagramCaption:
      'Export captures the complete Control Plane configuration as a portable JSON bundle (with secrets redacted). Imports validate schema and cross-references in merge or replace mode and stage cleanly into Working Draft.',
    pillars: [
      {
        title: 'Merge vs Replace Modes',
        body: 'mode="merge" upserts listed resources by ID without touching unrelated domains (ideal for team/service GitOps). mode="replace" performs a full declarative state reconciliation for DR restore or staging clones.',
      },
      {
        title: 'Dry-Run Pre-Flight Validation',
        body: 'Validate any candidate bundle against all domain schemas, port collision rules, protocol compatibility, and plugin bounds before mutating Working Draft.',
      },
      {
        title: 'Zero Secret Exfiltration on Export',
        body: 'Exported JSON bundles automatically redact TLS private keys, ETP credentials, container secret env values, and LLM API keys so GitOps repositories never leak raw secrets.',
      },
    ],
    invariants: [
      {
        label: 'Import Never Bypasses Governance',
        detail: 'Imported bundles update the Working Draft — never the live Release directly — preserving PR review, diff inspection, and instant rollback safety.',
      },
      {
        label: 'Explicit Permission Split',
        detail: 'config:export and config:import are distinct RBAC permissions so auditors/backup jobs can export without write authority.',
      },
    ],
    relationships: [
      { targetTab: 'changes', label: 'Change Requests', direction: 'feeds', summary: 'Imported bundles stage into Working Draft ready for Pre-flight validation and PR merge.' },
      { targetTab: 'releases', label: 'Releases', direction: 'syncs', summary: 'Promote validated bundles across Dev → Staging → Prod releases with deterministic SHA-256 hashes.' },
      { targetTab: 'audit', label: 'Audit Logs', direction: 'feeds', summary: 'Records every export and import action (including mode and affected resource counts).' },
      { targetTab: 'access', label: 'Access & RBAC', direction: 'depends', summary: 'Requires config:export or config:import permissions.' },
    ],
  },
  {
    id: 'audit',
    group: 'gov',
    navLabel: 'Audit Logs',
    title: 'Audit Logs — Tamper-Evident Control Plane Compliance Trail',
    subtitle: 'Append-only compressed recording of every configuration mutation, release, rollback, login, 2FA, and RBAC event',
    routeTo: '/audit',
    routeLabel: 'Open Audit Logs',
    diagram: auditImg,
    diagramTitle: 'Control Plane Mutation Capture to Append-Only Compressed Audit Store',
    diagramCaption:
      'Audit middleware captures actor identity, source IP, HTTP action, target resource, and sanitized diff summary across all Control Plane mutations, storing compressed append-only batches retained for 1–365 days.',
    pillars: [
      {
        title: 'Complete Mutation & Auth Coverage',
        body: 'Records every Mesh & AI draft edit, PR review/merge, Release rollback, Import/Export, User/Role/Token change, OIDC login, password rotation, TOTP 2FA setup, and Alert rule update.',
      },
      {
        title: 'Compressed Append-Only Retention',
        body: 'Events persist in compressed batches governed by VELDA_CP_AUDIT_RETENTION_DAYS (default 30, configurable 1–365 days) with zero edit/delete endpoints to preserve forensic integrity.',
      },
      {
        title: 'Fast Forensic Filtering',
        body: 'Filter by actor username, action verb, resource domain, target ID, or time window in Console Audit Explorer to pinpoint who changed what and when during incident postmortems.',
      },
    ],
    invariants: [
      {
        label: 'Control Plane Audit vs Data Plane Access Logs',
        detail: 'Audit Logs record WHO changed gateway configuration (Control Plane governance); Observability Logs record live client traffic (Data Plane telemetry).',
      },
      {
        label: 'Zero Plaintext Secrets in Audit Payloads',
        detail: 'All sensitive fields are redacted before entering audit records so audit reviewers never observe raw secrets.',
      },
    ],
    relationships: [
      { targetTab: 'changes', label: 'Change Requests', direction: 'depends', summary: 'Captures every Working Draft mutation, PR approval, rebase, and merge.' },
      { targetTab: 'releases', label: 'Releases', direction: 'depends', summary: 'Logs every release publication and emergency rollback with exact revision numbers.' },
      { targetTab: 'access', label: 'Access & RBAC', direction: 'depends', summary: 'Logs logins, failed auth attempts, 2FA changes, role assignments, and API token lifecycle; gated by audit:read.' },
      { targetTab: 'obs-logs', label: 'Observability Logs', direction: 'syncs', summary: 'Complements Control Plane audit trail with live Data Plane request logs during incident correlation.' },
    ],
  },
  {
    id: 'access',
    group: 'gov',
    navLabel: 'Access & RBAC',
    title: 'Access & RBAC — Users, Enterprise OIDC/SSO, TOTP 2FA & CP API Tokens',
    subtitle: 'Hierarchical role-based access control with peer isolation and strict boundary against Data Plane AI Keys',
    routeTo: '/access',
    routeLabel: 'Open Access & RBAC',
    diagram: accessImg,
    diagramTitle: 'Identity Providers, Hierarchical RBAC Engine & Control Plane Scope Isolation',
    diagramCaption:
      'Local users (with mandatory/optional TOTP 2FA), Enterprise OIDC/SSO identities, and Control Plane API tokens (vda_ak_) pass through the Hierarchical RBAC engine — strictly isolated from Data Plane AI Keys (vda_).',
    pillars: [
      {
        title: 'Three Control Plane Auth Channels',
        body: 'Supports Local Users with HttpOnly Secure session cookies + TOTP 2FA (with recovery codes), Enterprise OIDC/SSO (Okta, Google, Entra ID, Keycloak) with group-to-role mapping, and scoped API Tokens (vda_ak_ / vda_sk_).',
      },
      {
        title: 'Hierarchical RBAC & Peer Isolation',
        body: 'Built-in system roles (admin, operator, editor, reviewer, viewer, sync-agent) plus custom roles. Hierarchy enforcement prevents lower-ranked admins from escalating privileges or modifying peer/superior accounts.',
      },
      {
        title: 'Hard Boundary vs Data Plane AI Keys',
        body: 'Control Plane API Tokens (vda_ak_) authenticate CI/CD pipelines and velda-sync against Control Plane APIs. Data Plane AI Keys (vda_) authenticate LLM inference clients on velda-edge and carry zero Control Plane authority.',
      },
    ],
    invariants: [
      {
        label: 'Force Password Change on Bootstrap',
        detail: 'When VELDA_CP_ADMIN_PASSWORD is omitted at first boot, Console enforces an immediate password change before exposing any Control Plane route.',
      },
      {
        label: 'Zero-Downtime Sync Token Rotation',
        detail: 'Create a second sync-agent API Token, roll out VELDA_SYNC_API_KEY/SECRET across edge nodes, then revoke the old token — LKG protects traffic throughout.',
      },
      {
        label: 'Zero-Role Safe Quarantine',
        detail: 'Newly provisioned users with no assigned role see a locked No-Access screen (only /account accessible) until an administrator with roles:assign grants explicit permissions.',
      },
    ],
    relationships: [
      { targetTab: 'changes', label: 'Change Requests', direction: 'governs', summary: 'Separates draft authors (editor) from approvers/mergers (reviewer, operator, admin).' },
      { targetTab: 'releases', label: 'Fleet Sync', direction: 'governs', summary: 'Issues least-privilege sync-agent tokens (releases:sync) for velda-sync nodes.' },
      { targetTab: 'audit', label: 'Audit Logs', direction: 'feeds', summary: 'Every user, role, OIDC provider, 2FA, and token event writes an immutable audit entry.' },
      { targetTab: 'ai-keys', label: 'AI Keys', direction: 'syncs', summary: 'Governs who can issue AI Keys in CP while keeping vda_ tokens completely isolated from CP authentication.' },
    ],
  },
];

export const SECTION_BY_ID: Record<RunbookTabId, RunbookSection> = RUNBOOK_SECTIONS.reduce(
  (acc, s) => {
    acc[s.id] = s;
    return acc;
  },
  {} as Record<RunbookTabId, RunbookSection>,
);
