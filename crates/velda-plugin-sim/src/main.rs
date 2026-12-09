mod compiler;
mod directives;

use std::collections::BTreeMap;
use std::io::Read;
use std::time::Instant;

use base64::Engine as _;
use http::header::{HeaderName, HeaderValue};
use http::{StatusCode, Uri, Version};
use serde::{Deserialize, Serialize};
use velda_core::{Action, Body, HeaderWorkspace, HttpMethod, L7Request, L7Response, RequestState};
use velda_plugin::custom::{
    CustomFailMode, CustomWasmConfig, CustomWasmPlugin, DEFAULT_FUEL_LIMIT, PHASE_POST_RESPONSE,
    PHASE_PRE_ROUTE, PHASE_PRE_UPSTREAM, VeldaMeta,
};

#[derive(Debug, Deserialize)]
struct CompileInput {
    language: String,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    wasm_base64: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SimRequestInput {
    #[serde(default = "default_method")]
    method: String,
    #[serde(default = "default_path")]
    path: String,
    #[serde(default)]
    query: String,
    #[serde(default = "default_ip")]
    client_ip: String,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    #[serde(default)]
    body: String,
}

#[derive(Debug, Deserialize)]
struct SimResponseInput {
    #[serde(default = "default_status")]
    status: u16,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    #[serde(default)]
    body: String,
}

#[derive(Debug, Deserialize)]
struct SimulateInput {
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    wasm_base64: Option<String>,
    #[serde(default)]
    wasm_zstd_base64: Option<String>,
    #[serde(default = "default_fuel")]
    fuel_limit: u64,
    #[serde(default = "default_sim_fail_mode")]
    fail_mode: CustomFailMode,
    #[serde(default)]
    params: BTreeMap<String, String>,
    #[serde(default = "default_phase")]
    phase: String,
    #[serde(default = "default_bench_iters")]
    bench_iterations: usize,
    request: SimRequestInput,
    #[serde(default)]
    response: Option<SimResponseInput>,
}

fn default_sim_fail_mode() -> CustomFailMode {
    CustomFailMode::FailClosed
}

fn default_method() -> String {
    "GET".into()
}
fn default_path() -> String {
    "/".into()
}
fn default_ip() -> String {
    "127.0.0.1".into()
}
fn default_status() -> u16 {
    200
}
fn default_fuel() -> u64 {
    DEFAULT_FUEL_LIMIT
}
fn default_phase() -> String {
    "pre_upstream".into()
}
fn default_bench_iters() -> usize {
    200
}

#[derive(Debug, Serialize)]
struct HeaderDiff {
    added: BTreeMap<String, String>,
    modified: BTreeMap<String, [String; 2]>,
    removed: Vec<String>,
}

#[derive(Debug, Serialize)]
struct LatencyStats {
    iterations: usize,
    min_us: f64,
    p50_us: f64,
    p95_us: f64,
    p99_us: f64,
    max_us: f64,
}

#[derive(Debug, Serialize)]
struct SimulateOutput {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    meta: Option<VeldaMeta>,
    compile_ms: u64,
    aot_compile_ms: u64,
    raw_size_bytes: usize,
    compressed_size_bytes: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    wasm_zstd_base64: Option<String>,
    action: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_status: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_body: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    final_status: Option<u16>,
    final_headers: BTreeMap<String, String>,
    final_body: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    header_diff: Option<HeaderDiff>,
    fuel_used: u64,
    fuel_limit: u64,
    memory_bytes: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    trapped: Option<String>,
    logs: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    latency: Option<LatencyStats>,
}

fn read_stdin_string() -> Result<String, String> {
    let mut s = String::new();
    std::io::stdin()
        .read_to_string(&mut s)
        .map_err(|e| format!("Failed to read stdin: {e}"))?;
    Ok(s)
}

fn parse_client_ip_u128(s: &str) -> u128 {
    match s.trim().parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(v4)) => {
            let oct = v4.octets();
            let v4_u32 = u32::from_be_bytes(oct);
            (0xFFFF_u128 << 32) | (v4_u32 as u128)
        }
        Ok(std::net::IpAddr::V6(v6)) => u128::from_be_bytes(v6.octets()),
        Err(_) => 0,
    }
}

fn build_headers(map: &BTreeMap<String, String>) -> HeaderWorkspace {
    let mut ws = HeaderWorkspace::default();
    for (k, v) in map {
        if let (Ok(name), Ok(val)) = (
            HeaderName::from_bytes(k.trim().as_bytes()),
            HeaderValue::from_bytes(v.as_bytes()),
        ) {
            ws.insert(name, val);
        }
    }
    ws
}

fn headers_to_map(ws: &HeaderWorkspace) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (k, v) in ws.iter() {
        out.insert(
            k.as_str().to_string(),
            String::from_utf8_lossy(v.as_bytes()).into_owned(),
        );
    }
    out
}

