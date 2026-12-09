import redisIcon from '../../assets/providers/redis.svg';
import valkeyIcon from '../../assets/providers/valkey.svg';
import dragonflyIcon from '../../assets/providers/dragonfly.svg';
import memcachedIcon from '../../assets/providers/memcached.svg';
import awsElasticacheIcon from '../../assets/providers/aws_elasticache.svg';
import gcpMemorystoreIcon from '../../assets/providers/gcp_memorystore.svg';
import upstashIcon from '../../assets/providers/upstash.svg';
import otlpIcon from '../../assets/providers/otlp.svg';
import lokiIcon from '../../assets/providers/loki.svg';
import clickhouseIcon from '../../assets/providers/clickhouse.svg';
import elasticsearchIcon from '../../assets/providers/elasticsearch.svg';
import statsdIcon from '../../assets/providers/statsd.svg';
import kafkaIcon from '../../assets/providers/kafka.svg';
import natsIcon from '../../assets/providers/nats.svg';
import s3Icon from '../../assets/providers/s3.svg';
import postgresIcon from '../../assets/providers/postgres.svg';
import mysqlIcon from '../../assets/providers/mysql.svg';
import dynamodbIcon from '../../assets/providers/dynamodb.svg';
import vaultIcon from '../../assets/providers/vault.svg';
import awsSecretsManagerIcon from '../../assets/providers/aws_secrets_manager.svg';
import keycloakIcon from '../../assets/providers/keycloak.svg';
import hydraIcon from '../../assets/providers/hydra.svg';
import autheliaIcon from '../../assets/providers/authelia.svg';
import oktaIcon from '../../assets/providers/okta.svg';
import auth0Icon from '../../assets/providers/auth0.svg';
import entraIdIcon from '../../assets/providers/entra_id.svg';
import cognitoIcon from '../../assets/providers/cognito.svg';
import oidcIcon from '../../assets/providers/oidc.svg';
import awsLambdaIcon from '../../assets/providers/aws_lambda.svg';
import gcpCloudFunctionsIcon from '../../assets/providers/gcp_cloud_functions.svg';
import gcpCloudRunIcon from '../../assets/providers/gcp_cloud_run.svg';
import azureFunctionsIcon from '../../assets/providers/azure_functions.svg';
import cloudflareWorkersIcon from '../../assets/providers/cloudflare_workers.svg';
import vercelFunctionsIcon from '../../assets/providers/vercel_functions.svg';
import supabaseEdgeIcon from '../../assets/providers/supabase_edge.svg';
import denoDeployIcon from '../../assets/providers/deno_deploy.svg';
import fastlyComputeIcon from '../../assets/providers/fastly_compute.svg';
import netlifyFunctionsIcon from '../../assets/providers/netlify_functions.svg';
import openwhiskIcon from '../../assets/providers/openwhisk.svg';
import openfaasIcon from '../../assets/providers/openfaas.svg';
import knativeIcon from '../../assets/providers/knative.svg';
import alibabaFcIcon from '../../assets/providers/alibaba_fc.svg';
import tencentScfIcon from '../../assets/providers/tencent_scf.svg';
import httpFaasIcon from '../../assets/providers/http_faas.svg';

export type EtpCategory =
  | 'Cache / State'
  | 'Observability'
  | 'Streaming'
  | 'Storage'
  | 'Database'
  | 'Secrets / Identity'
  | 'Serverless / FaaS';

import type { EtpSecurityMode } from '../../api/types';

export type EtpFieldType =
  | 'text'
  | 'number'
  | 'password'
  | 'textarea'
  | 'select'
  | 'boolean'
  | 'string_list'
  | 'headers_map';

export interface EtpFieldSpec {
  key: string;
  label: string;
  type: EtpFieldType;
  section: 'endpoint' | 'auth' | 'options';
  required?: boolean;
  uiOnly?: boolean;
  placeholder?: string;
  hint?: string;
  options?: { value: string; label: string }[];
  showWhen?: { key: string; equals: string };
}

export interface EtpProviderSpec {
  kind: string;
  name: string;
  category: EtpCategory;
  iconUrl: string;
  tagline: string;
  description: string;
  tags: string[];
  defaultSecurity: EtpSecurityMode;
  allowedSecurity?: EtpSecurityMode[];
  defaultSettings: Record<string, unknown>;
  fields: EtpFieldSpec[];
}

export const ETP_CATEGORIES: EtpCategory[] = [
  'Cache / State',
  'Observability',
  'Streaming',
  'Storage',
  'Database',
  'Secrets / Identity',
  'Serverless / FaaS',
];

export const DEFAULT_ETP_POOL = {
  pool_size: 8,
  connect_timeout_ms: 3000,
  idle_timeout_ms: 60000,
};

