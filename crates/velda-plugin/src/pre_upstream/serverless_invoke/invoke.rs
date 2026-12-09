use std::fmt::Write as _;
use std::io::{Error, ErrorKind};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use bytes::Bytes;
use http::StatusCode;
use http::header::{HeaderName, HeaderValue};
use ring::digest::{SHA256, digest};
use ring::hmac;
use velda_core::L7Response;
use velda_etp::connect::EtpStream;
use velda_etp::{EtpError, EtpKind, FaasEtpConfig, StreamPool};

use crate::pre_upstream::serverless_invoke::config::{
    InvocationMode, PayloadFormat, ServerlessInvokeConfig,
};
use crate::wire_baked::{format_amz_timestamps_bytes, format_hex64};

const MAX_RESPONSE_HEADER_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone)]
pub struct FaasInvocationInput {
    pub method: String,
    pub path: String,
    pub query: String,
    pub headers: Vec<(String, String)>,
    pub body: Bytes,
    pub client_ip: String,
    pub epoch_sec: u64,
}

#[derive(Debug)]
pub struct FaasWireResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let d = digest(&SHA256, bytes);
    let mut arr = [0u8; 32];
    arr.copy_from_slice(d.as_ref());
    let mut hex = [0u8; 64];
    format_hex64(&arr, &mut hex);
    String::from_utf8_lossy(&hex).into_owned()
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let k = hmac::Key::new(hmac::HMAC_SHA256, key);
    hmac::sign(&k, data).as_ref().to_vec()
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn is_hop_by_hop_header(name: &str) -> bool {
    name.eq_ignore_ascii_case("connection")
        || name.eq_ignore_ascii_case("keep-alive")
        || name.eq_ignore_ascii_case("proxy-authenticate")
        || name.eq_ignore_ascii_case("proxy-authorization")
        || name.eq_ignore_ascii_case("te")
        || name.eq_ignore_ascii_case("trailer")
        || name.eq_ignore_ascii_case("transfer-encoding")
        || name.eq_ignore_ascii_case("upgrade")
        || name.eq_ignore_ascii_case("host")
        || name.eq_ignore_ascii_case("content-length")
}

fn sanitize_header_value(v: &str) -> String {
    v.replace(['\r', '\n'], " ")
}

fn encode_api_gateway_v2_event(input: &FaasInvocationInput) -> Vec<u8> {
    let mut headers_map = serde_json::Map::with_capacity(input.headers.len());
    for (k, v) in &input.headers {
        headers_map.insert(k.to_ascii_lowercase(), serde_json::Value::String(v.clone()));
    }

    let mut query_map = serde_json::Map::new();
    if !input.query.is_empty() {
        for pair in input.query.split('&') {
            if pair.is_empty() {
                continue;
            }
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            query_map.insert(k.to_string(), serde_json::Value::String(v.to_string()));
        }
    }

    let (body_val, is_b64) = if input.body.is_empty() {
        (serde_json::Value::String(String::new()), false)
    } else if let Ok(s) = std::str::from_utf8(&input.body) {
        (serde_json::Value::String(s.to_string()), false)
    } else {
        (
            serde_json::Value::String(BASE64_STD.encode(&input.body)),
            true,
        )
    };

    let event = serde_json::json!({
        "version": "2.0",
        "routeKey": format!("{} {}", input.method, input.path),
        "rawPath": input.path,
        "rawQueryString": input.query,
        "headers": headers_map,
        "queryStringParameters": query_map,
        "requestContext": {
            "http": {
                "method": input.method,
                "path": input.path,
                "protocol": "HTTP/1.1",
                "sourceIp": input.client_ip,
            },
            "timeEpoch": input.epoch_sec * 1000,
        },
        "body": body_val,
        "isBase64Encoded": is_b64,
    });
    serde_json::to_vec(&event).unwrap_or_default()
}

fn encode_json_envelope(input: &FaasInvocationInput) -> Vec<u8> {
    let mut headers_map = serde_json::Map::with_capacity(input.headers.len());
    for (k, v) in &input.headers {
        headers_map.insert(k.to_ascii_lowercase(), serde_json::Value::String(v.clone()));
    }
    let (body_val, is_b64) = if input.body.is_empty() {
        (serde_json::Value::Null, false)
    } else if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&input.body) {
        (v, false)
    } else if let Ok(s) = std::str::from_utf8(&input.body) {
        (serde_json::Value::String(s.to_string()), false)
    } else {
        (
            serde_json::Value::String(BASE64_STD.encode(&input.body)),
            true,
        )
    };

    let envelope = serde_json::json!({
        "method": input.method,
        "path": input.path,
        "query": input.query,
        "headers": headers_map,
        "body": body_val,
        "is_base64_encoded": is_b64,
        "client_ip": input.client_ip,
    });
    serde_json::to_vec(&envelope).unwrap_or_default()
}

