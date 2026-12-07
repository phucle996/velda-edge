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
	{Kind: "cors_preflight", Phase: "pre_route", Category: "Traffic", Description: "Edge CORS preflight (OPTIONS) responder", Default: json.RawMessage(`{"allowed_origins":["*"],"allowed_methods":["GET","POST","PUT","DELETE","OPTIONS"],"allowed_headers":["authorization","content-type"],"allow_credentials":false,"max_age_secs":86400}`)},
	{Kind: "resource_limit", Phase: "pre_route", Category: "Security", Description: "URI length, header count, and header size limits", Default: json.RawMessage(`{"max_uri_length":8192,"max_headers_count":128,"max_header_bytes":32768,"max_single_header_bytes":8192}`)},
	{Kind: "waf_lite", Phase: "pre_route", Category: "Security", Description: "Aho-Corasick signature pattern blocker", Default: json.RawMessage(`{"patterns":["../","/etc/passwd","union select","<script","${jndi:"]}`)},
	{Kind: "method_filter", Phase: "pre_route", Category: "Traffic", Description: "Allow only explicitly permitted HTTP methods", Default: json.RawMessage(`{"allowed_methods":["GET","POST","PUT","DELETE","HEAD","OPTIONS"]}`)},
	{Kind: "https_redirect", Phase: "pre_route", Category: "Traffic", Description: "301/308 redirect from HTTP to HTTPS", Default: json.RawMessage(`{"status_code":308,"https_port":443}`)},
	{Kind: "api_key_auth", Phase: "pre_upstream", Category: "Auth", Description: "API key verification via local table or external ETP store", Default: json.RawMessage(`{"mode":"local","header_name":"x-api-key","hide_credentials":false,"cache_ttl_secs":300,"negative_ttl_secs":30,"cache_slots_per_core":256,"keys":[{"key":"sk_live_change_me","expires_at":0,"inject_headers":{}}]}`)},
	{Kind: "jwt_auth", Phase: "pre_upstream", Category: "Auth", Description: "HS/RS/ES/EdDSA JWT verification with local key or ETP JWKS", Default: json.RawMessage(`{"mode":"internal","algorithm":"HS256","secret_key":"change-me-secret-key-min-32-chars","token_sources":[{"type":"header","name":"authorization","prefix":"Bearer "}],"validate_exp":true,"clock_skew_secs":60,"claims_to_headers":{},"assert_claims":{},"cache_ttl_secs":300}`)},
	{Kind: "hmac_auth", Phase: "pre_upstream", Category: "Auth", Description: "HMAC-SHA256/512 request signature validation", Default: json.RawMessage(`{"access_key_header":"x-access-key","signature_header":"x-signature","signature_algorithm":"hmac-sha256","signature_encoding":"hex","timestamp_header":"x-timestamp","clock_skew_seconds":300,"signed_headers":["host","x-timestamp"],"validate_request_body":false,"content_sha256_header":"x-content-sha256","nonce_header":"x-nonce","enforce_nonce":false,"credentials":[{"access_key_id":"ak_default","secret_key":"replace-with-strong-hmac-secret-key","consumer_id":null}]}`)},
	{Kind: "oauth2_introspection", Phase: "pre_upstream", Category: "Auth", Description: "RFC 7662 OAuth2 token introspection via ETP", Default: json.RawMessage(`{"etp_id":"keycloak-main","auth_method":"client_secret_basic","token_headers":["authorization"],"token_cookies":[],"token_query_params":[],"token_type_hint":"access_token","cache_ttl_seconds":60,"negative_cache_ttl_seconds":10,"request_timeout_ms":2000,"required_scopes":[],"claims_to_headers":[],"hide_credentials":false,"fallback_behavior":"reject"}`)},
	{Kind: "csrf", Phase: "pre_upstream", Category: "Security", Description: "Origin, Fetch Metadata, and double-submit cookie CSRF protection", Default: json.RawMessage(`{"safe_methods":["GET","HEAD","OPTIONS"],"trusted_origins":["https://app.velda.io"],"allow_same_site":true,"enforce_origin":true,"double_submit":{"cookie_name":"csrf_token","header_name":"x-csrf-token"}}`)},
	{Kind: "ja4_filter", Phase: "pre_upstream", Category: "Security", Description: "TLS JA4 fingerprint deny filter", Default: json.RawMessage(`{"deny":["t13d1516h2_8daaf6152771_e5627efa2ab1"]}`)},
	{Kind: "bot_detection", Phase: "pre_upstream", Category: "Security", Description: "Heuristic & rule-based bot scoring, tarpit delay, and strike escalation", Default: json.RawMessage(`{"mode":"monitor","preset":"balanced_browser","thresholds":{"delay_score":40,"min_delay_ms":150,"max_delay_ms":800,"block_score":80},"escalation":null,"rules":[]}`)},
	{Kind: "rate_limit", Phase: "pre_upstream", Category: "Traffic", Description: "Sharded local / ETP token-bucket rate limiter", Default: json.RawMessage(`{"algorithm":"token_bucket","etp_id":null,"rate_per_second":1000,"burst_capacity":2000,"overdraft_percent":5,"key_strategy":"hierarchical","key_headers":["x-tenant-id","client_ip"],"fallback_behavior":"memory","key_prefix":"velda:rl:","sync_interval_ms":200,"max_entries":65536,"task_weight":20}`)},
	{Kind: "api_metering", Phase: "pre_upstream", Category: "Traffic", Description: "Tiered quota and micro-credit API metering with optional ETP ledger", Default: json.RawMessage(`{"account_headers":["x-tenant-id","x-org-id","x-account-id"],"tier_header":"x-plan-tier","default_tier":"free","initial_balance_micro_credits":0,"etp_id":null,"sync_interval_ms":1000,"key_prefix":"velda","tiers":{}}`)},
	{Kind: "header_mutation", Phase: "pre_upstream", Category: "Transform", Description: "Set, append, or remove upstream request headers", Default: json.RawMessage(`{"set_headers":{"x-gateway-proxy":"velda-edge"},"append_headers":{},"remove_headers":["x-powered-by"]}`)},
	{Kind: "url_rewrite", Phase: "pre_upstream", Category: "Transform", Description: "Path rewrite rules and query string transformation", Default: json.RawMessage(`{"path_rules":[{"find":"/api/v1","replace":"/v1"}],"query_mode":"keep","query_replace":null,"remove_params":[],"query_append":null}`)},
	{Kind: "canary", Phase: "pre_upstream", Category: "Routing", Description: "Header/ratio deterministic canary traffic split", Default: json.RawMessage(`{"canary_upstream":"canary-v2","ratio":100,"rules":[],"hash_headers":["x-user-id"]}`)},
	{Kind: "request_mirror", Phase: "pre_upstream", Category: "Routing", Description: "Asynchronous shadow traffic mirroring", Default: json.RawMessage(`{"mirror_upstream":"shadow-backend","sample_percent":10.0,"ignore_methods":["OPTIONS","HEAD"]}`)},
	{Kind: "http_cache_lookup", Phase: "pre_upstream", Category: "Caching", Description: "Edge HTTP cache lookup (pairs with http_cache_store)", Default: json.RawMessage(`{"zone":"default","cacheable_methods":["GET","HEAD"],"bypass_authenticated_requests":true,"key_headers":[],"preferred_encodings":["zstd","br","gzip"],"max_memory_mb":64,"default_ttl_secs":60}`)},
	{Kind: "fault_injection", Phase: "pre_upstream", Category: "Chaos", Description: "Deterministic abort/delay fault injection", Default: json.RawMessage(`{"scope":{"client_ips":[],"header_match":{"name":"x-chaos-test","exact_match":null},"allow_header_override":false,"max_override_delay_ms":5000},"delay":{"enabled":true,"fixed_delay_ms":250,"percentage":10},"abort":{"enabled":false,"reason":"service_unavailable","percentage":0}}`)},
	{Kind: "request_termination", Phase: "pre_upstream", Category: "Traffic", Description: "Short-circuit request with static status, headers, and body", Default: json.RawMessage(`{"status_code":503,"body":"Service under maintenance","content_type":"text/plain","headers":{}}`)},
	{Kind: "security_headers", Phase: "post_response", Category: "Security", Description: "HSTS, CSP, Frame-Options, CORP/COOP/COEP headers", Default: json.RawMessage(`{"hsts":{"enable":true,"max_age_secs":31536000,"include_subdomains":true,"preload":false},"frame_options":"DENY","content_type_nosniff":true,"referrer_policy":"strict-origin-when-cross-origin","content_security_policy":null,"permissions_policy":null,"cross_origin_opener_policy":"same-origin","cross_origin_embedder_policy":"require-corp","cross_origin_resource_policy":"same-origin","cross_domain_policies":"none","xss_protection":"0"}`)},
	{Kind: "cors", Phase: "post_response", Category: "Traffic", Description: "CORS response headers for allowed origins", Default: json.RawMessage(`{"allow_origins":["https://app.velda.io"],"expose_headers":["x-request-id"],"allow_credentials":true}`)},
	{Kind: "http_cache_store", Phase: "post_response", Category: "Caching", Description: "Store cacheable upstream responses in edge cache", Default: json.RawMessage(`{"zone":"default","cacheable_methods":["GET","HEAD"],"cacheable_status":[200,301,404],"max_payload_bytes":1048576,"default_ttl_secs":60,"respect_cache_control":true,"bypass_authenticated_requests":true,"key_headers":[],"async_precompression":true,"max_memory_mb":64}`)},
	{Kind: "response_header_mutation", Phase: "post_response", Category: "Transform", Description: "Set, append, set-if-missing, or strip response headers", Default: json.RawMessage(`{"remove_headers":["server","x-powered-by"],"set_headers":{},"append_headers":{},"set_if_missing":{}}`)},
	{Kind: "response_compression", Phase: "post_response", Category: "Transform", Description: "On-the-fly zstd/brotli/gzip/deflate response compression", Default: json.RawMessage(`{"algorithms":["zstd","br","gzip"],"min_length_bytes":1024,"gzip_level":4,"brotli_level":4,"zstd_level":3,"zstd_dict":null,"content_types":["text/","application/json","application/javascript","image/svg+xml"]}`)},
	{Kind: "openai_token_quota", Phase: "post_response", Category: "AI", Description: "LLM token accounting and quota enforcement (local or ETP)", Default: json.RawMessage(`{"mode":"local","consumer_id_headers":["x-tenant-id"],"ledger_slots":4096,"local_default_quota":100000,"etp_id":null,"micro_quota_batch":5000,"batch_users":64,"refill_watermark":1000,"sync_interval_ms":500,"shadow_weight":25}`)},
	{Kind: "health_probe", Phase: "background", Category: "Observability", Description: "Node healthz/readyz HTTP probe server", Default: json.RawMessage(`{"listen":"0.0.0.0:8081","liveness_path":"/healthz","readiness_path":"/readyz","check_interval_ms":5000,"timeout_ms":1000}`)},
	{Kind: "log_exporter", Phase: "background", Category: "Observability", Description: "Structured access log exporter (local + ClickHouse/ES/Loki/S3/Kafka/OTLP ETP)", Default: json.RawMessage(`{"targets":[{"mode":"local","target":"stdout","format":"json","flush_interval_ms":1000,"max_batch_size":1000}]}`)},
	{Kind: "metrics_exporter", Phase: "background", Category: "Observability", Description: "Prometheus pull scrape endpoint and OTLP / StatsD ETP push exporter", Default: json.RawMessage(`{"targets":[{"mode":"pull","listen":"0.0.0.0:9100","path":"/metrics","protocol":"http","scrape":{"timeout_ms":5000,"max_concurrency":16,"max_buffer_size_kb":512},"tls":{"mode":"none","cert_file":null,"key_file":null,"client_ca_file":null},"cors":{"enabled":false,"allow_origins":[],"allow_methods":["GET"],"allow_headers":[]},"auth":{"mode":"none","token":null,"username":null,"password":null}}]}`)},
	{Kind: "trace_exporter", Phase: "background", Category: "Observability", Description: "OpenTelemetry OTLP trace span exporter via ETP", Default: json.RawMessage(`{"targets":[{"etp_id":"otlp-main","etp_kind":"otlp","service_name":"velda-edge","flush_interval_ms":1000,"max_batch_size":1000,"request_timeout_ms":5000}]}`)},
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