fn compute_header_diff(
    before: &BTreeMap<String, String>,
    after: &BTreeMap<String, String>,
) -> HeaderDiff {
    let before_lower: BTreeMap<String, String> = before
        .iter()
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.clone()))
        .collect();
    let mut added = BTreeMap::new();
    let mut modified = BTreeMap::new();
    let mut removed = Vec::new();

    for (k, v) in after {
        match before_lower.get(k) {
            None => {
                added.insert(k.clone(), v.clone());
            }
            Some(old) if old != v => {
                modified.insert(k.clone(), [old.clone(), v.clone()]);
            }
            _ => {}
        }
    }
    for k in before_lower.keys() {
        if !after.contains_key(k) {
            removed.push(k.clone());
        }
    }
    HeaderDiff {
        added,
        modified,
        removed,
    }
}

fn run_simulate(input: SimulateInput) -> SimulateOutput {
    let mut compile_ms = 0;
    let mut aot_compile_ms = 0;
    let mut sha256_opt: Option<String> = None;
    let raw_size_bytes: usize;
    let mut compressed_size_bytes = 0usize;
    let mut wasm_zstd_base64_opt: Option<String> = None;

    let raw_wasm: Vec<u8> = if let Some(ref z_b64) = input.wasm_zstd_base64 {
        let compressed = match base64::engine::general_purpose::STANDARD.decode(z_b64.trim()) {
            Ok(b) => b,
            Err(e) => {
                return sim_error(&format!("Invalid wasm_zstd_base64: {e}"), input.fuel_limit);
            }
        };
        compressed_size_bytes = compressed.len();
        match zstd::stream::decode_all(compressed.as_slice()) {
            Ok(w) => {
                raw_size_bytes = w.len();
                wasm_zstd_base64_opt = Some(z_b64.clone());
                w
            }
            Err(e) => return sim_error(&format!("Zstd decode failed: {e}"), input.fuel_limit),
        }
    } else if let Some(ref lang) = input.language {
        let comp = compiler::compile_source_or_binary(
            lang,
            input.source.as_deref(),
            input.wasm_base64.as_deref(),
        );
        if !comp.ok {
            return SimulateOutput {
                ok: false,
                error: comp.error,
                sha256: None,
                meta: None,
                compile_ms: comp.compile_ms,
                aot_compile_ms: comp.aot_compile_ms,
                raw_size_bytes: 0,
                compressed_size_bytes: 0,
                wasm_zstd_base64: None,
                action: "compile_error".into(),
                response_status: None,
                response_body: None,
                final_status: None,
                final_headers: BTreeMap::new(),
                final_body: String::new(),
                header_diff: None,
                fuel_used: 0,
                fuel_limit: input.fuel_limit,
                memory_bytes: 0,
                trapped: None,
                logs: Vec::new(),
                latency: None,
            };
        }
        compile_ms = comp.compile_ms;
        aot_compile_ms = comp.aot_compile_ms;
        sha256_opt = comp.sha256;
        raw_size_bytes = comp.raw_size_bytes;
        compressed_size_bytes = comp.compressed_size_bytes;
        wasm_zstd_base64_opt = comp.wasm_zstd_base64.clone();
        let z_bytes = base64::engine::general_purpose::STANDARD
            .decode(comp.wasm_zstd_base64.unwrap_or_default())
            .unwrap_or_default();
        zstd::stream::decode_all(z_bytes.as_slice()).unwrap_or_default()
    } else if let Some(ref b64) = input.wasm_base64 {
        match base64::engine::general_purpose::STANDARD.decode(b64.trim()) {
            Ok(w) => {
                raw_size_bytes = w.len();
                w
            }
            Err(e) => return sim_error(&format!("Invalid wasm_base64: {e}"), input.fuel_limit),
        }
    } else {
        return sim_error(
            "Provide either (language + source), wasm_base64, or wasm_zstd_base64",
            input.fuel_limit,
        );
    };

    let sha_str = sha256_opt.clone().unwrap_or_else(|| "0".repeat(64));
    let cfg = CustomWasmConfig {
        artifact_sha256: sha_str.clone(),
        task_weight: 0,
        run_in_background: false,
        fuel_limit: input.fuel_limit.clamp(1_000, 50_000_000),
        fail_mode: input.fail_mode,
        params: input.params,
        warm_slots_per_core: 2,
    };

    let aot_t0 = Instant::now();
    let plugin = match CustomWasmPlugin::from_wasm_bytes("sim-plugin", cfg, &raw_wasm) {
        Ok(p) => p,
        Err(e) => return sim_error(&e.to_string(), input.fuel_limit),
    };
    if aot_compile_ms == 0 {
        aot_compile_ms = aot_t0.elapsed().as_millis() as u64;
    }
    let _ = plugin.prewarm_current_core();

    let method = HttpMethod::from_bytes(input.request.method.trim().as_bytes());
    if method == HttpMethod::Unknown {
        return sim_error(
            &format!("Unsupported HTTP method '{}'", input.request.method),
            input.fuel_limit,
        );
    }

    let uri_str = if input.request.query.is_empty() {
        input.request.path.clone()
    } else {
        format!("{}?{}", input.request.path, input.request.query)
    };
    let uri: Uri = match uri_str.parse() {
        Ok(u) => u,
        Err(e) => return sim_error(&format!("Invalid URI '{uri_str}': {e}"), input.fuel_limit),
    };
    let ip_u128 = parse_client_ip_u128(&input.request.client_ip);

    let phase = match input.phase.trim().to_ascii_lowercase().as_str() {
        "pre_route" => PHASE_PRE_ROUTE,
        "post_response" => PHASE_POST_RESPONSE,
        _ => PHASE_PRE_UPSTREAM,
    };

    let bench_iters = input.bench_iterations.clamp(1, 2000);

    if phase == PHASE_POST_RESPONSE {
        let resp_in = input.response.unwrap_or(SimResponseInput {
            status: 200,
            headers: BTreeMap::new(),
            body: String::new(),
        });
        let mut req_state = RequestState::default().with_method(method);
        req_state.client_ip = ip_u128;
        let mut resp = L7Response::new(
            StatusCode::from_u16(resp_in.status).unwrap_or(StatusCode::OK),
            Version::HTTP_11,
            build_headers(&resp_in.headers),
            Body::from_bytes(resp_in.body.as_bytes().to_vec()),
        );

        let trace = plugin.simulate_response(&req_state, &mut resp);
        let final_headers = headers_to_map(&resp.headers);
        let diff = compute_header_diff(&resp_in.headers, &final_headers);
        let final_body = String::from_utf8_lossy(resp.body.as_slice()).into_owned();
        let final_status = resp.status.as_u16();

        let latency = if trace.trapped.is_none() {
            let mut samples = Vec::with_capacity(bench_iters);
            for i in 0..(bench_iters + 20) {
                let mut r = L7Response::new(
                    StatusCode::from_u16(resp_in.status).unwrap_or(StatusCode::OK),
                    Version::HTTP_11,
                    build_headers(&resp_in.headers),
                    Body::from_bytes(resp_in.body.as_bytes().to_vec()),
                );
                let t0 = Instant::now();
                velda_plugin::post_response::PostResponsePlugin::on_response(
                    &plugin,
                    &req_state,
                    &HeaderWorkspace::detached(),
                    &mut r,
                );
                let us = t0.elapsed().as_secs_f64() * 1_000_000.0;
                if i >= 20 {
                    samples.push(us);
                }
            }
            Some(calc_latency(&mut samples))
        } else {
            None
        };

        return SimulateOutput {
            ok: trace.trapped.is_none(),
            error: trace.trapped.clone(),
            sha256: Some(sha_str),
            meta: Some(plugin.meta()),
            compile_ms,
            aot_compile_ms,
            raw_size_bytes,
            compressed_size_bytes,
            wasm_zstd_base64: wasm_zstd_base64_opt,
            action: "continue".into(),
            response_status: None,
            response_body: None,
            final_status: Some(final_status),
            final_headers,
            final_body,
            header_diff: Some(diff),
            fuel_used: trace.fuel_used,
            fuel_limit: plugin.fuel_limit(),
            memory_bytes: trace.memory_bytes,
            trapped: trace.trapped,
            logs: trace.logs,
            latency,
        };
    }

    let mut req = L7Request::new(
        method,
        uri.clone(),
        Version::HTTP_11,
        build_headers(&input.request.headers),
        if input.request.body.is_empty() {
            Body::Empty
        } else {
            Body::from_bytes(input.request.body.as_bytes().to_vec())
        },
    );
    req.state.client_ip = ip_u128;
    let before_headers = headers_to_map(&req.headers);

    let trace = plugin.simulate_request(phase, &mut req);
    let final_headers = headers_to_map(&req.headers);
    let diff = compute_header_diff(&before_headers, &final_headers);
    let final_body = String::from_utf8_lossy(req.body.as_slice()).into_owned();

    let (action_str, resp_status, resp_body) = match &trace.action {
        Action::Continue => ("continue".to_string(), None, None),
        Action::Respond(r) => (
            "respond".to_string(),
            Some(r.status.as_u16()),
            Some(String::from_utf8_lossy(r.body.as_slice()).into_owned()),
        ),
        Action::Status(reason) => (format!("status:{reason:?}"), None, None),
        Action::Delay { .. } => ("delay".to_string(), None, None),
    };

    let latency = if trace.trapped.is_none() {
        let mut samples = Vec::with_capacity(bench_iters);
        for i in 0..(bench_iters + 20) {
            let mut r = L7Request::new(
                method,
                uri.clone(),
                Version::HTTP_11,
                build_headers(&input.request.headers),
                if input.request.body.is_empty() {
                    Body::Empty
                } else {
                    Body::from_bytes(input.request.body.as_bytes().to_vec())
                },
            );
            r.state.client_ip = ip_u128;
            let t0 = Instant::now();
            if phase == PHASE_PRE_ROUTE {
                let _ = velda_plugin::pre_route::PreRoutePlugin::on_request(&plugin, &mut r);
            } else {
                let mut targets = 0u32;
                let _ = velda_plugin::pre_upstream::PreUpstreamPlugin::on_upstream_request(
                    &plugin,
                    &mut r,
                    &mut targets,
                );
            }
            let us = t0.elapsed().as_secs_f64() * 1_000_000.0;
            if i >= 20 {
                samples.push(us);
            }
        }
        Some(calc_latency(&mut samples))
    } else {
        None
    };

    SimulateOutput {
        ok: trace.trapped.is_none(),
        error: trace.trapped.clone(),
        sha256: Some(sha_str),
        meta: Some(plugin.meta()),
        compile_ms,
        aot_compile_ms,
        raw_size_bytes,
        compressed_size_bytes,
        wasm_zstd_base64: wasm_zstd_base64_opt,
        action: action_str,
        response_status: resp_status,
        response_body: resp_body,
        final_status: None,
        final_headers,
        final_body,
        header_diff: Some(diff),
        fuel_used: trace.fuel_used,
        fuel_limit: plugin.fuel_limit(),
        memory_bytes: trace.memory_bytes,
        trapped: trace.trapped,
        logs: trace.logs,
        latency,
    }
}

