use std::collections::BTreeMap;
use std::io::Read;
use std::time::Instant;

use base64::Engine as _;
use http::header::{HeaderName, HeaderValue};
use http::{StatusCode, Version};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use velda_container::{
    BakedEtpTable, ContainerFailMode, ContainerImage, ContainerLimits, ETP_ERR_INVALID_BINDING,
    ETP_ERR_MALFORMED_REQUEST, ETP_STATUS_BACKEND_ERROR, ETP_STATUS_INVALID_REQUEST,
    ETP_STATUS_NOT_FOUND, ETP_STATUS_OK, ETP_STATUS_PERMISSION_DENIED, ETP_STATUS_TIMEOUT,
    ETP_STATUS_UNAVAILABLE, ETP_VERB_DEL, ETP_VERB_DEL_OBJECT, ETP_VERB_EXEC, ETP_VERB_EXPIRE,
    ETP_VERB_GET, ETP_VERB_GET_OBJECT, ETP_VERB_HEAD_OBJECT, ETP_VERB_HGET, ETP_VERB_HSET,
    ETP_VERB_HTTP_DELETE, ETP_VERB_HTTP_GET, ETP_VERB_HTTP_PATCH, ETP_VERB_HTTP_POST,
    ETP_VERB_HTTP_PUT, ETP_VERB_INCR, ETP_VERB_INVOKE, ETP_VERB_PRODUCE, ETP_VERB_PUBLISH,
    ETP_VERB_PUT_OBJECT, ETP_VERB_QUERY, ETP_VERB_RAW, ETP_VERB_REQUEST, ETP_VERB_SET,
    ETP_VERB_TX_BEGIN, ETP_VERB_TX_COMMIT, ETP_VERB_TX_ROLLBACK, ExecBackend, PHASE_POST_RESPONSE,
    PHASE_PRE_ROUTE, PHASE_PRE_UPSTREAM, PendingEtpCall, RUNTIME_SLICE_FUEL, RequestInput,
    SliceStart, SliceStep, VeldaMeta, decode_etp_request, encode_etp_response,
};
use velda_core::{Action, Body, HeaderWorkspace, HttpMethod, RequestState};

#[derive(Debug, Deserialize)]
struct ValidateInput {
    #[serde(default)]
    wasm_base64: Option<String>,
    #[serde(default)]
    wasm_zstd_base64: Option<String>,
    #[serde(default)]
    limits: ContainerLimits,
    #[serde(default)]
    serverless: bool,
    #[serde(default)]
    max_body_bytes: u32,
}

