package etp

import "encoding/json"

type CatalogEntry struct {
	Kind        string          `json:"kind"`
	Category    string          `json:"category"`
	Description string          `json:"description"`
	Default     json.RawMessage `json:"default_settings"`
}

var Catalog = []CatalogEntry{
	{Kind: "redis", Category: "Cache / State", Description: "Redis RESP3/RESP2 store for rate-limit & cache", Default: json.RawMessage(`{"host":"127.0.0.1","port":6379}`)},
	{Kind: "valkey", Category: "Cache / State", Description: "Valkey in-memory store", Default: json.RawMessage(`{"host":"127.0.0.1","port":6379}`)},
	{Kind: "dragonfly", Category: "Cache / State", Description: "Dragonfly high-throughput cache", Default: json.RawMessage(`{"host":"127.0.0.1","port":6379}`)},
	{Kind: "memcached", Category: "Cache / State", Description: "Memcached binary/text cluster", Default: json.RawMessage(`{"host":"127.0.0.1","port":11211}`)},
	{Kind: "aws_elasticache", Category: "Cache / State", Description: "AWS ElastiCache Redis/Valkey", Default: json.RawMessage(`{"host":"cache.example.cache.amazonaws.com","port":6379}`)},
	{Kind: "gcp_memorystore", Category: "Cache / State", Description: "GCP Memorystore", Default: json.RawMessage(`{"host":"10.0.0.10","port":6379}`)},
	{Kind: "upstash", Category: "Cache / State", Description: "Upstash serverless Redis", Default: json.RawMessage(`{"host":"example.upstash.io","port":6379}`)},
	{Kind: "otlp", Category: "Observability", Description: "OpenTelemetry OTLP/HTTP collector", Default: json.RawMessage(`{"host":"otel-collector","port":4318,"base_path":"/v1"}`)},
	{Kind: "loki", Category: "Observability", Description: "Grafana Loki log push endpoint", Default: json.RawMessage(`{"host":"loki","port":3100,"base_path":"/loki/api/v1/push"}`)},
	{Kind: "clickhouse", Category: "Observability", Description: "ClickHouse HTTP analytics sink", Default: json.RawMessage(`{"host":"clickhouse","port":8123,"database":"velda"}`)},
	{Kind: "elasticsearch", Category: "Observability", Description: "Elasticsearch / OpenSearch sink", Default: json.RawMessage(`{"host":"elasticsearch","port":9200,"index":"velda-logs"}`)},
	{Kind: "statsd", Category: "Observability", Description: "StatsD / DogStatsD UDP metrics sink", Default: json.RawMessage(`{"host":"127.0.0.1","port":8125}`)},
	{Kind: "kafka", Category: "Streaming", Description: "Apache Kafka log/event sink", Default: json.RawMessage(`{"brokers":["127.0.0.1:9092"],"topic":"velda-events"}`)},
	{Kind: "nats", Category: "Streaming", Description: "NATS messaging server", Default: json.RawMessage(`{"host":"127.0.0.1","port":4222}`)},
	{Kind: "s3", Category: "Storage", Description: "S3 / MinIO object archive", Default: json.RawMessage(`{"endpoint":"https://s3.amazonaws.com","bucket":"velda-archive","region":"us-east-1"}`)},
	{Kind: "postgres", Category: "Database", Description: "PostgreSQL backend connection", Default: json.RawMessage(`{"host":"127.0.0.1","port":5432,"database":"velda"}`)},
	{Kind: "mysql", Category: "Database", Description: "MySQL backend connection", Default: json.RawMessage(`{"host":"127.0.0.1","port":3306,"database":"velda"}`)},
	{Kind: "dynamodb", Category: "Database", Description: "AWS DynamoDB table store", Default: json.RawMessage(`{"region":"us-east-1","table":"velda-state"}`)},
	{Kind: "vault", Category: "Secrets / Identity", Description: "HashiCorp Vault secrets / PKI", Default: json.RawMessage(`{"host":"vault.internal","port":8200}`)},
	{Kind: "aws_secrets_manager", Category: "Secrets / Identity", Description: "AWS Secrets Manager", Default: json.RawMessage(`{"region":"us-east-1"}`)},
	{Kind: "keycloak", Category: "Secrets / Identity", Description: "Keycloak OAuth2 / OIDC provider", Default: json.RawMessage(`{"host":"keycloak.internal","port":8443,"realm":"master"}`)},
	{Kind: "hydra", Category: "Secrets / Identity", Description: "Ory Hydra OAuth2 server", Default: json.RawMessage(`{"host":"hydra.internal","port":4445}`)},
	{Kind: "authelia", Category: "Secrets / Identity", Description: "Authelia identity provider", Default: json.RawMessage(`{"host":"authelia.internal","port":9091}`)},
	{Kind: "okta", Category: "Secrets / Identity", Description: "Okta OAuth2 / OIDC", Default: json.RawMessage(`{"issuer":"https://example.okta.com/oauth2/default"}`)},
	{Kind: "auth0", Category: "Secrets / Identity", Description: "Auth0 tenant", Default: json.RawMessage(`{"issuer":"https://example.auth0.com/"}`)},
	{Kind: "entra_id", Category: "Secrets / Identity", Description: "Microsoft Entra ID", Default: json.RawMessage(`{"tenant_id":"common"}`)},
	{Kind: "cognito", Category: "Secrets / Identity", Description: "AWS Cognito User Pool", Default: json.RawMessage(`{"region":"us-east-1","user_pool_id":""}`)},
	{Kind: "oidc", Category: "Secrets / Identity", Description: "Generic OpenID Connect provider", Default: json.RawMessage(`{"issuer":"https://idp.example.com"}`)},
}

var validKinds = func() map[string]bool {
	m := make(map[string]bool, len(Catalog))
	for _, c := range Catalog {
		m[c.Kind] = true
	}
	return m
}()