fn resolve_function_name<'a>(
    plugin_cfg: &'a ServerlessInvokeConfig,
    etp_cfg: &'a FaasEtpConfig,
) -> Option<&'a str> {
    plugin_cfg
        .function_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            etp_cfg
                .default_function
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
}

fn resolve_target_path_and_query(
    plugin_cfg: &ServerlessInvokeConfig,
    etp_cfg: &FaasEtpConfig,
    input: &FaasInvocationInput,
) -> (String, String) {
    if let Some(override_path) = plugin_cfg
        .path_override
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return (override_path.to_string(), input.query.clone());
    }

    let fn_name = resolve_function_name(plugin_cfg, etp_cfg);

    match etp_cfg.kind {
        EtpKind::AwsLambda => {
            if let Some(fn_id) = fn_name {
                let path = format!("/2015-03-31/functions/{fn_id}/invocations");
                let qualifier = plugin_cfg
                    .qualifier
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or(etp_cfg.qualifier.as_deref());
                let query = qualifier
                    .map(|q| format!("Qualifier={q}"))
                    .unwrap_or_default();
                (path, query)
            } else {
                let path = join_base_and_suffix(&etp_cfg.base_path, &input.path);
                (path, input.query.clone())
            }
        }
        EtpKind::OpenWhisk => {
            let ns = etp_cfg.namespace.as_deref().unwrap_or("_");
            let action = fn_name.unwrap_or_else(|| input.path.trim_start_matches('/'));
            if etp_cfg.web_action {
                (format!("/api/v1/web/{ns}/{action}"), input.query.clone())
            } else {
                let blocking = match plugin_cfg.invocation_mode {
                    InvocationMode::Sync => "true",
                    InvocationMode::Async => "false",
                };
                (
                    format!("/api/v1/namespaces/{ns}/actions/{action}"),
                    format!("blocking={blocking}&result=true"),
                )
            }
        }
        EtpKind::OpenFaaS => {
            let fn_seg = fn_name.unwrap_or_else(|| input.path.trim_start_matches('/'));
            let prefix = match plugin_cfg.invocation_mode {
                InvocationMode::Sync => "/function",
                InvocationMode::Async => "/async-function",
            };
            (format!("{prefix}/{fn_seg}"), input.query.clone())
        }
        EtpKind::TencentScf
            if etp_cfg.access_key_id.is_some() && etp_cfg.secret_access_key.is_some() =>
        {
            ("/".to_string(), String::new())
        }
        _ => {
            let suffix = if let Some(fn_seg) = fn_name {
                format!("/{fn_seg}")
            } else {
                input.path.clone()
            };
            (
                join_base_and_suffix(&etp_cfg.base_path, &suffix),
                input.query.clone(),
            )
        }
    }
}

fn join_base_and_suffix(base: &str, suffix: &str) -> String {
    let b = base.trim_end_matches('/');
    let s = if suffix.starts_with('/') {
        suffix.to_string()
    } else if suffix.is_empty() {
        String::new()
    } else {
        format!("/{suffix}")
    };
    if b.is_empty() {
        if s.is_empty() { "/".to_string() } else { s }
    } else {
        format!("{b}{s}")
    }
}