#[derive(Debug, Serialize)]
struct ValidateOutput {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    meta: Option<VeldaMeta>,
    #[serde(skip_serializing_if = "Option::is_none")]
    limits: Option<ContainerLimits>,
    #[serde(skip_serializing_if = "Option::is_none")]
    backend: Option<&'static str>,
    raw_size_bytes: usize,
    compressed_size_bytes: usize,
    native_code_bytes: usize,
    rodata_bytes: u32,
    linear_memory_bytes: usize,
    aot_compile_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    wasm_zstd_base64: Option<String>,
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
struct SimEtpBinding {
    id: String,
    kind: String,
}

#[derive(Debug, Deserialize)]
struct SimEtpMock {
    #[serde(default)]
    binding: Option<String>,
    #[serde(default)]
    verb: Option<String>,
    #[serde(default)]
    target: Option<String>,
    #[serde(default = "default_etp_status")]
    status: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    meta: BTreeMap<String, String>,
}

#[derive(Debug, Serialize)]
struct SimEtpTraceEntry {
    binding: String,
    verb: &'static str,
    target: String,
    body: String,
    reply_status: &'static str,
}

#[derive(Debug, Deserialize)]
struct SimulateInput {
    #[serde(default)]
    wasm_base64: Option<String>,
    #[serde(default)]
    wasm_zstd_base64: Option<String>,
    #[serde(default)]
    limits: ContainerLimits,
    #[serde(default)]
    serverless: bool,
    #[serde(default)]
    max_body_bytes: u32,
    #[serde(default = "default_fail_mode")]
    fail_mode: ContainerFailMode,
    #[serde(default)]
    env: BTreeMap<String, String>,
    #[serde(default)]
    etps: Vec<SimEtpBinding>,
    #[serde(default)]
    etp_mocks: Vec<SimEtpMock>,
    #[serde(default = "default_phase")]
    phase: String,
    #[serde(default = "default_bench_iters")]
    bench_iterations: usize,
    request: SimRequestInput,
    #[serde(default)]
    response: Option<SimResponseInput>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    backend: Option<&'static str>,
    aot_compile_ms: u64,
    raw_size_bytes: usize,
    compressed_size_bytes: usize,
    native_code_bytes: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    wasm_zstd_base64: Option<String>,
    action: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_status: Option<u16>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    response_headers: BTreeMap<String, String>,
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
    host_calls: u32,
    header_reads: u32,
    header_writes: u32,
    #[serde(skip_serializing_if = "is_zero_u32")]
    etp_calls: u32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    etp_trace: Vec<SimEtpTraceEntry>,
    dirty_pages: u32,
    memory_bytes: usize,
    rodata_bytes: u32,
    log_bytes: u32,
    log_truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    trapped: Option<String>,
    logs: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    latency: Option<LatencyStats>,
}

fn default_fail_mode() -> ContainerFailMode {
    ContainerFailMode::FailClosed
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
fn default_phase() -> String {
    "pre_upstream".into()
}
fn default_bench_iters() -> usize {
    200
}
fn default_etp_status() -> String {
    "ok".into()
}
fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

fn etp_verb_name(v: u16) -> &'static str {
    match v {
        ETP_VERB_GET => "get",
        ETP_VERB_SET => "set",
        ETP_VERB_DEL => "del",
        ETP_VERB_INCR => "incr",
        ETP_VERB_EXPIRE => "expire",
        ETP_VERB_HGET => "hget",
        ETP_VERB_HSET => "hset",
        ETP_VERB_QUERY => "query",
        ETP_VERB_EXEC => "exec",
        ETP_VERB_TX_BEGIN => "tx_begin",
        ETP_VERB_TX_COMMIT => "tx_commit",
        ETP_VERB_TX_ROLLBACK => "tx_rollback",
        ETP_VERB_PUT_OBJECT => "put_object",
        ETP_VERB_GET_OBJECT => "get_object",
        ETP_VERB_DEL_OBJECT => "del_object",
        ETP_VERB_HEAD_OBJECT => "head_object",
        ETP_VERB_PRODUCE => "produce",
        ETP_VERB_PUBLISH => "publish",
        ETP_VERB_REQUEST => "request",
        ETP_VERB_INVOKE => "invoke",
        ETP_VERB_HTTP_GET => "http_get",
        ETP_VERB_HTTP_POST => "http_post",
        ETP_VERB_HTTP_PUT => "http_put",
        ETP_VERB_HTTP_DELETE => "http_delete",
        ETP_VERB_HTTP_PATCH => "http_patch",
        ETP_VERB_RAW => "raw",
        _ => "unknown",
    }
}

fn etp_status_code(s: &str) -> u16 {
    match s.trim().to_ascii_lowercase().as_str() {
        "ok" => ETP_STATUS_OK,
        "not_found" => ETP_STATUS_NOT_FOUND,
        "invalid_request" => ETP_STATUS_INVALID_REQUEST,
        "permission_denied" => ETP_STATUS_PERMISSION_DENIED,
        "timeout" => ETP_STATUS_TIMEOUT,
        "backend_error" => ETP_STATUS_BACKEND_ERROR,
        "unavailable" => ETP_STATUS_UNAVAILABLE,
        _ => ETP_STATUS_BACKEND_ERROR,
    }
}

fn etp_status_name(code: u16) -> &'static str {
    match code {
        ETP_STATUS_OK => "ok",
        ETP_STATUS_NOT_FOUND => "not_found",
        ETP_STATUS_INVALID_REQUEST => "invalid_request",
        ETP_STATUS_PERMISSION_DENIED => "permission_denied",
        ETP_STATUS_TIMEOUT => "timeout",
        ETP_STATUS_BACKEND_ERROR => "backend_error",
        ETP_STATUS_UNAVAILABLE => "unavailable",
        _ => "backend_error",
    }
}

