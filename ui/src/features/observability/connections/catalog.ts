import type { ObsProvider, ObsSignal } from '../../../api/types';
import prometheusIcon from '../../../assets/providers/prometheus.svg';
import victoriametricsIcon from '../../../assets/providers/victoriametrics.svg';
import mimirIcon from '../../../assets/providers/mimir.svg';
import lokiIcon from '../../../assets/providers/loki.svg';
import clickhouseIcon from '../../../assets/providers/clickhouse.svg';
import elasticsearchIcon from '../../../assets/providers/elasticsearch.svg';
import tempoIcon from '../../../assets/providers/tempo.svg';
import jaegerIcon from '../../../assets/providers/jaeger.svg';

export interface ProviderCatalogItem {
  provider: ObsProvider;
  name: string;
  iconUrl: string;
  tagline: string;
  description: string;
  defaultSignal: ObsSignal;
  supportedSignals: ObsSignal[];
  defaultEndpoint: string;
  probePath: string;
  tags: string[];
  defaultSettings: Record<string, unknown>;
}

export const OBS_CATALOG: ProviderCatalogItem[] = [
  {
    provider: 'prometheus',
    name: 'Prometheus',
    iconUrl: prometheusIcon,
    tagline: 'Open-source time-series metrics & PromQL',
    description:
      'Query gateway RPS, p99 latency histograms, upstream errors, and kernel-bypass telemetry via PromQL.',
    defaultSignal: 'metrics',
    supportedSignals: ['metrics'],
    defaultEndpoint: 'http://127.0.0.1:9090',
    probePath: '/-/ready',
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
    iconUrl: victoriametricsIcon,
    tagline: 'High-performance PromQL-compatible TSDB',
    description:
      'Drop-in Prometheus replacement with high-cardinality compression and multi-tenant PromQL queries.',
    defaultSignal: 'metrics',
    supportedSignals: ['metrics'],
    defaultEndpoint: 'http://127.0.0.1:8428',
    probePath: '/health',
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
    iconUrl: mimirIcon,
    tagline: 'Horizontally scalable multi-tenant PromQL',
    description:
      'Long-term distributed Prometheus storage with native X-Scope-OrgID tenant isolation.',
    defaultSignal: 'metrics',
    supportedSignals: ['metrics'],
    defaultEndpoint: 'http://127.0.0.1:9009/prometheus',
    probePath: '/ready',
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
    iconUrl: lokiIcon,
    tagline: 'Label-indexed log aggregation & LogQL',
    description:
      'Stream and filter Velda Edge access logs and plugin events with LogQL and trace ID correlation.',
    defaultSignal: 'logs',
    supportedSignals: ['logs'],
    defaultEndpoint: 'http://127.0.0.1:3100',
    probePath: '/ready',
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
    iconUrl: clickhouseIcon,
    tagline: 'Columnar OLAP for high-volume logs, metrics & traces',
    description:
      'Query billion-row Velda access logs, OTel spans, and high-cardinality analytics over HTTP.',
    defaultSignal: 'logs',
    supportedSignals: ['logs', 'metrics', 'traces'],
    defaultEndpoint: 'http://127.0.0.1:8123',
    probePath: '/ping',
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
    iconUrl: elasticsearchIcon,
    tagline: 'Full-text log search & index analytics',
    description:
      'Full-text search across structured gateway logs and WAF/plugin events using index patterns.',
    defaultSignal: 'logs',
    supportedSignals: ['logs'],
    defaultEndpoint: 'http://127.0.0.1:9200',
    probePath: '/_cluster/health',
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
    iconUrl: tempoIcon,
    tagline: 'Distributed tracing backend & TraceQL',
    description:
      'Search OpenTelemetry spans across edge ingress, plugins, and upstream hops via TraceQL.',
    defaultSignal: 'traces',
    supportedSignals: ['traces'],
    defaultEndpoint: 'http://127.0.0.1:3200',
    probePath: '/ready',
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
    iconUrl: jaegerIcon,
    tagline: 'CNCF end-to-end distributed tracing',
    description:
      'Inspect distributed request traces, latency waterfalls, and service dependencies via Jaeger Query API.',
    defaultSignal: 'traces',
    supportedSignals: ['traces'],
    defaultEndpoint: 'http://127.0.0.1:16686',
    probePath: '/',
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