#[allow(clippy::too_many_arguments)]
fn build_aws_sigv4_headers(
    method: &str,
    uri_path: &str,
    canonical_query: &str,
    host_header: &str,
    payload: &[u8],
    etp_cfg: &FaasEtpConfig,
    epoch_sec: u64,
    invocation_type: &str,
) -> Vec<(String, String)> {
    let region = etp_cfg.region.as_deref().unwrap_or("us-east-1");
    let access_key = etp_cfg.access_key_id.as_deref().unwrap_or("");
    let secret_key = etp_cfg.secret_access_key.as_deref().unwrap_or("");

    let (date_b, full_b) = format_amz_timestamps_bytes(epoch_sec);
    let date_short = String::from_utf8_lossy(&date_b).into_owned();
    let amz_date = String::from_utf8_lossy(&full_b).into_owned();
    let payload_hash = sha256_hex(payload);

    let mut signed_pairs = vec![
        ("host".to_string(), host_header.to_string()),
        ("x-amz-content-sha256".to_string(), payload_hash.clone()),
        ("x-amz-date".to_string(), amz_date.clone()),
        (
            "x-amz-invocation-type".to_string(),
            invocation_type.to_string(),
        ),
    ];
    if let Some(tok) = etp_cfg.session_token.as_deref() {
        signed_pairs.push(("x-amz-security-token".to_string(), tok.to_string()));
    }
    signed_pairs.sort_by(|a, b| a.0.cmp(&b.0));

    let mut canonical_headers = String::with_capacity(256);
    let mut signed_headers = String::with_capacity(96);
    for (idx, (k, v)) in signed_pairs.iter().enumerate() {
        let _ = writeln!(canonical_headers, "{k}:{v}");
        if idx > 0 {
            signed_headers.push(';');
        }
        signed_headers.push_str(k);
    }

    let canonical_request = format!(
        "{method}\n{uri_path}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
    );
    let scope = format!("{date_short}/{region}/lambda/aws4_request");
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );

    let k_date = hmac_sha256(
        format!("AWS4{secret_key}").as_bytes(),
        date_short.as_bytes(),
    );
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, b"lambda");
    let k_sign = hmac_sha256(&k_service, b"aws4_request");
    let signature = hex_lower(&hmac_sha256(&k_sign, string_to_sign.as_bytes()));

    let auth = format!(
        "AWS4-HMAC-SHA256 Credential={access_key}/{scope}, SignedHeaders={signed_headers}, Signature={signature}"
    );

    let mut out = vec![
        ("X-Amz-Date".to_string(), amz_date),
        ("X-Amz-Content-Sha256".to_string(), payload_hash),
        (
            "X-Amz-Invocation-Type".to_string(),
            invocation_type.to_string(),
        ),
        ("Authorization".to_string(), auth),
    ];
    if let Some(tok) = etp_cfg.session_token.as_deref() {
        out.push(("X-Amz-Security-Token".to_string(), tok.to_string()));
    }
    out
}

fn build_alibaba_acs3_headers(
    method: &str,
    uri_path: &str,
    canonical_query: &str,
    host_header: &str,
    payload: &[u8],
    etp_cfg: &FaasEtpConfig,
    epoch_sec: u64,
) -> Vec<(String, String)> {
    let access_key = etp_cfg.access_key_id.as_deref().unwrap_or("");
    let secret_key = etp_cfg.secret_access_key.as_deref().unwrap_or("");
    let (_, full_b) = format_amz_timestamps_bytes(epoch_sec);
    let full = String::from_utf8_lossy(&full_b);
    let iso_date = format!(
        "{}-{}-{}T{}:{}:{}Z",
        &full[0..4],
        &full[4..6],
        &full[6..8],
        &full[9..11],
        &full[11..13],
        &full[13..15]
    );
    let nonce = format!("velda-{epoch_sec}");
    let payload_hash = sha256_hex(payload);

    let canonical_headers = format!(
        "host:{host_header}\nx-acs-content-sha256:{payload_hash}\nx-acs-date:{iso_date}\nx-acs-signature-nonce:{nonce}\n"
    );
    let signed_headers = "host;x-acs-content-sha256;x-acs-date;x-acs-signature-nonce";
    let canonical_request = format!(
        "{method}\n{uri_path}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
    );
    let string_to_sign = format!(
        "ACS3-HMAC-SHA256\n{}",
        sha256_hex(canonical_request.as_bytes())
    );
    let signature = hex_lower(&hmac_sha256(
        secret_key.as_bytes(),
        string_to_sign.as_bytes(),
    ));
    let auth = format!(
        "ACS3-HMAC-SHA256 Credential={access_key},SignedHeaders={signed_headers},Signature={signature}"
    );

    vec![
        ("x-acs-date".to_string(), iso_date),
        ("x-acs-content-sha256".to_string(), payload_hash),
        ("x-acs-signature-nonce".to_string(), nonce),
        ("Authorization".to_string(), auth),
    ]
}

