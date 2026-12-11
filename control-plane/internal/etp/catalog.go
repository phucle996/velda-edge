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
	{Kind: "aws_elasticache", Category: "Cache / State", Description: "AWS ElastiCache Redis/Valkey (IAM Auth)", Default: json.RawMessage(`{"host":"cache.example.cache.amazonaws.com","port":6379,"mode":"standalone","region":"us-east-1"}`)},
	{Kind: "gcp_memorystore", Category: "Cache / State", Description: "GCP Memorystore (IAM Auth)", Default: json.RawMessage(`{"host":"10.0.0.10","port":6379,"mode":"standalone"}`)},
	{Kind: "upstash", Category: "Cache / State", Description: "Upstash serverless Redis REST", Default: json.RawMessage(`{"host":"example.upstash.io","port":443}`)},
	{Kind: "otlp", Category: "Observability", Description: "OpenTelemetry OTLP/HTTP collector", Default: json.RawMessage(`{"host":"otel-collector","port":4318,"base_path":""}`)},
	{Kind: "loki", Category: "Observability", Description: "Grafana Loki log push endpoint", Default: json.RawMessage(`{"host":"loki","port":3100,"base_path":"/loki/api/v1/push"}`)},
	{Kind: "clickhouse", Category: "Observability", Description: "ClickHouse HTTP analytics sink", Default: json.RawMessage(`{"host":"clickhouse","port":8123,"database":"velda"}`)},
	{Kind: "elasticsearch", Category: "Observability", Description: "Elasticsearch / OpenSearch sink", Default: json.RawMessage(`{"host":"elasticsearch","port":9200,"index":"velda-logs"}`)},
	{Kind: "statsd", Category: "Observability", Description: "StatsD / DogStatsD UDP metrics sink", Default: json.RawMessage(`{"host":"127.0.0.1","port":8125}`)},
	{Kind: "kafka", Category: "Streaming", Description: "Apache Kafka log/event sink", Default: json.RawMessage(`{"brokers":["127.0.0.1:9092"]}`)},
	{Kind: "nats", Category: "Streaming", Description: "NATS messaging server", Default: json.RawMessage(`{"host":"127.0.0.1","port":4222}`)},
	{Kind: "s3", Category: "Storage", Description: "S3 / MinIO object archive", Default: json.RawMessage(`{"host":"s3.us-east-1.amazonaws.com","port":443,"region":"us-east-1","bucket":"velda-archive","addressing_style":"virtual_hosted"}`)},
	{Kind: "postgres", Category: "Database", Description: "PostgreSQL backend connection", Default: json.RawMessage(`{"host":"127.0.0.1","port":5432,"database":"velda"}`)},
	{Kind: "mysql", Category: "Database", Description: "MySQL backend connection", Default: json.RawMessage(`{"host":"127.0.0.1","port":3306,"database":"velda"}`)},
	{Kind: "dynamodb", Category: "Database", Description: "AWS DynamoDB table store", Default: json.RawMessage(`{"host":"dynamodb.us-east-1.amazonaws.com","port":443,"region":"us-east-1"}`)},
	{Kind: "vault", Category: "Secrets / Identity", Description: "HashiCorp Vault secrets / PKI", Default: json.RawMessage(`{"host":"vault.internal","port":8200}`)},
	{Kind: "aws_secrets_manager", Category: "Secrets / Identity", Description: "AWS Secrets Manager", Default: json.RawMessage(`{"host":"secretsmanager.us-east-1.amazonaws.com","port":443,"region":"us-east-1"}`)},
	{Kind: "keycloak", Category: "Secrets / Identity", Description: "Keycloak OAuth2 / OIDC provider", Default: json.RawMessage(`{"host":"keycloak.internal","port":8443}`)},
	{Kind: "hydra", Category: "Secrets / Identity", Description: "Ory Hydra OAuth2 server", Default: json.RawMessage(`{"host":"hydra.internal","port":4445}`)},
	{Kind: "authelia", Category: "Secrets / Identity", Description: "Authelia identity provider", Default: json.RawMessage(`{"host":"authelia.internal","port":9091}`)},
	{Kind: "okta", Category: "Secrets / Identity", Description: "Okta OAuth2 / OIDC", Default: json.RawMessage(`{"host":"example.okta.com","port":443}`)},
	{Kind: "auth0", Category: "Secrets / Identity", Description: "Auth0 tenant", Default: json.RawMessage(`{"host":"example.us.auth0.com","port":443}`)},
	{Kind: "entra_id", Category: "Secrets / Identity", Description: "Microsoft Entra ID", Default: json.RawMessage(`{"host":"login.microsoftonline.com","port":443}`)},
	{Kind: "cognito", Category: "Secrets / Identity", Description: "AWS Cognito User Pool", Default: json.RawMessage(`{"host":"cognito-idp.us-east-1.amazonaws.com","port":443}`)},
	{Kind: "oidc", Category: "Secrets / Identity", Description: "Generic OpenID Connect provider", Default: json.RawMessage(`{"host":"idp.example.com","port":443}`)},
	{Kind: "aws_lambda", Category: "Serverless / FaaS", Description: "AWS Lambda invocation endpoint (SigV4)", Default: json.RawMessage(`{"region":"us-east-1","default_function":"my-function"}`)},
	{Kind: "gcp_cloud_functions", Category: "Serverless / FaaS", Description: "Google Cloud Functions (Gen1/Gen2) HTTP trigger", Default: json.RawMessage(`{"region":"us-central1","project_id":"my-gcp-project"}`)},
	{Kind: "gcp_cloud_run", Category: "Serverless / FaaS", Description: "Google Cloud Run serverless HTTP service", Default: json.RawMessage(`{"host":"my-service-xyz.a.run.app","port":443}`)},
	{Kind: "azure_functions", Category: "Serverless / FaaS", Description: "Microsoft Azure Functions HTTP trigger", Default: json.RawMessage(`{"host":"my-app.azurewebsites.net","port":443,"base_path":"/api"}`)},
	{Kind: "cloudflare_workers", Category: "Serverless / FaaS", Description: "Cloudflare Workers edge compute", Default: json.RawMessage(`{"host":"my-worker.example.workers.dev","port":443}`)},
	{Kind: "vercel_functions", Category: "Serverless / FaaS", Description: "Vercel Serverless & Edge Functions", Default: json.RawMessage(`{"host":"my-app.vercel.app","port":443,"base_path":"/api"}`)},
	{Kind: "supabase_edge", Category: "Serverless / FaaS", Description: "Supabase Edge Functions (Deno)", Default: json.RawMessage(`{"host":"project-ref.supabase.co","port":443,"base_path":"/functions/v1"}`)},
	{Kind: "deno_deploy", Category: "Serverless / FaaS", Description: "Deno Deploy global isolate runtime", Default: json.RawMessage(`{"host":"my-app.deno.dev","port":443}`)},
	{Kind: "fastly_compute", Category: "Serverless / FaaS", Description: "Fastly Compute edge Wasm service", Default: json.RawMessage(`{"host":"my-service.edgecompute.app","port":443}`)},
	{Kind: "netlify_functions", Category: "Serverless / FaaS", Description: "Netlify Serverless & Edge Functions", Default: json.RawMessage(`{"host":"my-site.netlify.app","port":443,"base_path":"/.netlify/functions"}`)},
	{Kind: "openwhisk", Category: "Serverless / FaaS", Description: "Apache OpenWhisk actions & web actions", Default: json.RawMessage(`{"host":"openwhisk.internal","port":443,"namespace":"_","web_action":false}`)},
	{Kind: "openfaas", Category: "Serverless / FaaS", Description: "OpenFaaS Kubernetes serverless gateway", Default: json.RawMessage(`{"host":"gateway.openfaas.svc.cluster.local","port":8080}`)},
	{Kind: "knative", Category: "Serverless / FaaS", Description: "Knative Serving activator / ingress", Default: json.RawMessage(`{"host":"activator-service.knative-serving.svc.cluster.local","port":80,"service_host":"my-fn.default.example.com"}`)},
	{Kind: "alibaba_fc", Category: "Serverless / FaaS", Description: "Alibaba Cloud Function Compute (FC 3.0)", Default: json.RawMessage(`{"region":"cn-hangzhou","account_id":"1234567890"}`)},
	{Kind: "tencent_scf", Category: "Serverless / FaaS", Description: "Tencent Cloud Serverless Cloud Function (SCF)", Default: json.RawMessage(`{"region":"ap-guangzhou","namespace":"default"}`)},
	{Kind: "http_faas", Category: "Serverless / FaaS", Description: "Generic HTTP FaaS (Modal, RunPod, Fly, Fn, Webhook)", Default: json.RawMessage(`{"host":"faas.internal","port":443,"api_key_header":"X-Api-Key"}`)},
}

var validKinds = func() map[string]bool {
	m := make(map[string]bool, len(Catalog))
	for _, c := range Catalog {
		m[c.Kind] = true
	}
	return m
}()