export const ETP_CATALOG: EtpProviderSpec[] = [
  // ── Cache / State ──────────────────────────────────────────────────────────
  {
    kind: 'redis',
    name: 'Redis',
    category: 'Cache / State',
    iconUrl: redisIcon,
    tagline: 'RESP3/RESP2 in-memory store for rate-limit, cache & sessions',
    description: 'High-throughput Redis standalone or cluster transport for Velda Edge distributed plugins.',
    tags: ['RESP3', 'Standalone', 'Cluster'],
    defaultSecurity: 'plain',
    defaultSettings: { host: '127.0.0.1', port: 6379, mode: 'standalone', db: 0 },
    fields: [
      { key: 'host', label: 'Host', type: 'text', section: 'endpoint', required: true, placeholder: '127.0.0.1' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '6379' },
      {
        key: 'mode',
        label: 'Topology Mode',
        type: 'select',
        section: 'endpoint',
        options: [
          { value: 'standalone', label: 'standalone — Single node / primary' },
          { value: 'cluster', label: 'cluster — Redis Cluster MOVED/ASK' },
        ],
      },
      {
        key: 'seed_nodes',
        label: 'Cluster Seed Nodes',
        type: 'string_list',
        section: 'endpoint',
        placeholder: '10.0.0.1:6379, 10.0.0.2:6379',
        hint: 'comma-separated host:port',
        showWhen: { key: 'mode', equals: 'cluster' },
      },
      { key: 'username', label: 'ACL Username', type: 'text', section: 'auth', placeholder: 'default' },
      { key: 'password', label: 'Password', type: 'password', section: 'auth', placeholder: '••••••••' },
      { key: 'db', label: 'Database Index', type: 'number', section: 'options', placeholder: '0', showWhen: { key: 'mode', equals: 'standalone' } },
      { key: 'key_prefix', label: 'Key Prefix', type: 'text', section: 'options', placeholder: 'velda:' },
    ],
  },
  {
    kind: 'valkey',
    name: 'Valkey',
    category: 'Cache / State',
    iconUrl: valkeyIcon,
    tagline: 'Linux Foundation open-source key-value store',
    description: 'Valkey standalone or cluster transport for high-concurrency edge state and rate limiting.',
    tags: ['RESP3', 'Linux Foundation', 'Cluster'],
    defaultSecurity: 'plain',
    defaultSettings: { host: '127.0.0.1', port: 6379, mode: 'standalone', db: 0 },
    fields: [
      { key: 'host', label: 'Valkey Host', type: 'text', section: 'endpoint', required: true, placeholder: '127.0.0.1' },
      { key: 'port', label: 'Valkey Port', type: 'number', section: 'endpoint', placeholder: '6379' },
      {
        key: 'mode',
        label: 'Valkey Mode',
        type: 'select',
        section: 'endpoint',
        options: [
          { value: 'standalone', label: 'standalone — Single Valkey node' },
          { value: 'cluster', label: 'cluster — Sharded Valkey cluster' },
        ],
      },
      {
        key: 'seed_nodes',
        label: 'Cluster Seed Nodes',
        type: 'string_list',
        section: 'endpoint',
        placeholder: 'valkey-0:6379, valkey-1:6379',
        hint: 'comma-separated host:port',
        showWhen: { key: 'mode', equals: 'cluster' },
      },
      { key: 'username', label: 'ACL Username', type: 'text', section: 'auth', placeholder: 'default' },
      { key: 'password', label: 'ACL Password', type: 'password', section: 'auth', placeholder: '••••••••' },
      { key: 'db', label: 'Logical DB', type: 'number', section: 'options', placeholder: '0', showWhen: { key: 'mode', equals: 'standalone' } },
      { key: 'key_prefix', label: 'Namespace Key Prefix', type: 'text', section: 'options', placeholder: 'velda:vk:' },
    ],
  },
  {
    kind: 'dragonfly',
    name: 'Dragonfly',
    category: 'Cache / State',
    iconUrl: dragonflyIcon,
    tagline: 'Shared-nothing multi-threaded in-memory datastore',
    description: 'Modern drop-in DragonflyDB transport tuned for vertical multi-core throughput without cluster sharding.',
    tags: ['Multi-Threaded', 'RESP', 'Low-Latency'],
    defaultSecurity: 'plain',
    defaultSettings: { host: '127.0.0.1', port: 6379, db: 0 },
    fields: [
      { key: 'host', label: 'Dragonfly Host', type: 'text', section: 'endpoint', required: true, placeholder: '127.0.0.1' },
      { key: 'port', label: 'Dragonfly Port', type: 'number', section: 'endpoint', placeholder: '6379' },
      { key: 'username', label: 'Username', type: 'text', section: 'auth', placeholder: 'default' },
      { key: 'password', label: 'Password', type: 'password', section: 'auth', placeholder: '••••••••' },
      { key: 'db', label: 'Database Index', type: 'number', section: 'options', placeholder: '0' },
      { key: 'key_prefix', label: 'Key Prefix', type: 'text', section: 'options', placeholder: 'velda:df:' },
    ],
  },
  {
    kind: 'memcached',
    name: 'Memcached',
    category: 'Cache / State',
    iconUrl: memcachedIcon,
    tagline: 'Lightweight binary/text distributed memory cache',
    description: 'Zero-overhead Memcached transport for fast HTTP response caching and ephemeral state.',
    tags: ['Memory Cache', 'TCP', 'Ultra-Light'],
    defaultSecurity: 'plain',
    defaultSettings: { host: '127.0.0.1', port: 11211 },
    fields: [
      { key: 'host', label: 'Memcached Host', type: 'text', section: 'endpoint', required: true, placeholder: '127.0.0.1' },
      { key: 'port', label: 'Memcached Port', type: 'number', section: 'endpoint', placeholder: '11211' },
      { key: 'key_prefix', label: 'Cache Key Prefix', type: 'text', section: 'options', placeholder: 'velda:mc:' },
    ],
  },
  {
    kind: 'aws_elasticache',
    name: 'AWS ElastiCache',
    category: 'Cache / State',
    iconUrl: awsElasticacheIcon,
    tagline: 'Managed AWS ElastiCache (Standalone & Cluster with IAM Auth)',
    description: 'Connect to AWS ElastiCache for Valkey/Redis using SigV4 IAM Authentication (static passwords are disallowed).',
    tags: ['AWS', 'IAM Auth', 'Cluster'],
    defaultSecurity: 'tls',
    defaultSettings: { host: 'cache.example.cache.amazonaws.com', port: 6379, mode: 'standalone', region: 'us-east-1', db: 0 },
    fields: [
      { key: 'host', label: 'Configuration / Primary Endpoint', type: 'text', section: 'endpoint', required: true, placeholder: 'clustercfg.my-cache.us-east-1.cache.amazonaws.com' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '6379' },
      { key: 'region', label: 'AWS Region', type: 'text', section: 'endpoint', required: true, placeholder: 'us-east-1' },
      {
        key: 'mode',
        label: 'ElastiCache Mode',
        type: 'select',
        section: 'endpoint',
        options: [
          { value: 'standalone', label: 'standalone — Replication Group primary' },
          { value: 'cluster', label: 'cluster — Cluster Mode Enabled' },
        ],
      },
      {
        key: 'seed_nodes',
        label: 'Seed Nodes',
        type: 'string_list',
        section: 'endpoint',
        placeholder: 'node-0001:6379, node-0002:6379',
        showWhen: { key: 'mode', equals: 'cluster' },
      },
      { key: 'username', label: 'IAM RBAC Username', type: 'text', section: 'auth', required: true, placeholder: 'velda-iam-user' },
      { key: 'access_key_id', label: 'AWS Access Key ID', type: 'text', section: 'auth', required: true, placeholder: 'AKIA...' },
      { key: 'secret_access_key', label: 'AWS Secret Access Key', type: 'password', section: 'auth', required: true, placeholder: '••••••••' },
      { key: 'session_token', label: 'IAM Session Token (STS)', type: 'password', section: 'auth', placeholder: 'optional temporary token' },
      { key: 'replication_group_id', label: 'Replication Group ID', type: 'text', section: 'options', hint: 'Required unless Serverless Cache Name is set', placeholder: 'velda-prod-rg' },
      { key: 'serverless_cache_name', label: 'Serverless Cache Name', type: 'text', section: 'options', hint: 'Alternative to Replication Group ID', placeholder: 'velda-serverless-cache' },
      { key: 'db', label: 'DB Index', type: 'number', section: 'options', placeholder: '0', showWhen: { key: 'mode', equals: 'standalone' } },
      { key: 'key_prefix', label: 'Key Prefix', type: 'text', section: 'options', placeholder: 'velda:' },
    ],
  },
  {
    kind: 'gcp_memorystore',
    name: 'GCP Memorystore',
    category: 'Cache / State',
    iconUrl: gcpMemorystoreIcon,
    tagline: 'Google Cloud Memorystore for Redis / Valkey (IAM Auth)',
    description: 'Managed Google Cloud Memorystore transport with GCP IAM OAuth token signing (static passwords are disallowed).',
    tags: ['GCP', 'IAM', 'Cluster'],
    defaultSecurity: 'tls',
    defaultSettings: { host: '10.0.0.10', port: 6379, mode: 'standalone', _iam_mode: 'service_account', db: 0 },
    fields: [
      { key: 'host', label: 'Memorystore IP / Discovery Host', type: 'text', section: 'endpoint', required: true, placeholder: '10.0.0.10' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '6379' },
      {
        key: 'mode',
        label: 'Deployment Mode',
        type: 'select',
        section: 'endpoint',
        options: [
          { value: 'standalone', label: 'standalone — Memorystore instance' },
          { value: 'cluster', label: 'cluster — Memorystore Cluster' },
        ],
      },
      {
        key: 'seed_nodes',
        label: 'Cluster Seed Nodes',
        type: 'string_list',
        section: 'endpoint',
        placeholder: '10.0.0.10:6379, 10.0.0.11:6379',
        showWhen: { key: 'mode', equals: 'cluster' },
      },
      { key: 'username', label: 'IAM / ACL Username', type: 'text', section: 'auth', placeholder: 'default' },
      {
        key: '_iam_mode',
        label: 'GCP IAM Credential Source',
        type: 'select',
        section: 'auth',
        uiOnly: true,
        options: [
          { value: 'service_account', label: 'Service Account Key (client_email + private_key_pem)' },
          { value: 'token_endpoint', label: 'IAM Metadata / Token Endpoint' },
        ],
      },
      { key: 'client_email', label: 'Service Account Email', type: 'text', section: 'auth', required: true, placeholder: 'velda@my-project.iam.gserviceaccount.com', showWhen: { key: '_iam_mode', equals: 'service_account' } },
      { key: 'token_uri', label: 'OAuth Token URI (optional)', type: 'text', section: 'auth', placeholder: 'https://oauth2.googleapis.com/token', showWhen: { key: '_iam_mode', equals: 'service_account' } },
      { key: 'private_key_pem', label: 'Service Account Private Key PEM', type: 'textarea', section: 'auth', required: true, placeholder: '-----BEGIN PRIVATE KEY-----\n...', showWhen: { key: '_iam_mode', equals: 'service_account' } },
      { key: 'iam_token_endpoint', label: 'IAM Token Endpoint URL', type: 'text', section: 'auth', required: true, placeholder: 'http://metadata.google.internal/computeMetadata/v1/instance/service-accounts/default/token', showWhen: { key: '_iam_mode', equals: 'token_endpoint' } },
      { key: 'db', label: 'Database Index', type: 'number', section: 'options', placeholder: '0', showWhen: { key: 'mode', equals: 'standalone' } },
      { key: 'key_prefix', label: 'Key Prefix', type: 'text', section: 'options', placeholder: 'velda:' },
    ],
  },
  {
    kind: 'upstash',
    name: 'Upstash',
    category: 'Cache / State',
    iconUrl: upstashIcon,
    tagline: 'Serverless global Redis over HTTPS REST with Bearer token auth',
    description: 'Upstash serverless edge Redis REST transport designed for low-overhead global rate limiting.',
    tags: ['Serverless', 'REST', 'TLS'],
    defaultSecurity: 'tls',
    defaultSettings: { host: 'example.upstash.io', port: 443 },
    fields: [
      { key: 'host', label: 'Upstash REST Host', type: 'text', section: 'endpoint', required: true, placeholder: 'us1-merry-owl-12345.upstash.io' },
      { key: 'port', label: 'HTTPS Port', type: 'number', section: 'endpoint', placeholder: '443' },
      { key: 'base_path', label: 'Base Path', type: 'text', section: 'endpoint', placeholder: 'optional proxy prefix' },
      { key: 'token', label: 'Upstash REST Token', type: 'password', section: 'auth', required: true, placeholder: 'AX...==' },
      { key: 'key_prefix', label: 'Key Prefix', type: 'text', section: 'options', placeholder: 'velda:' },
    ],
  },

  // ── Observability ──────────────────────────────────────────────────────────
  {
    kind: 'otlp',
    name: 'OpenTelemetry OTLP',
    category: 'Observability',
    iconUrl: otlpIcon,
    tagline: 'OTLP/HTTP & OTLP/gRPC collector for traces, logs & metrics',
    description: 'Native OpenTelemetry collector transport used by trace_exporter, log_exporter, and metrics_exporter.',
    tags: ['OTLP', 'Protobuf', 'gRPC / HTTP'],
    defaultSecurity: 'plain',
    defaultSettings: { host: '127.0.0.1', port: 4318, protocol: 'http/protobuf' },
    fields: [
      { key: 'host', label: 'Collector Host', type: 'text', section: 'endpoint', required: true, placeholder: '192.168.122.20' },
      { key: 'port', label: 'Collector Port', type: 'number', section: 'endpoint', placeholder: '4318', hint: '4318 HTTP · 4317 gRPC' },
      {
        key: 'protocol',
        label: 'Wire Protocol',
        type: 'select',
        section: 'endpoint',
        options: [
          { value: 'http/protobuf', label: 'http/protobuf — Binary Protobuf over HTTP' },
          { value: 'http/json', label: 'http/json — JSON over HTTP' },
          { value: 'grpc', label: 'grpc — Native HTTP/2 gRPC' },
        ],
      },
      { key: 'base_path', label: 'Base Path', type: 'text', section: 'endpoint', placeholder: 'optional prefix before /v1/traces' },
      { key: 'headers', label: 'Custom Headers', type: 'headers_map', section: 'auth', hint: 'e.g. Authorization, X-Scope-OrgID' },
    ],
  },
  {
    kind: 'loki',
    name: 'Grafana Loki',
    category: 'Observability',
    iconUrl: lokiIcon,
    tagline: 'High-speed structured access log push (HTTP or gRPC)',
    description: 'Direct Grafana Loki push transport for Velda Edge zero-copy log_exporter batches.',
    tags: ['Logs', 'HTTP / gRPC', 'Multi-Tenant'],
    defaultSecurity: 'plain',
    defaultSettings: { host: '127.0.0.1', port: 3100, protocol: 'http' },
    fields: [
      { key: 'host', label: 'Loki Host', type: 'text', section: 'endpoint', required: true, placeholder: '192.168.122.20' },
      { key: 'port', label: 'Loki Port', type: 'number', section: 'endpoint', placeholder: '3100', hint: '3100 HTTP · 9096 gRPC' },
      {
        key: 'protocol',
        label: 'Push Protocol',
        type: 'select',
        section: 'endpoint',
        options: [
          { value: 'http', label: 'http — /loki/api/v1/push' },
          { value: 'grpc', label: 'grpc — logproto.Pusher/Push' },
        ],
      },
      { key: 'base_path', label: 'Base Path', type: 'text', section: 'endpoint', placeholder: 'optional reverse-proxy prefix' },
      { key: 'tenant_id', label: 'Tenant ID (X-Scope-OrgID)', type: 'text', section: 'auth', placeholder: 'velda-edge' },
      { key: 'bearer_token', label: 'Bearer Token', type: 'password', section: 'auth', placeholder: '••••••••' },
      { key: 'basic_auth', label: 'Basic Auth (user:pass)', type: 'password', section: 'auth', placeholder: 'user:password' },
      { key: 'headers', label: 'Custom Headers', type: 'headers_map', section: 'options' },
    ],
  },
  {
    kind: 'clickhouse',
    name: 'ClickHouse',
    category: 'Observability',
    iconUrl: clickhouseIcon,
    tagline: 'Columnar HTTP sink for billion-row Velda access logs',
    description: 'ClickHouse HTTP RowBinary/JSONEachRow transport for ultra-fast analytics ingestion.',
    tags: ['Columnar', 'RowBinary', 'OLAP'],
    defaultSecurity: 'plain',
    defaultSettings: { host: '127.0.0.1', port: 8123, database: 'velda_analytics' },
    fields: [
      { key: 'host', label: 'ClickHouse Host', type: 'text', section: 'endpoint', required: true, placeholder: '127.0.0.1' },
      { key: 'port', label: 'HTTP Port', type: 'number', section: 'endpoint', placeholder: '8123', hint: '8123 plain · 8443 TLS' },
      { key: 'database', label: 'Database', type: 'text', section: 'endpoint', placeholder: 'velda_analytics' },
      { key: 'base_path', label: 'Base Path', type: 'text', section: 'endpoint', placeholder: 'optional path prefix' },
      { key: 'username', label: 'Username', type: 'text', section: 'auth', placeholder: 'default' },
      { key: 'password', label: 'Password', type: 'password', section: 'auth', placeholder: '••••••••' },
    ],
  },
  {
    kind: 'elasticsearch',
    name: 'Elasticsearch / OpenSearch',
    category: 'Observability',
    iconUrl: elasticsearchIcon,
    tagline: 'Bulk NDJSON HTTP transport for gateway access & security logs',
    description: 'Elasticsearch and OpenSearch _bulk ingestion transport supporting API Key, Bearer, and Basic Auth.',
    tags: ['Bulk API', 'Full-Text', 'SIEM'],
    defaultSecurity: 'plain',
    defaultSettings: { host: '127.0.0.1', port: 9200, index: 'velda-logs' },
    fields: [
      { key: 'host', label: 'Node Host', type: 'text', section: 'endpoint', required: true, placeholder: '127.0.0.1' },
      { key: 'port', label: 'HTTP Port', type: 'number', section: 'endpoint', placeholder: '9200' },
      { key: 'index', label: 'Default Index / Data Stream', type: 'text', section: 'endpoint', placeholder: 'velda-logs' },
      { key: 'base_path', label: 'Base Path', type: 'text', section: 'endpoint', placeholder: 'optional proxy prefix' },
      { key: 'api_key', label: 'Elastic API Key', type: 'password', section: 'auth', placeholder: 'base64 ApiKey' },
      { key: 'bearer_token', label: 'Bearer Token', type: 'password', section: 'auth', placeholder: '••••••••' },
      { key: 'username', label: 'Basic Username', type: 'text', section: 'auth', placeholder: 'elastic' },
      { key: 'password', label: 'Basic Password', type: 'password', section: 'auth', placeholder: '••••••••' },
    ],
  },
  {
    kind: 'statsd',
    name: 'StatsD / DogStatsD',
    category: 'Observability',
    iconUrl: statsdIcon,
    tagline: 'UDP fire-and-forget metrics transport',
    description: 'Low-overhead UDP StatsD / DogStatsD datagram transport for metrics_exporter.',
    tags: ['UDP', 'DogStatsD', 'StatsD'],
    defaultSecurity: 'plain',
    allowedSecurity: ['plain'],
    defaultSettings: { host: '127.0.0.1', port: 8125, flavor: 'dogstatsd', prefix: 'velda' },
    fields: [
      { key: 'host', label: 'StatsD Agent Host', type: 'text', section: 'endpoint', required: true, placeholder: '127.0.0.1' },
      { key: 'port', label: 'UDP Port', type: 'number', section: 'endpoint', placeholder: '8125' },
      {
        key: 'flavor',
        label: 'StatsD Flavor',
        type: 'select',
        section: 'options',
        options: [
          { value: 'dogstatsd', label: 'dogstatsd — Datadog tagged syntax (#tag:val)' },
          { value: 'standard', label: 'standard — Classic Etsy StatsD' },
        ],
      },
      { key: 'prefix', label: 'Metric Prefix', type: 'text', section: 'options', placeholder: 'velda' },
    ],
  },

  // ── Streaming ──────────────────────────────────────────────────────────────
  {
    kind: 'kafka',
    name: 'Apache Kafka',
    category: 'Streaming',
    iconUrl: kafkaIcon,
    tagline: 'High-throughput binary Kafka wire protocol producer',
    description: 'Native Kafka Produce v3/v7 transport with multi-broker bootstrap and SASL authentication.',
    tags: ['Streaming', 'SASL', 'High-Throughput'],
    defaultSecurity: 'plain',
    defaultSettings: { brokers: ['127.0.0.1:9092'], client_id: 'velda-edge', sasl_mechanism: 'none' },
    fields: [
      {
        key: 'brokers',
        label: 'Bootstrap Brokers',
        type: 'string_list',
        section: 'endpoint',
        required: true,
        placeholder: '10.0.0.10:9092, 10.0.0.11:9092',
        hint: 'comma-separated host:port list',
      },
      { key: 'client_id', label: 'Client ID', type: 'text', section: 'options', placeholder: 'velda-edge' },
      {
        key: 'sasl_mechanism',
        label: 'SASL Mechanism',
        type: 'select',
        section: 'auth',
        options: [
          { value: 'none', label: 'none — Unauthenticated' },
          { value: 'PLAIN', label: 'PLAIN — SASL/PLAIN' },
          { value: 'SCRAM-SHA-256', label: 'SCRAM-SHA-256' },
          { value: 'SCRAM-SHA-512', label: 'SCRAM-SHA-512' },
        ],
      },
      { key: 'sasl_username', label: 'SASL Username', type: 'text', section: 'auth', placeholder: 'kafka-producer' },
      { key: 'sasl_password', label: 'SASL Password', type: 'password', section: 'auth', placeholder: '••••••••' },
    ],
  },
  {
    kind: 'nats',
    name: 'NATS JetStream',
    category: 'Streaming',
    iconUrl: natsIcon,
    tagline: 'Cloud-native messaging and JetStream KV store',
    description: 'Lightweight NATS transport for real-time event streaming and JetStream Key-Value buckets.',
    tags: ['CNCF', 'JetStream', 'KV'],
    defaultSecurity: 'plain',
    allowedSecurity: ['plain', 'start_tls'],
    defaultSettings: { host: '127.0.0.1', port: 4222 },
    fields: [
      { key: 'host', label: 'NATS Server Host', type: 'text', section: 'endpoint', required: true, placeholder: '127.0.0.1' },
      { key: 'port', label: 'Client Port', type: 'number', section: 'endpoint', placeholder: '4222' },
      { key: 'bucket', label: 'JetStream KV Bucket', type: 'text', section: 'options', placeholder: 'velda_state' },
      { key: 'token', label: 'Auth Token', type: 'password', section: 'auth', placeholder: 'optional NATS token' },
      { key: 'username', label: 'Username', type: 'text', section: 'auth', placeholder: 'optional' },
      { key: 'password', label: 'Password', type: 'password', section: 'auth', placeholder: '••••••••' },
    ],
  },

  // ── Storage ────────────────────────────────────────────────────────────────
  {
    kind: 's3',
    name: 'Amazon S3 / MinIO',
    category: 'Storage',
    iconUrl: s3Icon,
    tagline: 'SigV4 object storage archive for Parquet / NDJSON logs',
    description: 'AWS S3, Cloudflare R2, and MinIO object storage transport with native SigV4 signing.',
    tags: ['SigV4', 'Object Archive', 'MinIO / R2'],
    defaultSecurity: 'tls',
    defaultSettings: { host: 's3.us-east-1.amazonaws.com', port: 443, region: 'us-east-1', bucket: 'velda-archive', addressing_style: 'virtual_hosted' },
    fields: [
      { key: 'host', label: 'S3 Endpoint Host', type: 'text', section: 'endpoint', required: true, placeholder: 's3.us-east-1.amazonaws.com' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '443' },
      { key: 'region', label: 'AWS Region', type: 'text', section: 'endpoint', required: true, placeholder: 'us-east-1' },
      { key: 'bucket', label: 'Target Bucket', type: 'text', section: 'endpoint', required: true, placeholder: 'velda-archive' },
      {
        key: 'addressing_style',
        label: 'Addressing Style',
        type: 'select',
        section: 'options',
        options: [
          { value: 'virtual_hosted', label: 'virtual_hosted — bucket.s3.region.amazonaws.com' },
          { value: 'path', label: 'path — host/bucket (MinIO / LocalStack)' },
        ],
      },
      { key: 'access_key_id', label: 'Access Key ID', type: 'text', section: 'auth', required: true, placeholder: 'AKIA...' },
      { key: 'secret_access_key', label: 'Secret Access Key', type: 'password', section: 'auth', required: true, placeholder: '••••••••' },
      { key: 'session_token', label: 'Session Token (STS)', type: 'password', section: 'auth', placeholder: 'optional temporary token' },
    ],
  },

  // ── Database ───────────────────────────────────────────────────────────────
  {
    kind: 'postgres',
    name: 'PostgreSQL',
    category: 'Database',
    iconUrl: postgresIcon,
    tagline: 'Native PostgreSQL wire v3 connection pool',
    description: 'Direct PostgreSQL backend transport for API key registries, metering, and audit sinks.',
    tags: ['SQL', 'Wire v3', 'SCRAM-SHA-256'],
    defaultSecurity: 'plain',
    allowedSecurity: ['plain', 'start_tls'],
    defaultSettings: { host: '127.0.0.1', port: 5432, database: 'velda', username: 'velda', application_name: 'velda-edge' },
    fields: [
      { key: 'host', label: 'PostgreSQL Host', type: 'text', section: 'endpoint', required: true, placeholder: '127.0.0.1' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '5432' },
      { key: 'database', label: 'Database Name', type: 'text', section: 'endpoint', required: true, placeholder: 'velda' },
      { key: 'username', label: 'Username', type: 'text', section: 'auth', required: true, placeholder: 'velda' },
      { key: 'password', label: 'Password', type: 'password', section: 'auth', placeholder: '••••••••' },
      { key: 'application_name', label: 'Application Name', type: 'text', section: 'options', placeholder: 'velda-edge' },
    ],
  },
  {
    kind: 'mysql',
    name: 'MySQL / MariaDB',
    category: 'Database',
    iconUrl: mysqlIcon,
    tagline: 'Native MySQL binary protocol connection pool',
    description: 'Direct MySQL / MariaDB transport for edge lookup tables and policy storage.',
    tags: ['SQL', 'MySQL 8', 'MariaDB'],
    defaultSecurity: 'plain',
    allowedSecurity: ['plain', 'start_tls'],
    defaultSettings: { host: '127.0.0.1', port: 3306, database: 'velda', username: 'velda' },
    fields: [
      { key: 'host', label: 'MySQL Host', type: 'text', section: 'endpoint', required: true, placeholder: '127.0.0.1' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '3306' },
      { key: 'database', label: 'Schema / Database', type: 'text', section: 'endpoint', required: true, placeholder: 'velda' },
      { key: 'username', label: 'Username', type: 'text', section: 'auth', required: true, placeholder: 'velda' },
      { key: 'password', label: 'Password', type: 'password', section: 'auth', placeholder: '••••••••' },
    ],
  },
  {
    kind: 'dynamodb',
    name: 'Amazon DynamoDB',
    category: 'Database',
    iconUrl: dynamodbIcon,
    tagline: 'AWS DynamoDB SigV4 NoSQL key-value store',
    description: 'Serverless DynamoDB HTTP transport with native SigV4 signing for edge quota and token state.',
    tags: ['AWS', 'NoSQL', 'SigV4'],
    defaultSecurity: 'tls',
    defaultSettings: { host: 'dynamodb.us-east-1.amazonaws.com', port: 443, region: 'us-east-1' },
    fields: [
      { key: 'host', label: 'DynamoDB Endpoint Host', type: 'text', section: 'endpoint', required: true, placeholder: 'dynamodb.us-east-1.amazonaws.com' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '443', hint: '443 AWS · 8000 DynamoDB Local' },
      { key: 'region', label: 'AWS Region', type: 'text', section: 'endpoint', required: true, placeholder: 'us-east-1' },
      { key: 'access_key_id', label: 'Access Key ID', type: 'text', section: 'auth', placeholder: 'AKIA...' },
      { key: 'secret_access_key', label: 'Secret Access Key', type: 'password', section: 'auth', placeholder: '••••••••' },
      { key: 'session_token', label: 'Session Token (STS)', type: 'password', section: 'auth', placeholder: 'optional' },
    ],
  },

  // ── Secrets / Identity ─────────────────────────────────────────────────────
  {
    kind: 'vault',
    name: 'HashiCorp Vault / OpenBao',
    category: 'Secrets / Identity',
    iconUrl: vaultIcon,
    tagline: 'Secrets engine, dynamic credentials & PKI',
    description: 'Vault / OpenBao HTTP transport with Token, AppRole, or mTLS-only authentication and namespace isolation.',
    tags: ['Secrets', 'AppRole', 'PKI'],
    defaultSecurity: 'tls',
    defaultSettings: { host: 'vault.internal', port: 8200, _auth_mode: 'none', auth_mount: 'approle' },
    fields: [
      { key: 'host', label: 'Vault Host', type: 'text', section: 'endpoint', required: true, placeholder: 'vault.internal' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '8200' },
      {
        key: '_auth_mode',
        label: 'Auth Method',
        type: 'select',
        section: 'auth',
        uiOnly: true,
        options: [
          { value: 'none', label: 'none — Unauthenticated / mTLS only' },
          { value: 'token', label: 'token — Static / Periodic Vault Token' },
          { value: 'approle', label: 'approle — AppRole Role ID + Secret ID' },
        ],
      },
      { key: 'token', label: 'Vault Token', type: 'password', section: 'auth', required: true, placeholder: 'hvs....', showWhen: { key: '_auth_mode', equals: 'token' } },
      { key: 'role_id', label: 'AppRole Role ID', type: 'text', section: 'auth', required: true, placeholder: 'role-uuid', showWhen: { key: '_auth_mode', equals: 'approle' } },
      { key: 'secret_id', label: 'AppRole Secret ID', type: 'password', section: 'auth', required: true, placeholder: 'secret-uuid', showWhen: { key: '_auth_mode', equals: 'approle' } },
      { key: 'auth_mount', label: 'AppRole Mount Path', type: 'text', section: 'options', placeholder: 'approle', showWhen: { key: '_auth_mode', equals: 'approle' } },
      { key: 'namespace', label: 'Vault Namespace', type: 'text', section: 'options', placeholder: 'optional enterprise namespace' },
    ],
  },
  {
    kind: 'aws_secrets_manager',
    name: 'AWS Secrets Manager',
    category: 'Secrets / Identity',
    iconUrl: awsSecretsManagerIcon,
    tagline: 'Managed AWS secrets & key rotation over SigV4',
    description: 'Fetch rotating API keys, JWT signing keys, and upstream credentials from AWS Secrets Manager.',
    tags: ['AWS', 'SigV4', 'Rotation'],
    defaultSecurity: 'tls',
    defaultSettings: { host: 'secretsmanager.us-east-1.amazonaws.com', port: 443, region: 'us-east-1' },
    fields: [
      { key: 'host', label: 'Secrets Manager Host', type: 'text', section: 'endpoint', required: true, placeholder: 'secretsmanager.us-east-1.amazonaws.com' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '443' },
      { key: 'region', label: 'AWS Region', type: 'text', section: 'endpoint', required: true, placeholder: 'us-east-1' },
      { key: 'access_key_id', label: 'Access Key ID', type: 'text', section: 'auth', required: true, placeholder: 'AKIA...' },
      { key: 'secret_access_key', label: 'Secret Access Key', type: 'password', section: 'auth', required: true, placeholder: '••••••••' },
      { key: 'session_token', label: 'Session Token (STS)', type: 'password', section: 'auth', placeholder: 'optional' },
    ],
  },
  {
    kind: 'keycloak',
    name: 'Keycloak',
    category: 'Secrets / Identity',
    iconUrl: keycloakIcon,
    tagline: 'Open-source IAM, JWKS & OAuth2 token introspection',
    description: 'Connect Velda Edge jwt_auth and oauth2_introspection plugins directly to a Keycloak server. Configure custom realm paths via each plugin Override Path.',
    tags: ['CNCF', 'OIDC', 'Introspection'],
    defaultSecurity: 'tls',
    defaultSettings: { host: 'keycloak.internal', port: 8443 },
    fields: [
      { key: 'host', label: 'Keycloak Host', type: 'text', section: 'endpoint', required: true, placeholder: 'keycloak.internal' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '8443' },
      { key: 'client_id', label: 'Introspection Client ID', type: 'text', section: 'auth', placeholder: 'velda-gateway' },
      { key: 'client_secret', label: 'Introspection Client Secret', type: 'password', section: 'auth', placeholder: '••••••••' },
      { key: 'bearer_token', label: 'Bearer Token (optional)', type: 'password', section: 'auth', placeholder: 'optional' },
      { key: 'headers', label: 'Custom Headers', type: 'headers_map', section: 'options' },
    ],
  },
  {
    kind: 'hydra',
    name: 'Ory Hydra',
    category: 'Secrets / Identity',
    iconUrl: hydraIcon,
    tagline: 'Cloud-native OAuth 2.0 & OpenID Connect server',
    description: 'High-speed Ory Hydra admin/introspection transport for Velda Edge OAuth2 introspection.',
    tags: ['Ory', 'OAuth2', 'RFC 7662'],
    defaultSecurity: 'plain',
    defaultSettings: { host: 'hydra.internal', port: 4445 },
    fields: [
      { key: 'host', label: 'Hydra Admin Host', type: 'text', section: 'endpoint', required: true, placeholder: 'hydra.internal' },
      { key: 'port', label: 'Admin Port', type: 'number', section: 'endpoint', placeholder: '4445' },
      { key: 'client_id', label: 'Client ID', type: 'text', section: 'auth', placeholder: 'velda-edge' },
      { key: 'client_secret', label: 'Client Secret', type: 'password', section: 'auth', placeholder: '••••••••' },
      { key: 'bearer_token', label: 'Bearer Token', type: 'password', section: 'auth', placeholder: 'optional' },
      { key: 'headers', label: 'Custom Headers', type: 'headers_map', section: 'options' },
    ],
  },
  {
    kind: 'authelia',
    name: 'Authelia',
    category: 'Secrets / Identity',
    iconUrl: autheliaIcon,
    tagline: 'Self-hosted SSO, ForwardAuth & OIDC provider',
    description: 'Authelia transport for edge forward-auth verification and OIDC token validation.',
    tags: ['ForwardAuth', 'SSO', 'Self-Hosted'],
    defaultSecurity: 'tls',
    defaultSettings: { host: 'authelia.internal', port: 9091 },
    fields: [
      { key: 'host', label: 'Authelia Host', type: 'text', section: 'endpoint', required: true, placeholder: 'authelia.internal' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '9091' },
      { key: 'client_id', label: 'OIDC Client ID', type: 'text', section: 'auth', placeholder: 'velda-edge' },
      { key: 'client_secret', label: 'OIDC Client Secret', type: 'password', section: 'auth', placeholder: '••••••••' },
      { key: 'bearer_token', label: 'Bearer Token', type: 'password', section: 'auth', placeholder: 'optional' },
      { key: 'headers', label: 'Custom Headers', type: 'headers_map', section: 'options' },
    ],
  },
  {
    kind: 'okta',
    name: 'Okta',
    category: 'Secrets / Identity',
    iconUrl: oktaIcon,
    tagline: 'Enterprise Okta Authorization Server & JWKS',
    description: 'Okta OAuth2/OIDC transport for enterprise JWT verification and RFC 7662 introspection.',
    tags: ['Enterprise', 'OIDC', 'JWKS'],
    defaultSecurity: 'tls',
    defaultSettings: { host: 'example.okta.com', port: 443 },
    fields: [
      { key: 'host', label: 'Okta Domain', type: 'text', section: 'endpoint', required: true, placeholder: 'dev-123456.okta.com' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '443' },
      { key: 'client_id', label: 'Okta Client ID', type: 'text', section: 'auth', placeholder: '0oa...' },
      { key: 'client_secret', label: 'Okta Client Secret', type: 'password', section: 'auth', placeholder: '••••••••' },
      { key: 'bearer_token', label: 'SSWS / Bearer Token', type: 'password', section: 'auth', placeholder: 'optional' },
      { key: 'headers', label: 'Custom Headers', type: 'headers_map', section: 'options' },
    ],
  },
  {
    kind: 'auth0',
    name: 'Auth0',
    category: 'Secrets / Identity',
    iconUrl: auth0Icon,
    tagline: 'Auth0 tenant JWKS & token introspection',
    description: 'Auth0 cloud identity transport for edge JWT verification and API audience enforcement.',
    tags: ['Auth0', 'JWT', 'OIDC'],
    defaultSecurity: 'tls',
    defaultSettings: { host: 'example.us.auth0.com', port: 443 },
    fields: [
      { key: 'host', label: 'Auth0 Tenant Domain', type: 'text', section: 'endpoint', required: true, placeholder: 'my-tenant.us.auth0.com' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '443' },
      { key: 'client_id', label: 'Application Client ID', type: 'text', section: 'auth', placeholder: 'auth0-client-id' },
      { key: 'client_secret', label: 'Application Client Secret', type: 'password', section: 'auth', placeholder: '••••••••' },
      { key: 'bearer_token', label: 'Management Bearer Token', type: 'password', section: 'auth', placeholder: 'optional' },
      { key: 'headers', label: 'Custom Headers', type: 'headers_map', section: 'options' },
    ],
  },
  {
    kind: 'entra_id',
    name: 'Microsoft Entra ID',
    category: 'Secrets / Identity',
    iconUrl: entraIdIcon,
    tagline: 'Azure AD / Microsoft Entra ID tenant OIDC',
    description: 'Microsoft Entra ID transport for Azure enterprise JWT / JWKS verification at the edge.',
    tags: ['Azure', 'Enterprise', 'OIDC'],
    defaultSecurity: 'tls',
    defaultSettings: { host: 'login.microsoftonline.com', port: 443 },
    fields: [
      { key: 'host', label: 'Entra ID Host', type: 'text', section: 'endpoint', required: true, placeholder: 'login.microsoftonline.com' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '443' },
      { key: 'client_id', label: 'Application (Client) ID', type: 'text', section: 'auth', placeholder: 'xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx' },
      { key: 'client_secret', label: 'Client Secret Value', type: 'password', section: 'auth', placeholder: '••••••••' },
      { key: 'bearer_token', label: 'Bearer Token', type: 'password', section: 'auth', placeholder: 'optional' },
      { key: 'headers', label: 'Custom Headers', type: 'headers_map', section: 'options' },
    ],
  },
  {
    kind: 'cognito',
    name: 'Amazon Cognito',
    category: 'Secrets / Identity',
    iconUrl: cognitoIcon,
    tagline: 'AWS Cognito User Pool JWKS & OAuth2',
    description: 'Amazon Cognito User Pool transport for edge JWT validation and token introspection.',
    tags: ['AWS', 'User Pool', 'JWT'],
    defaultSecurity: 'tls',
    defaultSettings: { host: 'cognito-idp.us-east-1.amazonaws.com', port: 443 },
    fields: [
      { key: 'host', label: 'Cognito IDP Host', type: 'text', section: 'endpoint', required: true, placeholder: 'cognito-idp.us-east-1.amazonaws.com' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '443' },
      { key: 'client_id', label: 'App Client ID', type: 'text', section: 'auth', placeholder: 'cognito-app-client-id' },
      { key: 'client_secret', label: 'App Client Secret', type: 'password', section: 'auth', placeholder: '••••••••' },
      { key: 'bearer_token', label: 'Bearer Token', type: 'password', section: 'auth', placeholder: 'optional' },
      { key: 'headers', label: 'Custom Headers', type: 'headers_map', section: 'options' },
    ],
  },
  {
    kind: 'oidc',
    name: 'Generic OpenID Connect',
    category: 'Secrets / Identity',
    iconUrl: oidcIcon,
    tagline: 'Standard RFC 8414 / OIDC Discovery & Introspection',
    description: 'Generic standards-compliant OpenID Connect transport for any custom OAuth2/OIDC identity server.',
    tags: ['OIDC', 'RFC 8414', 'JWKS'],
    defaultSecurity: 'tls',
    defaultSettings: { host: 'idp.example.com', port: 443 },
    fields: [
      { key: 'host', label: 'Identity Provider Host', type: 'text', section: 'endpoint', required: true, placeholder: 'idp.example.com' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '443' },
      { key: 'client_id', label: 'Client ID', type: 'text', section: 'auth', placeholder: 'velda-edge' },
      { key: 'client_secret', label: 'Client Secret', type: 'password', section: 'auth', placeholder: '••••••••' },
      { key: 'bearer_token', label: 'Bearer Token', type: 'password', section: 'auth', placeholder: 'optional' },
      { key: 'headers', label: 'Custom Headers', type: 'headers_map', section: 'options' },
    ],
  },

  // ── Serverless / FaaS ──────────────────────────────────────────────────────
  {
    kind: 'aws_lambda',
    name: 'AWS Lambda',
    category: 'Serverless / FaaS',
    iconUrl: awsLambdaIcon,
    tagline: 'AWS Lambda SigV4 invocation (sync & async)',
    description: 'Invoke AWS Lambda functions directly with native AWS SigV4 signing, alias qualifiers, API Gateway v2 event mapping, and LocalStack override support.',
    tags: ['AWS', 'SigV4', 'FaaS'],
    defaultSecurity: 'tls',
    defaultSettings: { region: 'us-east-1', default_function: 'my-function' },
    fields: [
      { key: 'region', label: 'AWS Region', type: 'text', section: 'endpoint', required: true, placeholder: 'us-east-1' },
      { key: 'host', label: 'Custom Host Override', type: 'text', section: 'endpoint', placeholder: 'optional (default lambda.<region>.amazonaws.com)' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '443' },
      { key: 'default_function', label: 'Default Function Name / ARN', type: 'text', section: 'endpoint', placeholder: 'order-processor' },
      { key: 'qualifier', label: 'Default Qualifier (Alias / Version)', type: 'text', section: 'endpoint', placeholder: 'prod or $LATEST' },
      { key: 'access_key_id', label: 'AWS Access Key ID', type: 'text', section: 'auth', placeholder: 'AKIA...' },
      { key: 'secret_access_key', label: 'AWS Secret Access Key', type: 'password', section: 'auth', placeholder: '••••••••' },
      { key: 'session_token', label: 'STS Session Token', type: 'password', section: 'auth', placeholder: 'optional temporary token' },
      { key: 'headers', label: 'Custom Headers', type: 'headers_map', section: 'options' },
    ],
  },
  {
    kind: 'gcp_cloud_functions',
    name: 'GCP Cloud Functions',
    category: 'Serverless / FaaS',
    iconUrl: gcpCloudFunctionsIcon,
    tagline: 'Google Cloud Functions (Gen1 / Gen2)',
    description: 'Pooled HTTPS transport for Google Cloud Functions HTTP triggers with region + project auto-addressing and Bearer/OIDC auth.',
    tags: ['GCP', 'Cloud Functions', 'FaaS'],
    defaultSecurity: 'tls',
    defaultSettings: { region: 'us-central1', project_id: 'my-gcp-project' },
    fields: [
      { key: 'region', label: 'GCP Region', type: 'text', section: 'endpoint', placeholder: 'us-central1' },
      { key: 'project_id', label: 'GCP Project ID', type: 'text', section: 'endpoint', placeholder: 'my-gcp-project' },
      { key: 'host', label: 'Custom Host Override', type: 'text', section: 'endpoint', placeholder: 'optional (Gen2 *.a.run.app or custom domain)' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '443' },
      { key: 'default_function', label: 'Default Function Name', type: 'text', section: 'endpoint', placeholder: 'process-webhook' },
      { key: 'bearer_token', label: 'OIDC / Bearer Token', type: 'password', section: 'auth', placeholder: 'optional' },
      { key: 'api_key', label: 'API Key', type: 'password', section: 'auth', placeholder: 'optional' },
      { key: 'headers', label: 'Custom Headers', type: 'headers_map', section: 'options' },
    ],
  },
  {
    kind: 'gcp_cloud_run',
    name: 'GCP Cloud Run',
    category: 'Serverless / FaaS',
    iconUrl: gcpCloudRunIcon,
    tagline: 'Google Cloud Run serverless containers',
    description: 'Invoke Google Cloud Run serverless HTTP services over pooled keep-alive HTTPS connections.',
    tags: ['GCP', 'Cloud Run', 'Containers'],
    defaultSecurity: 'tls',
    defaultSettings: { host: 'my-service-xyz.a.run.app', port: 443 },
    fields: [
      { key: 'host', label: 'Cloud Run Host', type: 'text', section: 'endpoint', required: true, placeholder: 'my-service-xyz.a.run.app' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '443' },
      { key: 'base_path', label: 'Base Path', type: 'text', section: 'endpoint', placeholder: 'optional, e.g. /v1' },
      { key: 'bearer_token', label: 'OIDC / Bearer Token', type: 'password', section: 'auth', placeholder: 'optional' },
      { key: 'headers', label: 'Custom Headers', type: 'headers_map', section: 'options' },
    ],
  },
  {
    kind: 'azure_functions',
    name: 'Azure Functions',
    category: 'Serverless / FaaS',
    iconUrl: azureFunctionsIcon,
    tagline: 'Microsoft Azure Functions HTTP triggers',
    description: 'Invoke Microsoft Azure Functions with automatic /api routing, x-functions-key host/function auth, or Entra ID Bearer tokens.',
    tags: ['Azure', 'Functions', 'FaaS'],
    defaultSecurity: 'tls',
    defaultSettings: { host: 'my-app.azurewebsites.net', port: 443, base_path: '/api' },
    fields: [
      { key: 'host', label: 'Function App Host', type: 'text', section: 'endpoint', required: true, placeholder: 'my-app.azurewebsites.net' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '443' },
      { key: 'base_path', label: 'Route Prefix', type: 'text', section: 'endpoint', placeholder: '/api' },
      { key: 'default_function', label: 'Default Function Name', type: 'text', section: 'endpoint', placeholder: 'HttpTrigger1' },
      { key: 'api_key', label: 'Function / Host Key (x-functions-key)', type: 'password', section: 'auth', placeholder: '••••••••' },
      { key: 'bearer_token', label: 'Entra ID Bearer Token', type: 'password', section: 'auth', placeholder: 'optional' },
      { key: 'headers', label: 'Custom Headers', type: 'headers_map', section: 'options' },
    ],
  },
  {
    kind: 'cloudflare_workers',
    name: 'Cloudflare Workers',
    category: 'Serverless / FaaS',
    iconUrl: cloudflareWorkersIcon,
    tagline: 'Cloudflare Workers edge isolates',
    description: 'Invoke Cloudflare Workers with optional Cloudflare Access service tokens (CF-Access-Client-Id/Secret), Bearer, or HMAC headers.',
    tags: ['Cloudflare', 'Workers', 'Edge'],
    defaultSecurity: 'tls',
    defaultSettings: { host: 'my-worker.example.workers.dev', port: 443 },
    fields: [
      { key: 'host', label: 'Workers Host', type: 'text', section: 'endpoint', required: true, placeholder: 'my-worker.example.workers.dev' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '443' },
      { key: 'base_path', label: 'Base Path', type: 'text', section: 'endpoint', placeholder: 'optional' },
      { key: 'client_id', label: 'CF-Access-Client-Id', type: 'text', section: 'auth', placeholder: 'optional Zero Trust service token ID' },
      { key: 'client_secret', label: 'CF-Access-Client-Secret', type: 'password', section: 'auth', placeholder: '••••••••' },
      { key: 'bearer_token', label: 'Bearer Token', type: 'password', section: 'auth', placeholder: 'optional' },
      { key: 'headers', label: 'Custom Headers', type: 'headers_map', section: 'options' },
    ],
  },
  {
    kind: 'vercel_functions',
    name: 'Vercel Functions',
    category: 'Serverless / FaaS',
    iconUrl: vercelFunctionsIcon,
    tagline: 'Vercel Serverless & Edge Functions',
    description: 'Invoke Vercel Functions with optional Deployment Protection Bypass header (x-vercel-protection-bypass) and Bearer auth.',
    tags: ['Vercel', 'Edge', 'FaaS'],
    defaultSecurity: 'tls',
    defaultSettings: { host: 'my-app.vercel.app', port: 443, base_path: '/api' },
    fields: [
      { key: 'host', label: 'Vercel Deployment Host', type: 'text', section: 'endpoint', required: true, placeholder: 'my-app.vercel.app' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '443' },
      { key: 'base_path', label: 'API Base Path', type: 'text', section: 'endpoint', placeholder: '/api' },
      { key: 'api_key', label: 'Protection Bypass Secret', type: 'password', section: 'auth', placeholder: 'optional x-vercel-protection-bypass' },
      { key: 'bearer_token', label: 'Bearer Token', type: 'password', section: 'auth', placeholder: 'optional' },
      { key: 'headers', label: 'Custom Headers', type: 'headers_map', section: 'options' },
    ],
  },
  {
    kind: 'supabase_edge',
    name: 'Supabase Edge Functions',
    category: 'Serverless / FaaS',
    iconUrl: supabaseEdgeIcon,
    tagline: 'Supabase globally distributed Deno functions',
    description: 'Invoke Supabase Edge Functions under /functions/v1 with native apikey and service_role/anon Bearer authorization.',
    tags: ['Supabase', 'Deno', 'Edge'],
    defaultSecurity: 'tls',
    defaultSettings: { host: 'project-ref.supabase.co', port: 443, base_path: '/functions/v1' },
    fields: [
      { key: 'host', label: 'Supabase Project Host', type: 'text', section: 'endpoint', required: true, placeholder: 'abcdefghijklmno.supabase.co' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '443' },
      { key: 'base_path', label: 'Functions Base Path', type: 'text', section: 'endpoint', placeholder: '/functions/v1' },
      { key: 'default_function', label: 'Default Function Slug', type: 'text', section: 'endpoint', placeholder: 'hello-world' },
      { key: 'api_key', label: 'Supabase API Key (apikey)', type: 'password', section: 'auth', placeholder: 'anon or service_role key' },
      { key: 'bearer_token', label: 'Authorization Bearer JWT', type: 'password', section: 'auth', placeholder: 'optional JWT' },
      { key: 'headers', label: 'Custom Headers', type: 'headers_map', section: 'options' },
    ],
  },
  {
    kind: 'deno_deploy',
    name: 'Deno Deploy',
    category: 'Serverless / FaaS',
    iconUrl: denoDeployIcon,
    tagline: 'Deno Deploy global V8 isolate runtime',
    description: 'Invoke Deno Deploy serverless endpoints with persistent TLS pooling and Bearer or API Key auth.',
    tags: ['Deno', 'V8', 'Edge'],
    defaultSecurity: 'tls',
    defaultSettings: { host: 'my-app.deno.dev', port: 443 },
    fields: [
      { key: 'host', label: 'Deno Deploy Host', type: 'text', section: 'endpoint', required: true, placeholder: 'my-app.deno.dev' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '443' },
      { key: 'base_path', label: 'Base Path', type: 'text', section: 'endpoint', placeholder: 'optional' },
      { key: 'bearer_token', label: 'Bearer Token', type: 'password', section: 'auth', placeholder: 'optional' },
      { key: 'api_key', label: 'API Key', type: 'password', section: 'auth', placeholder: 'optional' },
      { key: 'headers', label: 'Custom Headers', type: 'headers_map', section: 'options' },
    ],
  },
  {
    kind: 'fastly_compute',
    name: 'Fastly Compute',
    category: 'Serverless / FaaS',
    iconUrl: fastlyComputeIcon,
    tagline: 'Fastly Compute WebAssembly edge services',
    description: 'Invoke Fastly Compute edge services with native Fastly-Key or Bearer authentication.',
    tags: ['Fastly', 'Wasm', 'Edge'],
    defaultSecurity: 'tls',
    defaultSettings: { host: 'my-service.edgecompute.app', port: 443 },
    fields: [
      { key: 'host', label: 'Compute Service Host', type: 'text', section: 'endpoint', required: true, placeholder: 'my-service.edgecompute.app' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '443' },
      { key: 'base_path', label: 'Base Path', type: 'text', section: 'endpoint', placeholder: 'optional' },
      { key: 'api_key', label: 'Fastly-Key', type: 'password', section: 'auth', placeholder: 'optional' },
      { key: 'bearer_token', label: 'Bearer Token', type: 'password', section: 'auth', placeholder: 'optional' },
      { key: 'headers', label: 'Custom Headers', type: 'headers_map', section: 'options' },
    ],
  },
  {
    kind: 'netlify_functions',
    name: 'Netlify Functions',
    category: 'Serverless / FaaS',
    iconUrl: netlifyFunctionsIcon,
    tagline: 'Netlify Serverless & Edge Functions',
    description: 'Invoke Netlify Functions under /.netlify/functions with keep-alive TLS pooling and Bearer/API key auth.',
    tags: ['Netlify', 'Functions', 'Edge'],
    defaultSecurity: 'tls',
    defaultSettings: { host: 'my-site.netlify.app', port: 443, base_path: '/.netlify/functions' },
    fields: [
      { key: 'host', label: 'Netlify Site Host', type: 'text', section: 'endpoint', required: true, placeholder: 'my-site.netlify.app' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '443' },
      { key: 'base_path', label: 'Functions Base Path', type: 'text', section: 'endpoint', placeholder: '/.netlify/functions' },
      { key: 'default_function', label: 'Default Function Name', type: 'text', section: 'endpoint', placeholder: 'hello' },
      { key: 'bearer_token', label: 'Bearer Token', type: 'password', section: 'auth', placeholder: 'optional' },
      { key: 'api_key', label: 'API Key', type: 'password', section: 'auth', placeholder: 'optional' },
      { key: 'headers', label: 'Custom Headers', type: 'headers_map', section: 'options' },
    ],
  },
  {
    kind: 'openwhisk',
    name: 'Apache OpenWhisk',
    category: 'Serverless / FaaS',
    iconUrl: openwhiskIcon,
    tagline: 'Self-hosted Apache OpenWhisk actions & web actions',
    description: 'Invoke Apache OpenWhisk actions (blocking sync or non-blocking async) or Web Actions with Basic API key authentication.',
    tags: ['OpenWhisk', 'Self-hosted', 'FaaS'],
    defaultSecurity: 'tls',
    defaultSettings: { host: 'openwhisk.internal', port: 443, namespace: '_', web_action: false },
    fields: [
      { key: 'host', label: 'OpenWhisk API Host', type: 'text', section: 'endpoint', required: true, placeholder: 'openwhisk.internal' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '443' },
      { key: 'namespace', label: 'Namespace', type: 'text', section: 'endpoint', placeholder: '_' },
      { key: 'default_function', label: 'Default Action Name', type: 'text', section: 'endpoint', placeholder: 'pkg/my-action' },
      { key: 'web_action', label: 'Use Web Action (/api/v1/web)', type: 'boolean', section: 'options' },
      { key: 'api_key', label: 'OpenWhisk API Key (user:pass)', type: 'password', section: 'auth', placeholder: 'uuid:secret' },
      { key: 'headers', label: 'Custom Headers', type: 'headers_map', section: 'options' },
    ],
  },
  {
    kind: 'openfaas',
    name: 'OpenFaaS',
    category: 'Serverless / FaaS',
    iconUrl: openfaasIcon,
    tagline: 'OpenFaaS Kubernetes serverless gateway',
    description: 'Invoke OpenFaaS functions over /function/{fn} (sync) or /async-function/{fn} (async) with Basic Auth and X-Hub-Signature HMAC.',
    tags: ['OpenFaaS', 'Kubernetes', 'FaaS'],
    defaultSecurity: 'plain',
    defaultSettings: { host: 'gateway.openfaas.svc.cluster.local', port: 8080 },
    fields: [
      { key: 'host', label: 'OpenFaaS Gateway Host', type: 'text', section: 'endpoint', required: true, placeholder: 'gateway.openfaas.svc.cluster.local' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '8080' },
      { key: 'default_function', label: 'Default Function Name', type: 'text', section: 'endpoint', placeholder: 'figlet' },
      { key: 'username', label: 'Basic Auth Username', type: 'text', section: 'auth', placeholder: 'admin' },
      { key: 'password', label: 'Basic Auth Password', type: 'password', section: 'auth', placeholder: '••••••••' },
      { key: 'hmac_secret', label: 'HMAC Secret (X-Hub-Signature)', type: 'password', section: 'auth', placeholder: 'optional payload HMAC' },
      { key: 'headers', label: 'Custom Headers', type: 'headers_map', section: 'options' },
    ],
  },
  {
    kind: 'knative',
    name: 'Knative Serving',
    category: 'Serverless / FaaS',
    iconUrl: knativeIcon,
    tagline: 'Kubernetes Knative Serving activator / ingress',
    description: 'Route traffic into Knative Serving services via activator/ingress with automatic Knative virtual Host header injection.',
    tags: ['Knative', 'Kubernetes', 'Serverless'],
    defaultSecurity: 'plain',
    defaultSettings: { host: 'activator-service.knative-serving.svc.cluster.local', port: 80, service_host: 'my-fn.default.example.com' },
    fields: [
      { key: 'host', label: 'Knative Ingress / Activator Host', type: 'text', section: 'endpoint', required: true, placeholder: 'activator-service.knative-serving.svc.cluster.local' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '80' },
      { key: 'service_host', label: 'Knative Service Host Header', type: 'text', section: 'endpoint', required: true, placeholder: 'my-fn.default.example.com' },
      { key: 'base_path', label: 'Base Path', type: 'text', section: 'endpoint', placeholder: 'optional' },
      { key: 'bearer_token', label: 'Bearer Token', type: 'password', section: 'auth', placeholder: 'optional' },
      { key: 'headers', label: 'Custom Headers', type: 'headers_map', section: 'options' },
    ],
  },
  {
    kind: 'alibaba_fc',
    name: 'Alibaba Cloud FC',
    category: 'Serverless / FaaS',
    iconUrl: alibabaFcIcon,
    tagline: 'Alibaba Cloud Function Compute (FC 3.0)',
    description: 'Invoke Alibaba Cloud Function Compute with ACS3-HMAC-SHA256 signing or HTTP trigger Bearer/API-Key auth.',
    tags: ['Alibaba Cloud', 'FC 3.0', 'ACS3'],
    defaultSecurity: 'tls',
    defaultSettings: { region: 'cn-hangzhou', account_id: '1234567890' },
    fields: [
      { key: 'region', label: 'Alibaba Region', type: 'text', section: 'endpoint', placeholder: 'cn-hangzhou' },
      { key: 'account_id', label: 'Account ID', type: 'text', section: 'endpoint', placeholder: '1234567890' },
      { key: 'host', label: 'Custom Trigger Host Override', type: 'text', section: 'endpoint', placeholder: 'optional FC HTTP trigger domain' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '443' },
      { key: 'default_function', label: 'Default Function Name', type: 'text', section: 'endpoint', placeholder: 'my-fc-fn' },
      { key: 'access_key_id', label: 'AccessKey ID (ACS3)', type: 'text', section: 'auth', placeholder: 'optional for ACS3 signing' },
      { key: 'secret_access_key', label: 'AccessKey Secret', type: 'password', section: 'auth', placeholder: '••••••••' },
      { key: 'bearer_token', label: 'Bearer Token (HTTP Trigger)', type: 'password', section: 'auth', placeholder: 'optional' },
      { key: 'headers', label: 'Custom Headers', type: 'headers_map', section: 'options' },
    ],
  },
  {
    kind: 'tencent_scf',
    name: 'Tencent Cloud SCF',
    category: 'Serverless / FaaS',
    iconUrl: tencentScfIcon,
    tagline: 'Tencent Cloud Serverless Cloud Function',
    description: 'Invoke Tencent Cloud SCF via native TC3-HMAC-SHA256 Invoke API or HTTP Function URL triggers.',
    tags: ['Tencent Cloud', 'SCF', 'TC3'],
    defaultSecurity: 'tls',
    defaultSettings: { region: 'ap-guangzhou', namespace: 'default' },
    fields: [
      { key: 'region', label: 'Tencent Region', type: 'text', section: 'endpoint', placeholder: 'ap-guangzhou' },
      { key: 'namespace', label: 'SCF Namespace', type: 'text', section: 'endpoint', placeholder: 'default' },
      { key: 'host', label: 'Custom Function URL Host Override', type: 'text', section: 'endpoint', placeholder: 'optional HTTP function URL host' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '443' },
      { key: 'default_function', label: 'Default Function Name', type: 'text', section: 'endpoint', placeholder: 'my-scf-fn' },
      { key: 'access_key_id', label: 'SecretId (TC3)', type: 'text', section: 'auth', placeholder: 'optional for TC3 Invoke API' },
      { key: 'secret_access_key', label: 'SecretKey', type: 'password', section: 'auth', placeholder: '••••••••' },
      { key: 'bearer_token', label: 'Bearer Token', type: 'password', section: 'auth', placeholder: 'optional' },
      { key: 'headers', label: 'Custom Headers', type: 'headers_map', section: 'options' },
    ],
  },
  {
    kind: 'http_faas',
    name: 'Generic HTTP FaaS',
    category: 'Serverless / FaaS',
    iconUrl: httpFaasIcon,
    tagline: 'Universal HTTP serverless (Modal, RunPod, Fly, Fn, Webhook)',
    description: 'Connect any HTTP-triggered serverless runtime or webhook endpoint with pooled keep-alive transport and flexible Bearer, API Key, Basic, or HMAC-SHA256 auth.',
    tags: ['HTTP', 'Universal', 'Webhook', 'FaaS'],
    defaultSecurity: 'tls',
    defaultSettings: { host: 'faas.internal', port: 443, api_key_header: 'X-Api-Key', hmac_header: 'X-Signature-256' },
    fields: [
      { key: 'host', label: 'Target Host', type: 'text', section: 'endpoint', required: true, placeholder: 'my-fn.modal.run or faas.internal' },
      { key: 'port', label: 'Port', type: 'number', section: 'endpoint', placeholder: '443' },
      { key: 'base_path', label: 'Base Path', type: 'text', section: 'endpoint', placeholder: 'optional, e.g. /invoke' },
      { key: 'default_function', label: 'Default Function Path Segment', type: 'text', section: 'endpoint', placeholder: 'optional' },
      { key: 'bearer_token', label: 'Bearer Token', type: 'password', section: 'auth', placeholder: 'optional' },
      { key: 'api_key_header', label: 'API Key Header Name', type: 'text', section: 'auth', placeholder: 'X-Api-Key' },
      { key: 'api_key', label: 'API Key Value', type: 'password', section: 'auth', placeholder: 'optional' },
      { key: 'username', label: 'Basic Auth Username', type: 'text', section: 'auth', placeholder: 'optional' },
      { key: 'password', label: 'Basic Auth Password', type: 'password', section: 'auth', placeholder: 'optional' },
      { key: 'hmac_header', label: 'HMAC Signature Header', type: 'text', section: 'auth', placeholder: 'X-Signature-256' },
      { key: 'hmac_secret', label: 'HMAC-SHA256 Secret', type: 'password', section: 'auth', placeholder: 'optional' },
      { key: 'headers', label: 'Custom Headers', type: 'headers_map', section: 'options' },
    ],
  },
];