fn build_tencent_tc3_headers(
    host_header: &str,
    payload: &[u8],
    etp_cfg: &FaasEtpConfig,
    epoch_sec: u64,
) -> Vec<(String, String)> {
    let region = etp_cfg.region.as_deref().unwrap_or("ap-guangzhou");
    let secret_id = etp_cfg.access_key_id.as_deref().unwrap_or("");
    let secret_key = etp_cfg.secret_access_key.as_deref().unwrap_or("");
    let (date_b, _) = format_amz_timestamps_bytes(epoch_sec);
    let date_raw = String::from_utf8_lossy(&date_b);
    let date_dash = format!(
        "{}-{}-{}",
        &date_raw[0..4],
        &date_raw[4..6],
        &date_raw[6..8]
    );
    let ts_str = epoch_sec.to_string();
    let payload_hash = sha256_hex(payload);

    let canonical_headers = format!("content-type:application/json\nhost:{host_header}\n");
    let signed_headers = "content-type;host";
    let canonical_request =
        format!("POST\n/\n\n{canonical_headers}\n{signed_headers}\n{payload_hash}");
    let scope = format!("{date_dash}/scf/tc3_request");
    let string_to_sign = format!(
        "TC3-HMAC-SHA256\n{ts_str}\n{scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );

    let k_date = hmac_sha256(format!("TC3{secret_key}").as_bytes(), date_dash.as_bytes());
    let k_service = hmac_sha256(&k_date, b"scf");
    let k_sign = hmac_sha256(&k_service, b"tc3_request");
    let signature = hex_lower(&hmac_sha256(&k_sign, string_to_sign.as_bytes()));
    let auth = format!(
        "TC3-HMAC-SHA256 Credential={secret_id}/{scope}, SignedHeaders={signed_headers}, Signature={signature}"
    );

    vec![
        ("X-TC-Action".to_string(), "Invoke".to_string()),
        ("X-TC-Version".to_string(), "2018-04-16".to_string()),
        ("X-TC-Region".to_string(), region.to_string()),
        ("X-TC-Timestamp".to_string(), ts_str),
        ("Authorization".to_string(), auth),
    ]
}

pub fn build_faas_http1_request(
    plugin_cfg: &ServerlessInvokeConfig,
    etp_cfg: &FaasEtpConfig,
    input: &FaasInvocationInput,
) -> Vec<u8> {
    let (target_path, target_query) = resolve_target_path_and_query(plugin_cfg, etp_cfg, input);
    let use_tencent_rpc = etp_cfg.kind == EtpKind::TencentScf
        && etp_cfg.access_key_id.is_some()
        && etp_cfg.secret_access_key.is_some();

    let (method, body_bytes, forced_content_type): (&str, Vec<u8>, Option<&str>) =
        if use_tencent_rpc {
            let fn_name = resolve_function_name(plugin_cfg, etp_cfg).unwrap_or("default");
            let ns = etp_cfg.namespace.as_deref().unwrap_or("default");
            let client_ctx = match plugin_cfg.payload_format {
                PayloadFormat::ApiGatewayV2 => {
                    String::from_utf8_lossy(&encode_api_gateway_v2_event(input)).into_owned()
                }
                PayloadFormat::JsonEnvelope => {
                    String::from_utf8_lossy(&encode_json_envelope(input)).into_owned()
                }
                PayloadFormat::RawHttp => String::from_utf8_lossy(&input.body).into_owned(),
            };
            let inv_type = match plugin_cfg.invocation_mode {
                InvocationMode::Sync => "RequestResponse",
                InvocationMode::Async => "Event",
            };
            let payload = serde_json::to_vec(&serde_json::json!({
                "FunctionName": fn_name,
                "Namespace": ns,
                "InvocationType": inv_type,
                "ClientContext": client_ctx,
            }))
            .unwrap_or_default();
            ("POST", payload, Some("application/json"))
        } else if etp_cfg.kind == EtpKind::AwsLambda
            && resolve_function_name(plugin_cfg, etp_cfg).is_some()
        {
            let payload = match plugin_cfg.payload_format {
                PayloadFormat::ApiGatewayV2 => encode_api_gateway_v2_event(input),
                PayloadFormat::JsonEnvelope => encode_json_envelope(input),
                PayloadFormat::RawHttp => input.body.to_vec(),
            };
            ("POST", payload, Some("application/json"))
        } else if etp_cfg.kind == EtpKind::OpenWhisk && !etp_cfg.web_action {
            let payload = match plugin_cfg.payload_format {
                PayloadFormat::ApiGatewayV2 => encode_api_gateway_v2_event(input),
                PayloadFormat::JsonEnvelope => encode_json_envelope(input),
                PayloadFormat::RawHttp => {
                    if input.body.is_empty() {
                        b"{}".to_vec()
                    } else {
                        input.body.to_vec()
                    }
                }
            };
            ("POST", payload, Some("application/json"))
        } else {
            match plugin_cfg.payload_format {
                PayloadFormat::RawHttp => (input.method.as_str(), input.body.to_vec(), None),
                PayloadFormat::ApiGatewayV2 => (
                    "POST",
                    encode_api_gateway_v2_event(input),
                    Some("application/json"),
                ),
                PayloadFormat::JsonEnvelope => (
                    "POST",
                    encode_json_envelope(input),
                    Some("application/json"),
                ),
            }
        };

    let host_header = if etp_cfg.kind == EtpKind::Knative {
        etp_cfg
            .service_host
            .as_deref()
            .unwrap_or(&etp_cfg.host_header)
    } else {
        &etp_cfg.host_header
    };

    let mut out_headers: Vec<(String, String)> = Vec::with_capacity(16);

    if forced_content_type.is_none() {
        for (k, v) in &input.headers {
            if is_hop_by_hop_header(k) {
                continue;
            }
            out_headers.push((k.clone(), sanitize_header_value(v)));
        }
    } else if let Some(ct) = forced_content_type {
        out_headers.push(("Content-Type".to_string(), ct.to_string()));
    }

    for (k, v) in &etp_cfg.custom_headers {
        out_headers.push((k.clone(), sanitize_header_value(v)));
    }
    for (k, v) in &plugin_cfg.extra_headers {
        out_headers.push((k.clone(), sanitize_header_value(v)));
    }

    match etp_cfg.kind {
        EtpKind::AwsLambda => {
            let inv_type = match plugin_cfg.invocation_mode {
                InvocationMode::Sync => "RequestResponse",
                InvocationMode::Async => "Event",
            };
            if etp_cfg.access_key_id.is_some() && etp_cfg.secret_access_key.is_some() {
                out_headers.extend(build_aws_sigv4_headers(
                    method,
                    &target_path,
                    &target_query,
                    host_header,
                    &body_bytes,
                    etp_cfg,
                    input.epoch_sec,
                    inv_type,
                ));
            } else {
                out_headers.push(("X-Amz-Invocation-Type".to_string(), inv_type.to_string()));
                if let Some(tok) = etp_cfg.bearer_token.as_deref() {
                    out_headers.push(("Authorization".to_string(), format!("Bearer {tok}")));
                }
            }
        }
        EtpKind::AlibabaFc => {
            if etp_cfg.access_key_id.is_some() && etp_cfg.secret_access_key.is_some() {
                out_headers.extend(build_alibaba_acs3_headers(
                    method,
                    &target_path,
                    &target_query,
                    host_header,
                    &body_bytes,
                    etp_cfg,
                    input.epoch_sec,
                ));
            } else {
                append_generic_auth_headers(&mut out_headers, etp_cfg, &body_bytes);
            }
        }
        EtpKind::TencentScf => {
            if use_tencent_rpc {
                out_headers.extend(build_tencent_tc3_headers(
                    host_header,
                    &body_bytes,
                    etp_cfg,
                    input.epoch_sec,
                ));
            } else {
                append_generic_auth_headers(&mut out_headers, etp_cfg, &body_bytes);
            }
        }
        EtpKind::CloudflareWorkers => {
            if let Some(cid) = etp_cfg.client_id.as_deref() {
                out_headers.push(("CF-Access-Client-Id".to_string(), cid.to_string()));
            }
            if let Some(csec) = etp_cfg.client_secret.as_deref() {
                out_headers.push(("CF-Access-Client-Secret".to_string(), csec.to_string()));
            }
            append_generic_auth_headers(&mut out_headers, etp_cfg, &body_bytes);
        }
        EtpKind::OpenWhisk => {
            if let Some(api_key) = etp_cfg.api_key.as_deref() {
                let b64 = BASE64_STD.encode(api_key.as_bytes());
                out_headers.push(("Authorization".to_string(), format!("Basic {b64}")));
            } else if let Some(tok) = etp_cfg.bearer_token.as_deref() {
                out_headers.push(("Authorization".to_string(), format!("Bearer {tok}")));
            }
        }
        _ => {
            append_generic_auth_headers(&mut out_headers, etp_cfg, &body_bytes);
        }
    }

    let request_target = if target_query.is_empty() {
        target_path
    } else {
        format!("{target_path}?{target_query}")
    };

    let mut req = Vec::with_capacity(512 + body_bytes.len());
    let _ = write!(
        req_string_buf(&mut req),
        "{method} {request_target} HTTP/1.1\r\nHost: {host_header}\r\nConnection: keep-alive\r\nContent-Length: {}\r\n",
        body_bytes.len()
    );
    for (k, v) in out_headers {
        req.extend_from_slice(k.as_bytes());
        req.extend_from_slice(b": ");
        req.extend_from_slice(v.as_bytes());
        req.extend_from_slice(b"\r\n");
    }
    req.extend_from_slice(b"\r\n");
    req.extend_from_slice(&body_bytes);
    req
}

struct VecWriter<'a>(&'a mut Vec<u8>);