fn calc_latency(samples: &mut [f64]) -> LatencyStats {
    samples.sort_by(|a, b| a.total_cmp(b));
    let n = samples.len();
    let pct = |p: f64| -> f64 {
        let idx = (((n as f64) * p).ceil() as usize)
            .saturating_sub(1)
            .min(n - 1);
        (samples[idx] * 100.0).round() / 100.0
    };
    LatencyStats {
        iterations: n,
        min_us: (samples[0] * 100.0).round() / 100.0,
        p50_us: pct(0.50),
        p95_us: pct(0.95),
        p99_us: pct(0.99),
        max_us: (samples[n - 1] * 100.0).round() / 100.0,
    }
}

fn sim_error(msg: &str, fuel_limit: u64) -> SimulateOutput {
    SimulateOutput {
        ok: false,
        error: Some(msg.to_string()),
        sha256: None,
        meta: None,
        compile_ms: 0,
        aot_compile_ms: 0,
        raw_size_bytes: 0,
        compressed_size_bytes: 0,
        wasm_zstd_base64: None,
        action: "error".into(),
        response_status: None,
        response_body: None,
        final_status: None,
        final_headers: BTreeMap::new(),
        final_body: String::new(),
        header_diff: None,
        fuel_used: 0,
        fuel_limit,
        memory_bytes: 0,
        trapped: None,
        logs: Vec::new(),
        latency: None,
    }
}

