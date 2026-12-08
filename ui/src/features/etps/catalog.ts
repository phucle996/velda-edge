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

export type EtpCategory =
  | 'Cache / State'
  | 'Observability'
  | 'Streaming'
  | 'Storage'
  | 'Database'
  | 'Secrets / Identity';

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
  return '—';
}