impl std::fmt::Write for VecWriter<'_> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.0.extend_from_slice(s.as_bytes());
        Ok(())
    }
}

fn req_string_buf(v: &mut Vec<u8>) -> VecWriter<'_> {
    VecWriter(v)
}

fn append_generic_auth_headers(
    out_headers: &mut Vec<(String, String)>,
    etp_cfg: &FaasEtpConfig,
    body_bytes: &[u8],
) {
    if let Some(tok) = etp_cfg.bearer_token.as_deref() {
        out_headers.push(("Authorization".to_string(), format!("Bearer {tok}")));
    } else if let (Some(user), Some(pass)) =
        (etp_cfg.username.as_deref(), etp_cfg.password.as_deref())
    {
        let b64 = BASE64_STD.encode(format!("{user}:{pass}").as_bytes());
        out_headers.push(("Authorization".to_string(), format!("Basic {b64}")));
    }

    if let Some(api_key) = etp_cfg.api_key.as_deref() {
        let header_name = etp_cfg.api_key_header.as_deref().unwrap_or("X-Api-Key");
        out_headers.push((header_name.to_string(), api_key.to_string()));
    }

    if let Some(secret) = etp_cfg.hmac_secret.as_deref() {
        let sig = hex_lower(&hmac_sha256(secret.as_bytes(), body_bytes));
        let header_name = etp_cfg.hmac_header.as_deref().unwrap_or("X-Signature-256");
        out_headers.push((header_name.to_string(), format!("sha256={sig}")));
    }
}