fn resolve_mock_etp(
    bindings: &[SimEtpBinding],
    mocks: &[SimEtpMock],
    call: &PendingEtpCall,
    trace: Option<&mut Vec<SimEtpTraceEntry>>,
) -> Result<Vec<u8>, i32> {
    let Some(binding) = bindings.get(call.binding_idx as usize) else {
        return Err(ETP_ERR_INVALID_BINDING);
    };
    let Ok(req) = decode_etp_request(&call.request) else {
        return Err(ETP_ERR_MALFORMED_REQUEST);
    };
    let verb_str = etp_verb_name(req.verb);
    let target_str = String::from_utf8_lossy(req.target);

    let matched = mocks.iter().find(|m| {
        m.binding
            .as_deref()
            .is_none_or(|b| b.eq_ignore_ascii_case(&binding.id))
            && m.verb
                .as_deref()
                .is_none_or(|v| v.eq_ignore_ascii_case(verb_str))
            && m.target.as_deref().is_none_or(|t| t == target_str.as_ref())
    });

    let (status_code, resp_bytes) = if let Some(mock) = matched {
        let code = etp_status_code(&mock.status);
        let meta_slices: Vec<(&[u8], &[u8])> = mock
            .meta
            .iter()
            .map(|(k, v)| (k.as_bytes(), v.as_bytes()))
            .collect();
        (
            code,
            encode_etp_response(code, 0, &meta_slices, mock.body.as_bytes()),
        )
    } else {
        (
            ETP_STATUS_NOT_FOUND,
            encode_etp_response(ETP_STATUS_NOT_FOUND, 0, &[], &[]),
        )
    };

    if let Some(tr) = trace {
        tr.push(SimEtpTraceEntry {
            binding: binding.id.clone(),
            verb: verb_str,
            target: target_str.into_owned(),
            body: String::from_utf8_lossy(req.body).into_owned(),
            reply_status: etp_status_name(status_code),
        });
    }
    Ok(resp_bytes)
}

#[allow(clippy::too_many_arguments)]
fn execute_sim_http(
    inst: &mut velda_container::ContainerInstance,
    image: &ContainerImage,
    input: &RequestInput<'_>,
    bindings: &[SimEtpBinding],
    mocks: &[SimEtpMock],
    mut trace: Option<&mut Vec<SimEtpTraceEntry>>,
    headers: &mut HeaderWorkspace,
    body: &mut Body,
    mut out_status: Option<&mut StatusCode>,
) -> velda_container::ContainerOutcome {
    if bindings.is_empty() {
        return inst.execute_http(image, input, headers, body, out_status);
    }
    let (mut run, mut step) = match inst.start_http_slice(
        image,
        input,
        RUNTIME_SLICE_FUEL,
        headers,
        body,
        out_status.as_deref_mut(),
    ) {
        SliceStart::Done(out) => return out,
        SliceStart::Yielded(r) => (r, SliceStep::Yielded { yields: 1 }),
        SliceStart::PendingEtp(r, call) => (r, SliceStep::PendingEtp(call)),
    };
    loop {
        match step {
            SliceStep::Done(out) => return out,
            SliceStep::Yielded { .. } => {
                step = inst.resume_http_slice(
                    image,
                    input,
                    &mut run,
                    headers,
                    body,
                    out_status.as_deref_mut(),
                );
            }
            SliceStep::PendingEtp(call) => {
                let reply = resolve_mock_etp(bindings, mocks, &call, trace.as_deref_mut());
                step = inst.resume_http_slice_etp(
                    image,
                    input,
                    &mut run,
                    reply.as_deref().map_err(|&c| c),
                    headers,
                    body,
                    out_status.as_deref_mut(),
                );
            }
        }
    }
}

fn backend_name(b: ExecBackend) -> &'static str {
    match b {
        ExecBackend::NativeX86_64 => "native_x86_64",
        ExecBackend::PortableVm => "portable_vm",
    }
}

