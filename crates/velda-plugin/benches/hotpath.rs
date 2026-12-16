use http::{HeaderValue, Method, StatusCode, Uri, Version};
use serde_json::json;
use velda_core::bench_harness::{BenchAllocator, measure, pin_to_core, print_markdown_table};
use velda_core::clock::init_clock;
use velda_core::{Body, HeaderWorkspace, L7Request, L7Response, RequestState};
use velda_plugin::config::PluginConfig;
use velda_plugin::{post_response, pre_route, pre_upstream};

#[global_allocator]
static ALLOC: BenchAllocator = BenchAllocator;

fn sample_request() -> L7Request {
    let mut headers = HeaderWorkspace::empty(16);
    headers.insert("host", HeaderValue::from_static("api.velda.io"));
    headers.insert("x-forwarded-for", HeaderValue::from_static("10.0.1.42"));
    headers.insert("x-tenant-id", HeaderValue::from_static("tenant-42"));
    headers.insert("origin", HeaderValue::from_static("https://app.velda.io"));
    headers.insert("user-agent", HeaderValue::from_static("Mozilla/5.0"));
    headers.insert("accept", HeaderValue::from_static("application/json"));

    let mut req = L7Request::new(
        Method::GET,
        Uri::from_static("/api/v1/users/42?fields=name"),
        Version::HTTP_11,
        headers,
        Body::Empty,
    );
    req.state.client_ip = velda_core::lut::ip::parse_ip_u128(b"10.0.1.42").unwrap();
    req
}

fn main() {
    pin_to_core(0);
    init_clock();

    let ip_filter = pre_route::instantiate(&PluginConfig {
        id: "ip_filter".into(),
        kind: "ip_filter".into(),
        config: json!({
            "mode": "allow",
            "allow_cidrs": ["10.0.0.0/8", "192.168.1.0/24", "2001:db8::/32"],
            "deny_cidrs": []
        }),
    })
    .unwrap();

    let resource_limit = pre_route::instantiate(&PluginConfig {
        id: "resource_limit".into(),
        kind: "resource_limit".into(),
        config: json!({
            "max_uri_length": 8192,
            "max_headers_count": 128,
            "max_header_bytes": 32768,
            "max_single_header_bytes": 8192
        }),
    })
    .unwrap();

    let waf_lite = pre_route::instantiate(&PluginConfig {
        id: "waf_lite".into(),
        kind: "waf_lite".into(),
        config: json!({
            "patterns": ["../", "..\\", "/etc/passwd", "' or '1'='1", "union select", "<script", "${jndi:"]
        }),
    })
    .unwrap();

    let rate_limit = pre_upstream::instantiate(
        &PluginConfig {
            id: "rate_limit".into(),
            kind: "rate_limit".into(),
            config: json!({
                "algorithm": "token_bucket",
                "rate_per_second": 1_000_000_000,
                "burst_capacity": 1_000_000_000,
                "overdraft_percent": 5,
                "key_strategy": "hierarchical",
                "key_headers": ["x-tenant-id", "client_ip"],
                "fallback_behavior": "memory",
                "sync_interval_ms": 200
            }),
        },
        &[],
    )
    .unwrap();

    let header_mut = pre_upstream::instantiate(
        &PluginConfig {
            id: "header_mutation".into(),
            kind: "header_mutation".into(),
            config: json!({
                "set_headers": { "x-gateway-proxy": "velda-edge" },
                "remove_headers": ["x-powered-by"],
                "append_headers": {}
            }),
        },
        &[],
    )
    .unwrap();

    let security_headers = post_response::instantiate(&PluginConfig {
        id: "security_headers".into(),
        kind: "security_headers".into(),
        config: json!({
            "hsts": { "enable": true, "max_age_secs": 31536000, "include_subdomains": true, "preload": false },
            "frame_options": "DENY",
            "content_type_nosniff": true,
            "referrer_policy": "strict-origin-when-cross-origin",
            "content_security_policy": null,
            "permissions_policy": null,
            "cross_origin_opener_policy": "same-origin",
            "cross_origin_embedder_policy": "require-corp",
            "cross_origin_resource_policy": "same-origin",
            "cross_domain_policies": "none",
            "xss_protection": "0"
        }),
    })
    .unwrap();

    let cors = post_response::instantiate(&PluginConfig {
        id: "cors".into(),
        kind: "cors".into(),
        config: json!({
            "allow_origins": ["https://app.velda.io", "https://console.velda.io"],
            "expose_headers": ["x-request-id"],
            "allow_credentials": true
        }),
    })
    .unwrap();

    let mut req = sample_request();
    let mut targets = pre_upstream::target_init(1);
    let req_state = RequestState::new(1);
    let req_headers = req.headers.clone();

    let mut results = Vec::new();
    results.push(measure(
        "pre_route::ip_filter (CIDR allow hit)",
        50,
        5_000,
        || ip_filter.on_request(&mut req),
    ));
    results.push(measure("pre_route::resource_limit", 50, 5_000, || {
        resource_limit.on_request(&mut req)
    }));
    results.push(measure(
        "pre_route::waf_lite (clean URI+hdrs)",
        50,
        5_000,
        || waf_lite.on_request(&mut req),
    ));
    results.push(measure(
        "pre_upstream::rate_limit (token bucket)",
        50,
        5_000,
        || rate_limit.on_upstream_request(&mut req, &mut targets),
    ));
    results.push(measure(
        "pre_upstream::header_mutation (set+rm)",
        50,
        5_000,
        || header_mut.on_upstream_request(&mut req, &mut targets),
    ));

    let req_uri = http::Uri::from_static("/api/v1/orders");
    let mut resp = L7Response::new(
        StatusCode::OK,
        Version::HTTP_11,
        HeaderWorkspace::empty(16),
        Body::Empty,
    );
    results.push(measure(
        "post_response::security_headers",
        50,
        2_000,
        || {
            resp.headers.clear();
            security_headers.on_response(&req_state, &req_uri, &req_headers, &mut resp);
        },
    ));
    results.push(measure(
        "post_response::cors (origin hit)",
        50,
        5_000,
        || {
            resp.headers.clear();
            cors.on_response(&req_state, &req_uri, &req_headers, &mut resp);
        },
    ));

    print_markdown_table("velda-plugin Hot-Path Microbenchmarks", &results);
}