fn is_stale_keepalive_error(err: &EtpError) -> bool {
    matches!(
        err,
        EtpError::Io(io_err)
            if matches!(
                io_err.kind(),
                ErrorKind::UnexpectedEof
                    | ErrorKind::ConnectionReset
                    | ErrorKind::BrokenPipe
                    | ErrorKind::ConnectionAborted
            )
    )
}

pub async fn invoke_faas(
    pool: &std::sync::Arc<StreamPool>,
    etp_cfg: &FaasEtpConfig,
    plugin_cfg: &ServerlessInvokeConfig,
    input: &FaasInvocationInput,
) -> Result<FaasWireResponse, EtpError> {
    let req_bytes = build_faas_http1_request(plugin_cfg, etp_cfg, input);
    let mut lease = pool.acquire().await?;
    let mut received_any_byte = false;
    match send_and_read_faas_http1(
        &mut lease,
        &req_bytes,
        plugin_cfg.max_response_body_bytes,
        &mut received_any_byte,
    )
    .await
    {
        Ok((wire_resp, keep_alive)) => {
            if !keep_alive {
                lease.recreate_in_background();
            }
            Ok(wire_resp)
        }
        Err(err) if !received_any_byte && is_stale_keepalive_error(&err) => {
            lease.recreate_in_background();
            drop(lease);
            let mut fresh = pool.connect_fresh_stream().await?;
            let mut fresh_rx = false;
            let (wire_resp, _) = send_and_read_faas_http1(
                &mut fresh,
                &req_bytes,
                plugin_cfg.max_response_body_bytes,
                &mut fresh_rx,
            )
            .await?;
            Ok(wire_resp)
        }
        Err(err) => {
            lease.recreate_in_background();
            Err(err)
        }
    }
}