export function findEtpProvider(kind: string): EtpProviderSpec | undefined {
  return ETP_CATALOG.find((p) => p.kind === kind);
}

export function summarizeEtpEndpoint(kind: string, settings?: Record<string, unknown>): string {
  if (!settings) return '—';
  if (kind === 'kafka' && Array.isArray(settings.brokers) && settings.brokers.length > 0) {
    return settings.brokers.map(String).join(', ');
  }
  const host = typeof settings.host === 'string' ? settings.host : '';
  const port = settings.port !== undefined && settings.port !== null ? String(settings.port) : '';
  const basePath = typeof settings.base_path === 'string' ? settings.base_path : '';
  const db = typeof settings.database === 'string' ? settings.database : '';
  const bucket = typeof settings.bucket === 'string' ? settings.bucket : '';
  if (host) {
    const hp = port ? `${host}:${port}` : host;
    if (basePath) return `${hp}${basePath}`;
    if (bucket) return `${hp}/${bucket}`;
    if (db) return `${hp}/${db}`;
    return hp;
  }
  if (Array.isArray(settings.seed_nodes) && settings.seed_nodes.length > 0) {
    return settings.seed_nodes.map(String).join(', ');
  }
  const region = typeof settings.region === 'string' ? settings.region : '';
  const project = typeof settings.project_id === 'string' ? settings.project_id : '';
  const account = typeof settings.account_id === 'string' ? settings.account_id : '';
  if (kind === 'aws_lambda' && region) return `lambda.${region}.amazonaws.com`;
  if (kind === 'gcp_cloud_functions' && region && project) return `${region}-${project}.cloudfunctions.net`;
  if (kind === 'alibaba_fc' && account && region) return `${account}.${region}.fc.aliyuncs.com`;
  if (kind === 'tencent_scf' && region) return `scf.${region}.tencentcloudapi.com`;
  return '—';
}