fn encode_hex_sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn decode_wasm_input(
    wasm_base64: Option<&str>,
    wasm_zstd_base64: Option<&str>,
) -> Result<(Vec<u8>, Vec<u8>, String), String> {
    if let Some(z_b64) = wasm_zstd_base64 {
        let compressed = base64::engine::general_purpose::STANDARD
            .decode(z_b64.trim())
            .map_err(|e| format!("invalid wasm_zstd_base64: {e}"))?;
        let raw = zstd::stream::decode_all(compressed.as_slice())
            .map_err(|e| format!("zstd decode failed: {e}"))?;
        let sha = encode_hex_sha256(&raw);
        return Ok((raw, compressed, sha));
    }
    if let Some(b64) = wasm_base64 {
        let raw = base64::engine::general_purpose::STANDARD
            .decode(b64.trim())
            .map_err(|e| format!("invalid wasm_base64: {e}"))?;
        let compressed = zstd::stream::encode_all(raw.as_slice(), 3)
            .map_err(|e| format!("zstd encode failed: {e}"))?;
        let sha = encode_hex_sha256(&raw);
        return Ok((raw, compressed, sha));
    }
    Err("provide either wasm_base64 or wasm_zstd_base64".into())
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

fn run_validate(input: ValidateInput) -> ValidateOutput {
    let (raw, compressed, sha) = match decode_wasm_input(
        input.wasm_base64.as_deref(),
        input.wasm_zstd_base64.as_deref(),
    ) {
        Ok(v) => v,
        Err(e) => {
            return ValidateOutput {
                ok: false,
                error: Some(e),
                sha256: None,
                meta: None,
                limits: None,
                backend: None,
                raw_size_bytes: 0,
                compressed_size_bytes: 0,
                native_code_bytes: 0,
                rodata_bytes: 0,
                linear_memory_bytes: 0,
                aot_compile_ms: 0,
                wasm_zstd_base64: None,
            };
        }
    };
    let t0 = Instant::now();
    let load_res = if input.serverless {
        ContainerImage::from_wasm_serverless(&raw, input.limits, input.max_body_bytes)
    } else {
        ContainerImage::from_wasm(&raw, input.limits)
    };
    let image = match load_res {
        Ok(i) => i,
        Err(e) => {
            return ValidateOutput {
                ok: false,
                error: Some(e.to_string()),
                sha256: Some(sha),
                meta: None,
                limits: Some(input.limits),
                backend: None,
                raw_size_bytes: raw.len(),
                compressed_size_bytes: compressed.len(),
                native_code_bytes: 0,
                rodata_bytes: 0,
                linear_memory_bytes: 0,
                aot_compile_ms: t0.elapsed().as_millis() as u64,
                wasm_zstd_base64: None,
            };
        }
    };
    let inst = match image.instantiate() {
        Ok(i) => i,
        Err(e) => {
            return ValidateOutput {
                ok: false,
                error: Some(e.to_string()),
                sha256: Some(sha),
                meta: Some(image.meta()),
                limits: Some(input.limits),
                backend: Some(backend_name(image.backend)),
                raw_size_bytes: raw.len(),
                compressed_size_bytes: compressed.len(),
                native_code_bytes: image.native_code_bytes(),
                rodata_bytes: image.module.total_rodata_bytes,
                linear_memory_bytes: 0,
                aot_compile_ms: t0.elapsed().as_millis() as u64,
                wasm_zstd_base64: None,
            };
        }
    };
    let aot_ms = t0.elapsed().as_millis() as u64;
    let z_b64 = base64::engine::general_purpose::STANDARD.encode(&compressed);
    ValidateOutput {
        ok: true,
        error: None,
        sha256: Some(sha),
        meta: Some(image.meta()),
        limits: Some(image.limits()),
        backend: Some(backend_name(image.backend)),
        raw_size_bytes: raw.len(),
        compressed_size_bytes: compressed.len(),
        native_code_bytes: image.native_code_bytes(),
        rodata_bytes: image.module.total_rodata_bytes,
        linear_memory_bytes: inst.arena.current_linear_len,
        aot_compile_ms: aot_ms,
        wasm_zstd_base64: Some(z_b64),
    }
}

fn sim_error(msg: &str, fuel_limit: u64) -> SimulateOutput {
    SimulateOutput {
        ok: false,
        error: Some(msg.to_string()),
        sha256: None,
        meta: None,
        backend: None,
        aot_compile_ms: 0,
        raw_size_bytes: 0,
        compressed_size_bytes: 0,
        native_code_bytes: 0,
        wasm_zstd_base64: None,
        action: "error".into(),
        response_status: None,
        response_headers: BTreeMap::new(),
        response_body: None,
        final_status: None,
        final_headers: BTreeMap::new(),
        final_body: String::new(),
        header_diff: None,
        fuel_used: 0,
        fuel_limit,
        host_calls: 0,
        header_reads: 0,
        header_writes: 0,
        etp_calls: 0,
        etp_trace: Vec::new(),
        dirty_pages: 0,
        memory_bytes: 0,
        rodata_bytes: 0,
        log_bytes: 0,
        log_truncated: false,
        trapped: None,
        logs: Vec::new(),
        latency: None,
    }
}

fn run_simulate(input: SimulateInput) -> SimulateOutput {
    let (raw, compressed, sha) = match decode_wasm_input(
        input.wasm_base64.as_deref(),
        input.wasm_zstd_base64.as_deref(),
    ) {
        Ok(v) => v,
        Err(e) => return sim_error(&e, input.limits.max_fuel),
    };
    let z_b64 = base64::engine::general_purpose::STANDARD.encode(&compressed);

    let t0 = Instant::now();
    let load_res = if input.serverless {
        ContainerImage::from_wasm_serverless(&raw, input.limits, input.max_body_bytes)
    } else {
        ContainerImage::from_wasm(&raw, input.limits)
    };
    let image = match load_res {
        Ok(i) => i,
        Err(e) => return sim_error(&e.to_string(), input.limits.max_fuel),
    };
    let baked_env = match velda_container::BakedEnvTable::build(&input.env, None, b"") {
        Ok(t) => t,
        Err(e) => return sim_error(&e.to_string(), input.limits.max_fuel),
    };
    let etp_entries: Vec<(&str, &str)> = input
        .etps
        .iter()
        .map(|e| (e.id.as_str(), e.kind.as_str()))
        .collect();
    let baked_etp = match BakedEtpTable::build(&etp_entries) {
        Ok(t) => t,
        Err(e) => return sim_error(&e.to_string(), input.limits.max_fuel),
    };
    let mut inst = match image.instantiate_with_env_and_etp(baked_env.as_bytes(), &baked_etp) {
        Ok(i) => i,
        Err(e) => return sim_error(&e.to_string(), input.limits.max_fuel),
    };
    let aot_compile_ms = t0.elapsed().as_millis() as u64;

    let method = HttpMethod::from_bytes(input.request.method.trim().as_bytes());
    if method == HttpMethod::Unknown {
        return sim_error(
            &format!("unsupported HTTP method '{}'", input.request.method),
            input.limits.max_fuel,
        );
    }

    let phase = match input.phase.trim().to_ascii_lowercase().as_str() {
        "pre_route" => PHASE_PRE_ROUTE,
        "post_response" => PHASE_POST_RESPONSE,
        _ => PHASE_PRE_UPSTREAM,
    };
    let bench_iters = input.bench_iterations.clamp(1, 2000);
    let _ = Version::HTTP_11;
    let sim_state = RequestState::new(
        velda_core::request_id::next_request_id(velda_core::clock::now_unix_nanos()).0,
    );

    if phase == PHASE_POST_RESPONSE {
        let resp_in = input.response.unwrap_or(SimResponseInput {
            status: 200,
            headers: BTreeMap::new(),
            body: String::new(),
        });
        let mut status = StatusCode::from_u16(resp_in.status).unwrap_or(StatusCode::OK);
        let mut headers = build_headers(&resp_in.headers);
        let mut body = Body::from_bytes(resp_in.body.as_bytes().to_vec());
        let req_in = RequestInput {
            state: &sim_state,
            phase,
            method,
            status: resp_in.status,
            path: b"",
            query: b"",
            client_ip: input.request.client_ip.as_bytes(),
            fail_mode: input.fail_mode,
            fuel_limit: input.limits.max_fuel,
            need_start_ns: false,
            emit_log_store: false,
            capture_logs: true,
        };
        let mut etp_trace = Vec::new();
        let outcome = execute_sim_http(
            &mut inst,
            &image,
            &req_in,
            &input.etps,
            &input.etp_mocks,
            Some(&mut etp_trace),
            &mut headers,
            &mut body,
            Some(&mut status),
        );
        let final_headers = headers_to_map(&headers);
        let diff = compute_header_diff(&resp_in.headers, &final_headers);
        let final_body = String::from_utf8_lossy(body.as_slice()).into_owned();
        let final_status = status.as_u16();

        let latency = if outcome.telemetry.trap.is_none() {
            let mut samples = Vec::with_capacity(bench_iters);
            let bench_in = RequestInput {
                capture_logs: false,
                ..req_in
            };
            for i in 0..(bench_iters + 20) {
                let mut st = StatusCode::from_u16(resp_in.status).unwrap_or(StatusCode::OK);
                let mut h = build_headers(&resp_in.headers);
                let mut b = Body::from_bytes(resp_in.body.as_bytes().to_vec());
                let b0 = Instant::now();
                let _ = execute_sim_http(
                    &mut inst,
                    &image,
                    &bench_in,
                    &input.etps,
                    &input.etp_mocks,
                    None,
                    &mut h,
                    &mut b,
                    Some(&mut st),
                );
                let us = b0.elapsed().as_secs_f64() * 1_000_000.0;
                if i >= 20 {
                    samples.push(us);
                }
            }
            Some(calc_latency(&mut samples))
        } else {
            None
        };

        let trapped = outcome.telemetry.trap.map(|t| t.to_string());
        return SimulateOutput {
            ok: trapped.is_none(),
            error: trapped.clone(),
            sha256: Some(sha),
            meta: Some(image.meta()),
            backend: Some(backend_name(image.backend)),
            aot_compile_ms,
            raw_size_bytes: raw.len(),
            compressed_size_bytes: compressed.len(),
            native_code_bytes: image.native_code_bytes(),
            wasm_zstd_base64: Some(z_b64),
            action: "continue".into(),
            response_status: None,
            response_headers: BTreeMap::new(),
            response_body: None,
            final_status: Some(final_status),
            final_headers,
            final_body,
            header_diff: Some(diff),
            fuel_used: outcome.telemetry.fuel_used,
            fuel_limit: outcome.telemetry.fuel_limit,
            host_calls: outcome.telemetry.host_calls,
            header_reads: outcome.telemetry.header_reads,
            header_writes: outcome.telemetry.header_writes,
            etp_calls: outcome.telemetry.etp_calls,
            etp_trace,
            dirty_pages: outcome.telemetry.dirty_pages,
            memory_bytes: outcome.telemetry.linear_memory_bytes,
            rodata_bytes: outcome.telemetry.rodata_bytes,
            log_bytes: outcome.telemetry.log_bytes,
            log_truncated: outcome.telemetry.log_truncated,
            trapped,
            logs: outcome.logs,
            latency,
        };
    }

    let mut headers = build_headers(&input.request.headers);
    let before_headers = headers_to_map(&headers);
    let mut body = if input.request.body.is_empty() {
        Body::Empty
    } else {
        Body::from_bytes(input.request.body.as_bytes().to_vec())
    };
    let req_in = RequestInput {
        state: &sim_state,
        phase,
        method,
        status: 0,
        path: input.request.path.as_bytes(),
        query: input.request.query.as_bytes(),
        client_ip: input.request.client_ip.as_bytes(),
        fail_mode: input.fail_mode,
        fuel_limit: input.limits.max_fuel,
        need_start_ns: false,
        emit_log_store: false,
        capture_logs: true,
    };

    let mut etp_trace = Vec::new();
    let outcome = execute_sim_http(
        &mut inst,
        &image,
        &req_in,
        &input.etps,
        &input.etp_mocks,
        Some(&mut etp_trace),
        &mut headers,
        &mut body,
        None,
    );
    let final_headers = headers_to_map(&headers);
    let diff = compute_header_diff(&before_headers, &final_headers);
    let final_body = String::from_utf8_lossy(body.as_slice()).into_owned();

    let (action_str, resp_status, resp_headers, resp_body) = match &outcome.action {
        Action::Continue => ("continue".to_string(), None, BTreeMap::new(), None),
        Action::Respond(r) => {
            let mut rh = BTreeMap::new();
            for (k, v) in r.headers.iter() {
                if let Ok(vs) = v.to_str() {
                    rh.entry(k.as_str().to_string())
                        .and_modify(|cur: &mut String| {
                            cur.push_str(", ");
                            cur.push_str(vs);
                        })
                        .or_insert_with(|| vs.to_string());
                }
            }
            (
                "respond".to_string(),
                Some(r.status.as_u16()),
                rh,
                Some(String::from_utf8_lossy(r.body.as_slice()).into_owned()),
            )
        }
        Action::Status(reason) => (format!("status:{reason:?}"), None, BTreeMap::new(), None),
        Action::Delay { .. } => ("delay".to_string(), None, BTreeMap::new(), None),
    };

    let latency = if outcome.telemetry.trap.is_none() {
        let mut samples = Vec::with_capacity(bench_iters);
        let bench_in = RequestInput {
            capture_logs: false,
            ..req_in
        };
        for i in 0..(bench_iters + 20) {
            let mut h = build_headers(&input.request.headers);
            let mut b = if input.request.body.is_empty() {
                Body::Empty
            } else {
                Body::from_bytes(input.request.body.as_bytes().to_vec())
            };
            let b0 = Instant::now();
            let _ = execute_sim_http(
                &mut inst,
                &image,
                &bench_in,
                &input.etps,
                &input.etp_mocks,
                None,
                &mut h,
                &mut b,
                None,
            );
            let us = b0.elapsed().as_secs_f64() * 1_000_000.0;
            if i >= 20 {
                samples.push(us);
            }
        }
        Some(calc_latency(&mut samples))
    } else {
        None
    };

    let trapped = outcome.telemetry.trap.map(|t| t.to_string());
    SimulateOutput {
        ok: trapped.is_none(),
        error: trapped.clone(),
        sha256: Some(sha),
        meta: Some(image.meta()),
        backend: Some(backend_name(image.backend)),
        aot_compile_ms,
        raw_size_bytes: raw.len(),
        compressed_size_bytes: compressed.len(),
        native_code_bytes: image.native_code_bytes(),
        wasm_zstd_base64: Some(z_b64),
        action: action_str,
        response_status: resp_status,
        response_headers: resp_headers,
        response_body: resp_body,
        final_status: None,
        final_headers,
        final_body,
        header_diff: Some(diff),
        fuel_used: outcome.telemetry.fuel_used,
        fuel_limit: outcome.telemetry.fuel_limit,
        host_calls: outcome.telemetry.host_calls,
        header_reads: outcome.telemetry.header_reads,
        header_writes: outcome.telemetry.header_writes,
        etp_calls: outcome.telemetry.etp_calls,
        etp_trace,
        dirty_pages: outcome.telemetry.dirty_pages,
        memory_bytes: outcome.telemetry.linear_memory_bytes,
        rodata_bytes: outcome.telemetry.rodata_bytes,
        log_bytes: outcome.telemetry.log_bytes,
        log_truncated: outcome.telemetry.log_truncated,
        trapped,
        logs: outcome.logs,
        latency,
    }
}

fn read_stdin_string() -> Result<String, String> {
    let mut s = String::new();
    std::io::stdin()
        .read_to_string(&mut s)
        .map_err(|e| format!("failed to read stdin: {e}"))?;
    Ok(s)
}

fn main() {
    let subcmd = std::env::args().nth(1).unwrap_or_default();
    match subcmd.as_str() {
        "validate" => {
            let raw = match read_stdin_string() {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            };
            let input: ValidateInput = match serde_json::from_str(&raw) {
                Ok(v) => v,
                Err(e) => {
                    println!(
                        "{}",
                        serde_json::json!({ "ok": false, "error": format!("Invalid JSON input: {e}") })
                    );
                    return;
                }
            };
            println!("{}", serde_json::to_string(&run_validate(input)).unwrap());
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
            println!("{}", serde_json::to_string(&run_simulate(input)).unwrap());
        }
        _ => {
            eprintln!("Usage: velda-container <validate|simulate>");
            std::process::exit(2);
        }
    }
}