async fn send_and_read_faas_http1(
    stream: &mut EtpStream,
    req_bytes: &[u8],
    max_body_bytes: usize,
    received_any_byte: &mut bool,
) -> Result<(FaasWireResponse, bool), EtpError> {
    stream.write_all(req_bytes).await?;
    stream.flush().await?;

    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            return Err(EtpError::Io(Error::new(
                ErrorKind::UnexpectedEof,
                "FaaS peer closed before HTTP headers",
            )));
        }
        *received_any_byte = true;
        buf.extend_from_slice(&tmp[..n]);
        if buf.len() > MAX_RESPONSE_HEADER_BYTES {
            return Err(EtpError::Io(Error::new(
                ErrorKind::InvalidData,
                "FaaS response headers exceeded 64 KiB",
            )));
        }
    };

    let mut headers_storage = [httparse::EMPTY_HEADER; 64];
    let mut parsed = httparse::Response::new(&mut headers_storage);
    let status = match parsed.parse(&buf[..header_end]) {
        Ok(httparse::Status::Complete(_)) => parsed.code.unwrap_or(502),
        _ => {
            return Err(EtpError::Io(Error::new(
                ErrorKind::InvalidData,
                "Malformed HTTP/1.1 response from FaaS ETP",
            )));
        }
    };

    let mut is_chunked = false;
    let mut content_len: Option<usize> = None;
    let mut conn_close = parsed.version == Some(0);
    let mut resp_headers = Vec::with_capacity(parsed.headers.len());

    for h in parsed.headers.iter() {
        let val = String::from_utf8_lossy(h.value).trim().to_string();
        if h.name.eq_ignore_ascii_case("transfer-encoding")
            && val.to_ascii_lowercase().contains("chunked")
        {
            is_chunked = true;
        } else if h.name.eq_ignore_ascii_case("content-length") {
            content_len = val.parse::<usize>().ok();
        } else if h.name.eq_ignore_ascii_case("connection")
            && val.to_ascii_lowercase().contains("close")
        {
            conn_close = true;
        }
        if !is_hop_by_hop_header(h.name) {
            resp_headers.push((h.name.to_string(), val));
        }
    }

    if status == 204 || status == 304 || (100..200).contains(&status) {
        return Ok((
            FaasWireResponse {
                status,
                headers: resp_headers,
                body: Vec::new(),
            },
            !conn_close,
        ));
    }

    if is_chunked {
        loop {
            if let Some(decoded) = try_decode_chunked(&buf[header_end..], max_body_bytes)? {
                return Ok((
                    FaasWireResponse {
                        status,
                        headers: resp_headers,
                        body: decoded,
                    },
                    !conn_close,
                ));
            }
            let n = stream.read(&mut tmp).await?;
            if n == 0 {
                return Err(EtpError::Io(Error::new(
                    ErrorKind::UnexpectedEof,
                    "FaaS chunked response truncated",
                )));
            }
            buf.extend_from_slice(&tmp[..n]);
            if buf.len() > MAX_RESPONSE_HEADER_BYTES + max_body_bytes + 4096 {
                return Err(EtpError::Io(Error::new(
                    ErrorKind::InvalidData,
                    "FaaS chunked response exceeded max_response_body_bytes",
                )));
            }
        }
    }

    if let Some(len) = content_len {
        if len > max_body_bytes {
            return Err(EtpError::Io(Error::new(
                ErrorKind::InvalidData,
                "FaaS Content-Length exceeded max_response_body_bytes",
            )));
        }
        let target_total = header_end + len;
        while buf.len() < target_total {
            let n = stream.read(&mut tmp).await?;
            if n == 0 {
                return Err(EtpError::Io(Error::new(
                    ErrorKind::UnexpectedEof,
                    "FaaS response body truncated",
                )));
            }
            buf.extend_from_slice(&tmp[..n]);
        }
        return Ok((
            FaasWireResponse {
                status,
                headers: resp_headers,
                body: buf[header_end..target_total].to_vec(),
            },
            !conn_close,
        ));
    }

    loop {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.len() - header_end > max_body_bytes {
            return Err(EtpError::Io(Error::new(
                ErrorKind::InvalidData,
                "FaaS EOF-framed response exceeded max_response_body_bytes",
            )));
        }
    }

    Ok((
        FaasWireResponse {
            status,
            headers: resp_headers,
            body: buf[header_end..].to_vec(),
        },
        false,
    ))
}

