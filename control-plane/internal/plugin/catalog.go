package plugin

import "encoding/json"

type CatalogEntry struct {
	Kind        string          `json:"kind"`
	Phase       string          `json:"phase"`
	Category    string          `json:"category"`
	Description string          `json:"description"`
	Default     json.RawMessage `json:"default_config"`
}

var Catalog = []CatalogEntry{
	{Kind: "ip_filter", Phase: "pre_route", Category: "Security", Description: "CIDR allow/deny client IP filter", Default: json.RawMessage(`{"mode":"allow","allow_cidrs":["10.0.0.0/8"],"deny_cidrs":[],"client_ip_source":"x_forwarded_for"}`)},
	{Kind: "cors_preflight", Phase: "pre_route", Category: "Traffic", Description: "Edge CORS preflight (OPTIONS) responder", Default: json.RawMessage(`{"allow_origins":["*"],"allow_methods":["GET","POST","PUT","DELETE","OPTIONS"],"allow_headers":["authorization","content-type"],"max_age_secs":86400}`)},
	{Kind: "resource_limit", Phase: "pre_route", Category: "Protection", Description: "URI length, header count, and header size limits", Default: json.RawMessage(`{"max_uri_length":8192,"max_headers_count":128,"max_header_bytes":32768,"max_single_header_bytes":8192}`)},
	{Kind: "waf_lite", Phase: "pre_route", Category: "Security", Description: "Aho-Corasick signature pattern blocker", Default: json.RawMessage(`{"patterns":["../","/etc/passwd","union select","<script","${jndi:"]}`)},
	{Kind: "method_filter", Phase: "pre_route", Category: "Traffic", Description: "Allow or block specific HTTP methods", Default: json.RawMessage(`{"allow_methods":["GET","POST","PUT","DELETE","HEAD","OPTIONS"]}`)},
	{Kind: "https_redirect", Phase: "pre_route", Category: "Traffic", Description: "301/308 redirect from HTTP to HTTPS", Default: json.RawMessage(`{"status_code":308,"https_port":443}`)},
	{Kind: "api_key_auth", Phase: "pre_upstream", Category: "Auth", Description: "API key verification via header or query", Default: json.RawMessage(`{"header_name":"x-api-key","keys":[]}`)},
	{Kind: "jwt_auth", Phase: "pre_upstream", Category: "Auth", Description: "HS/RS/ES JWT verification with claims-to-headers", Default: json.RawMessage(`{"algorithm":"HS256","secret_key":"change-me-secret-key-min-32-chars","token_sources":[{"type":"header","name":"authorization","prefix":"Bearer "}],"validate_exp":true,"clock_skew_secs":60,"claims_to_headers":{},"assert_claims":{},"cache_ttl_secs":300}`)},
	{Kind: "hmac_auth", Phase: "pre_upstream", Category: "Auth", Description: "HMAC request signature validation", Default: json.RawMessage(`{"credentials":[],"clock_skew_secs":300}`)},
	{Kind: "oauth2_introspection", Phase: "pre_upstream", Category: "Auth", Description: "RFC 7662 OAuth2 token introspection via ETP", Default: json.RawMessage(`{"etp_id":"keycloak-main","cache_ttl_secs":60}`)},
	{Kind: "csrf", Phase: "pre_upstream", Category: "Security", Description: "Double-submit / origin CSRF protection", Default: json.RawMessage(`{"cookie_name":"csrf_token","header_name":"x-csrf-token"}`)},
	{Kind: "ja4_filter", Phase: "pre_upstream", Category: "Security", Description: "TLS JA4 fingerprint allow/block rules", Default: json.RawMessage(`{"mode":"deny","fingerprints":[]}`)},
	{Kind: "bot_detection", Phase: "pre_upstream", Category: "Security", Description: "Heuristic & rule-based bot mitigation", Default: json.RawMessage(`{"mode":"monitor","preset":"balanced"}`)},
	{Kind: "rate_limit", Phase: "pre_upstream", Category: "Traffic", Description: "Sharded local / ETP token-bucket rate limiter", Default: json.RawMessage(`{"algorithm":"token_bucket","rate_per_second":1000,"burst_capacity":2000,"overdraft_percent":5,"key_strategy":"hierarchical","key_headers":["x-tenant-id","client_ip"],"fallback_behavior":"memory","sync_interval_ms":200}`)},
	{Kind: "api_metering", Phase: "pre_upstream", Category: "Traffic", Description: "Tiered quota and micro-credit API metering", Default: json.RawMessage(`{"key_header":"x-tenant-id","tiers":[]}`)},
	{Kind: "header_mutation", Phase: "pre_upstream", Category: "Transform", Description: "Set, append, or remove upstream request headers", Default: json.RawMessage(`{"set_headers":{"x-gateway-proxy":"velda-edge"},"remove_headers":["x-powered-by"],"append_headers":{}}`)},
	{Kind: "url_rewrite", Phase: "pre_upstream", Category: "Transform", Description: "Path prefix/regex and query string rewrite", Default: json.RawMessage(`{"rules":[]}`)},
	{Kind: "canary", Phase: "pre_upstream", Category: "Routing", Description: "Header/ratio deterministic canary traffic split", Default: json.RawMessage(`{"canary_upstream":"canary-v2","ratio":100,"rules":[],"hash_headers":["x-user-id"]}`)},
	{Kind: "request_mirror", Phase: "pre_upstream", Category: "Routing", Description: "Asynchronous shadow traffic mirroring", Default: json.RawMessage(`{"mirror_upstream":"shadow-backend","sample_rate":0.1}`)},
	{Kind: "http_cache_lookup", Phase: "pre_upstream", Category: "Caching", Description: "Edge HTTP cache lookup (pairs with http_cache_store)", Default: json.RawMessage(`{"max_memory_mb":64,"default_ttl_secs":60}`)},
	{Kind: "fault_injection", Phase: "pre_upstream", Category: "Chaos", Description: "Deterministic abort/delay fault injection", Default: json.RawMessage(`{"abort":null,"delay":null}`)},
	{Kind: "request_termination", Phase: "pre_upstream", Category: "Traffic", Description: "Short-circuit request with static status & body", Default: json.RawMessage(`{"status_code":503,"body":"Service under maintenance","content_type":"text/plain"}`)},
	{Kind: "security_headers", Phase: "post_response", Category: "Security", Description: "HSTS, CSP, Frame-Options, CORP/COOP/COEP headers", Default: json.RawMessage(`{"hsts":{"enable":true,"max_age_secs":31536000,"include_subdomains":true,"preload":false},"frame_options":"DENY","content_type_nosniff":true,"referrer_policy":"strict-origin-when-cross-origin","content_security_policy":null,"permissions_policy":null,"cross_origin_opener_policy":"same-origin","cross_origin_embedder_policy":"require-corp","cross_origin_resource_policy":"same-origin","cross_domain_policies":"none","xss_protection":"0"}`)},
	{Kind: "cors", Phase: "post_response", Category: "Traffic", Description: "CORS response headers for allowed origins", Default: json.RawMessage(`{"allow_origins":["https://app.velda.io"],"expose_headers":["x-request-id"],"allow_credentials":true}`)},
	{Kind: "http_cache_store", Phase: "post_response", Category: "Caching", Description: "Store cacheable upstream responses in edge cache", Default: json.RawMessage(`{"max_object_bytes":1048576,"default_ttl_secs":60}`)},
	{Kind: "response_header_mutation", Phase: "post_response", Category: "Transform", Description: "Set, append, or strip response headers", Default: json.RawMessage(`{"set_headers":{},"remove_headers":["server","x-powered-by"]}`)},
	{Kind: "response_compression", Phase: "post_response", Category: "Transform", Description: "On-the-fly zstd/brotli/gzip response compression", Default: json.RawMessage(`{"algorithms":["zstd","br","gzip"],"min_bytes":1024}`)},
	{Kind: "openai_token_quota", Phase: "post_response", Category: "AI", Description: "LLM token accounting and quota enforcement", Default: json.RawMessage(`{"key_header":"x-tenant-id","max_tokens_per_minute":100000}`)},
	{Kind: "health_probe", Phase: "background", Category: "Observability", Description: "Node healthz/readyz HTTP probe server", Default: json.RawMessage(`{"bind":"127.0.0.1:9090"}`)},
	{Kind: "log_exporter", Phase: "background", Category: "Observability", Description: "Structured access log exporter (stdout/Loki/OTLP)", Default: json.RawMessage(`{"targets":[{"mode":"local","target":"stdout","format":"json","flush_interval_ms":1000,"max_batch_size":1000}]}`)},
	{Kind: "metrics_exporter", Phase: "background", Category: "Observability", Description: "Prometheus scrape / OTLP / StatsD metrics exporter", Default: json.RawMessage(`{"targets":[{"mode":"prometheus_pull","bind":"0.0.0.0:9100","path":"/metrics"}]}`)},
	{Kind: "trace_exporter", Phase: "background", Category: "Observability", Description: "OpenTelemetry OTLP trace span exporter", Default: json.RawMessage(`{"etp_id":"otlp-main","service_name":"velda-edge"}`)},
}

var kindToPhase = func() map[string]string {
	m := make(map[string]string, len(Catalog))
	for _, c := range Catalog {
		m[c.Kind] = c.Phase
	}
	return m
}()

func PhaseForKind(kind string) (string, bool) {
	p, ok := kindToPhase[kind]
	return p, ok
}