fn main() {
    let subcmd = std::env::args().nth(1).unwrap_or_default();
    match subcmd.as_str() {
        "toolchains" => {
            let list = compiler::probe_toolchains();
            println!("{}", serde_json::to_string(&list).unwrap());
        }
        "compile" => {
            let raw = match read_stdin_string() {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            };
            let input: CompileInput = match serde_json::from_str(&raw) {
                Ok(v) => v,
                Err(e) => {
                    println!(
                        "{}",
                        serde_json::json!({ "ok": false, "error": format!("Invalid JSON input: {e}") })
                    );
                    return;
                }
            };
            let res = compiler::compile_source_or_binary(
                &input.language,
                input.source.as_deref(),
                input.wasm_base64.as_deref(),
            );
            println!("{}", serde_json::to_string(&res).unwrap());
        }
        "simulate" => {
            let raw = match read_stdin_string() {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            };
            let input: SimulateInput = match serde_json::from_str(&raw) {
                Ok(v) => v,
                Err(e) => {
                    println!(
                        "{}",
                        serde_json::json!({ "ok": false, "error": format!("Invalid JSON input: {e}") })
                    );
                    return;
                }
            };
            let out = run_simulate(input);
            println!("{}", serde_json::to_string(&out).unwrap());
        }
        _ => {
            eprintln!("Usage: velda-plugin-sim <toolchains|compile|simulate>");
            std::process::exit(2);
        }
    }
}