fn try_decode_chunked(data: &[u8], max_body_bytes: usize) -> Result<Option<Vec<u8>>, EtpError> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    loop {
        let Some(crlf) = data[pos..].windows(2).position(|w| w == b"\r\n") else {
            return Ok(None);
        };
        let line = std::str::from_utf8(&data[pos..pos + crlf]).map_err(|_| {
            EtpError::Io(Error::new(
                ErrorKind::InvalidData,
                "Invalid chunk size UTF-8",
            ))
        })?;
        let hex_part = line.split(';').next().unwrap_or("").trim();
        let chunk_len = usize::from_str_radix(hex_part, 16).map_err(|_| {
            EtpError::Io(Error::new(ErrorKind::InvalidData, "Invalid chunk size hex"))
        })?;
        pos += crlf + 2;
        if chunk_len == 0 {
            if data.len() < pos + 2 {
                return Ok(None);
            }
            return Ok(Some(out));
        }
        if out.len().saturating_add(chunk_len) > max_body_bytes {
            return Err(EtpError::Io(Error::new(
                ErrorKind::InvalidData,
                "Decoded chunked body exceeded max_response_body_bytes",
            )));
        }
        if data.len() < pos + chunk_len + 2 {
            return Ok(None);
        }
        out.extend_from_slice(&data[pos..pos + chunk_len]);
        pos += chunk_len + 2;
    }
}

pub fn decode_faas_response(
    plugin_cfg: &ServerlessInvokeConfig,
    etp_cfg: &FaasEtpConfig,
    wire: FaasWireResponse,
) -> L7Response {
    if etp_cfg.kind == EtpKind::AwsLambda {
        let has_fn_err_header = wire
            .headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("x-amz-function-error"));
        let has_lambda_err_envelope = serde_json::from_slice::<serde_json::Value>(&wire.body)
            .ok()
            .and_then(|v| v.as_object().cloned())
            .is_some_and(|obj| {
                obj.contains_key("errorMessage")
                    && obj.contains_key("errorType")
                    && !obj.contains_key("statusCode")
            });
        if has_fn_err_header || has_lambda_err_envelope {
            return L7Response::from_bytes(StatusCode::BAD_GATEWAY, wire.body).with_header(
                http::header::CONTENT_TYPE,
                HeaderValue::from_static("application/json"),
            );
        }
    }

    if plugin_cfg.payload_format == PayloadFormat::ApiGatewayV2
        && (200..300).contains(&wire.status)
        && let Ok(val) = serde_json::from_slice::<serde_json::Value>(&wire.body)
        && let Some(obj) = val.as_object()
        && let Some(code_u64) = obj.get("statusCode").and_then(|v| v.as_u64())
    {
        let status = u16::try_from(code_u64)
            .ok()
            .and_then(|c| StatusCode::from_u16(c).ok())
            .unwrap_or(StatusCode::OK);

        let is_b64 = obj
            .get("isBase64Encoded")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let body_bytes = match obj.get("body") {
            Some(serde_json::Value::String(s)) => {
                if is_b64 {
                    BASE64_STD
                        .decode(s.as_bytes())
                        .unwrap_or_else(|_| s.as_bytes().to_vec())
                } else {
                    s.as_bytes().to_vec()
                }
            }
            Some(other) if !other.is_null() => serde_json::to_vec(other).unwrap_or_default(),
            _ => Vec::new(),
        };

        let mut resp = L7Response::from_bytes(status, body_bytes);
        if let Some(hdrs) = obj.get("headers").and_then(|v| v.as_object()) {
            for (k, v) in hdrs {
                if is_hop_by_hop_header(k) {
                    continue;
                }
                if let Some(vs) = v.as_str()
                    && let (Ok(hn), Ok(hv)) = (
                        HeaderName::from_bytes(k.as_bytes()),
                        HeaderValue::from_str(vs),
                    )
                {
                    resp.headers.insert(hn, hv);
                }
            }
        }
        if let Some(cookies) = obj.get("cookies").and_then(|v| v.as_array()) {
            for c in cookies {
                if let Some(cs) = c.as_str()
                    && let Ok(hv) = HeaderValue::from_str(cs)
                {
                    resp.headers.append(http::header::SET_COOKIE, hv);
                }
            }
        }
        return resp;
    }

    let status = StatusCode::from_u16(wire.status).unwrap_or(StatusCode::BAD_GATEWAY);
    let mut resp = L7Response::from_bytes(status, wire.body);
    for (k, v) in wire.headers {
        if is_hop_by_hop_header(&k) {
            continue;
        }
        if let (Ok(hn), Ok(hv)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(&v),
        ) {
            resp.headers.insert(hn, hv);
        }
    }
    resp
}
