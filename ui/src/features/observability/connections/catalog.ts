import type { ObsProvider, ObsSignal } from '../../../api/types';

export interface ProviderCatalogItem {
  provider: ObsProvider;
  name: string;
  shortCode: string;
  tagline: string;
  description: string;
  defaultSignal: ObsSignal;
  supportedSignals: ObsSignal[];
  defaultEndpoint: string;
  probePath: string;
  accentBg: string;
  accentText: string;
  accentRing: string;
  tags: string[];
  defaultSettings: Record<string, unknown>;
}

export const OBS_CATALOG: ProviderCatalogItem[] = [
  {
    provider: 'prometheus',
    name: 'Prometheus',
    shortCode: 'PR',
    tagline: 'Open-source time-series metrics & PromQL',
    description:
      'Query gateway RPS, p99 latency histograms, upstream errors, and kernel-bypass telemetry via PromQL.',
    defaultSignal: 'metrics',
    supportedSignals: ['metrics'],
    defaultEndpoint: 'http://127.0.0.1:9090',
    probePath: '/-/ready',
    accentBg: 'bg-orange-500/15',
    accentText: 'text-orange-500 dark:text-[#FF780A]',
    accentRing: 'ring-orange-500/30',
    tags: ['PromQL', 'TSDB', 'Pull'],
    defaultSettings: {
      http_method: 'GET',
      scrape_interval: '15s',
      default_step: '15s',
      query_timeout_sec: 15,
      custom_query_params: '',
      exemplars_enabled: true,
    },
  },
  {
    provider: 'victoriametrics',
    name: 'VictoriaMetrics',
    shortCode: 'VM',
    tagline: 'High-performance PromQL-compatible TSDB',
    description:
      'Drop-in Prometheus replacement with high-cardinality compression and multi-tenant PromQL queries.',
    defaultSignal: 'metrics',
    supportedSignals: ['metrics'],
    defaultEndpoint: 'http://127.0.0.1:8428',
    probePath: '/health',
    accentBg: 'bg-indigo-500/15',
    accentText: 'text-indigo-500 dark:text-[#8E9BFF]',
    accentRing: 'ring-indigo-500/30',
    tags: ['PromQL', 'MetricsQL', 'High-Cardinality'],
    defaultSettings: {
      tenant_id: '',
      default_step: '15s',
      query_timeout_sec: 15,
      max_lookback: '5m',
    },
  },
  {
    provider: 'mimir',
    name: 'Grafana Mimir / Thanos',
    shortCode: 'MI',
    tagline: 'Horizontally scalable multi-tenant PromQL',
    description:
      'Long-term distributed Prometheus storage with native X-Scope-OrgID tenant isolation.',
    defaultSignal: 'metrics',
    supportedSignals: ['metrics'],
    defaultEndpoint: 'http://127.0.0.1:9009/prometheus',
    probePath: '/ready',
    accentBg: 'bg-amber-500/15',
    accentText: 'text-amber-600 dark:text-[#FF9830]',
    accentRing: 'ring-amber-500/30',
    tags: ['Multi-Tenant', 'PromQL', 'HA'],
    defaultSettings: {
      org_id: 'velda-edge',
      scrape_interval: '15s',
      default_step: '15s',
      query_timeout_sec: 20,
    },
  },
  {
    provider: 'loki',
    name: 'Grafana Loki',
    shortCode: 'LK',
    tagline: 'Label-indexed log aggregation & LogQL',
    description:
      'Stream and filter Velda Edge access logs and plugin events with LogQL and trace ID correlation.',
    defaultSignal: 'logs',
    supportedSignals: ['logs'],
    defaultEndpoint: 'http://127.0.0.1:3100',
    probePath: '/ready',
    accentBg: 'bg-sky-500/15',
    accentText: 'text-sky-600 dark:text-[#5794F2]',
    accentRing: 'ring-sky-500/30',
    tags: ['LogQL', 'Multi-Tenant', 'Low-Cost'],
    defaultSettings: {
      tenant_id: '',
      max_lines: 1000,
      query_timeout_sec: 15,
      derived_trace_regex: 'trace_id=([a-fA-F0-9]+)',
    },
  },
  {
    provider: 'clickhouse',
    name: 'ClickHouse',
    shortCode: 'CH',
    tagline: 'Columnar OLAP for high-volume logs, metrics & traces',
    description:
      'Query billion-row Velda access logs, OTel spans, and high-cardinality analytics over HTTP.',
    defaultSignal: 'logs',
    supportedSignals: ['logs', 'metrics', 'traces'],
    defaultEndpoint: 'http://127.0.0.1:8123',
    probePath: '/ping',
    accentBg: 'bg-yellow-500/15',
    accentText: 'text-yellow-600 dark:text-[#FADE2A]',
    accentRing: 'ring-yellow-500/30',
    tags: ['SQL', 'Columnar', 'Multi-Signal'],
    defaultSettings: {
      database: 'default',
      table: 'velda_access_logs',
      time_column: 'timestamp',
      query_timeout_sec: 30,
      http_compression: true,
    },
  },
  {
    provider: 'elasticsearch',
    name: 'Elasticsearch / OpenSearch',
    shortCode: 'ES',
    tagline: 'Full-text log search & index analytics',
    description:
      'Full-text search across structured gateway logs and WAF/plugin events using index patterns.',
    defaultSignal: 'logs',
    supportedSignals: ['logs'],
    defaultEndpoint: 'http://127.0.0.1:9200',
    probePath: '/_cluster/health',
    accentBg: 'bg-emerald-500/15',
    accentText: 'text-emerald-600 dark:text-[#73BF69]',
    accentRing: 'ring-emerald-500/30',
    tags: ['Full-Text', 'Lucene', 'JSON'],
    defaultSettings: {
      index_pattern: 'velda-logs-*',
      time_field: '@timestamp',
      query_timeout_sec: 15,
      max_concurrent_shards: 5,
    },
  },
  {
    provider: 'tempo',
    name: 'Grafana Tempo',
    shortCode: 'TP',
    tagline: 'Distributed tracing backend & TraceQL',
    description:
      'Search OpenTelemetry spans across edge ingress, plugins, and upstream hops via TraceQL.',
    defaultSignal: 'traces',
    supportedSignals: ['traces'],
    defaultEndpoint: 'http://127.0.0.1:3200',
    probePath: '/ready',
    accentBg: 'bg-purple-500/15',
    accentText: 'text-purple-600 dark:text-[#CA95E5]',
    accentRing: 'ring-purple-500/30',
    tags: ['TraceQL', 'OTLP', 'Service Graph'],
    defaultSettings: {
      tenant_id: '',
      search_limit: 50,
      query_timeout_sec: 15,
      node_graph_enabled: true,
    },
  },
  {
    provider: 'jaeger',
    name: 'Jaeger',
    shortCode: 'JG',
    tagline: 'CNCF end-to-end distributed tracing',
    description:
      'Inspect distributed request traces, latency waterfalls, and service dependencies via Jaeger Query API.',
    defaultSignal: 'traces',
    supportedSignals: ['traces'],
    defaultEndpoint: 'http://127.0.0.1:16686',
    probePath: '/',
    accentBg: 'bg-cyan-500/15',
    accentText: 'text-cyan-600 dark:text-[#56D4E8]',
    accentRing: 'ring-cyan-500/30',
    tags: ['CNCF', 'OpenTelemetry', 'Traces'],
    defaultSettings: {
      search_limit: 50,
      default_lookback: '1h',
      query_timeout_sec: 15,
    },
  },
];

export function getCatalogItem(provider: ObsProvider): ProviderCatalogItem {
  return OBS_CATALOG.find((c) => c.provider === provider) ?? OBS_CATALOG[0];
}
