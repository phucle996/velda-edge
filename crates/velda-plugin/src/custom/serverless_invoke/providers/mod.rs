use std::io::{Error, ErrorKind};
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use bytes::Bytes;
use http::StatusCode;
use http::header::{HeaderName, HeaderValue};
use ring::digest::{SHA256, digest};
use ring::hmac;
use velda_core::L7Response;
use velda_etp::connect::EtpStream;
use velda_etp::{EtpBackend, EtpError, StreamPool};

use crate::custom::serverless_invoke::config::{PayloadFormat, ServerlessInvokeConfig};
use crate::wire_baked::format_hex64;

pub mod alibaba_fc;
pub mod aws_lambda;
pub mod azure_functions;
pub mod cloudflare_workers;
pub mod deno_deploy;
pub mod fastly_compute;
pub mod gcp_cloud_functions;
pub mod gcp_cloud_run;
pub mod http_faas;
pub mod knative;
pub mod netlify_functions;
pub mod openfaas;
pub mod openwhisk;
pub mod supabase_edge;
pub mod tencent_scf;
pub mod vercel_functions;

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

pub(crate) struct BakedHmac {
    pub key: hmac::Key,
    pub header_prefix: Box<[u8]>,
}

pub(crate) enum BakedPath {
    Fixed(Box<[u8]>),
    BasePrefix(Box<str>),
}

pub(crate) struct HttpTargetSpec<'a> {
    pub host_header: &'a str,
    pub base_path: &'a str,
    pub default_function: Option<&'a str>,
    pub custom_headers: &'a [(String, String)],
    pub bearer_token: Option<&'a str>,
    pub username: Option<&'a str>,
    pub password: Option<&'a str>,
    pub api_key: Option<&'a str>,
    pub api_key_header: &'a str,
    pub hmac_secret: Option<&'a str>,
    pub hmac_header: &'a str,
}

pub(crate) struct StandardHttpBaked {
    pub payload_format: PayloadFormat,
    pub path: BakedPath,
    pub static_headers: Box<[u8]>,
    pub hmac: Option<BakedHmac>,
}

impl StandardHttpBaked {
    pub fn bake(
        plugin_cfg: &ServerlessInvokeConfig,
        target: &HttpTargetSpec<'_>,
        extra_static: &[(&str, &str)],
    ) -> Self {
        let path =
            resolve_standard_baked_path(plugin_cfg, target.base_path, target.default_function);
        let forced_json = plugin_cfg.payload_format != PayloadFormat::RawHttp;
        let static_headers = bake_static_headers_wire(
            target.host_header,
            if forced_json {
                Some("application/json")
            } else {
                None
            },
            target.custom_headers,
            plugin_cfg,
            extra_static,
            Some(target),
        );
        let hmac = bake_generic_hmac(target.hmac_secret, target.hmac_header);
        Self {
            payload_format: plugin_cfg.payload_format,
            path,
            static_headers,
            hmac,
        }
    }

    pub fn build_request(&self, input: &FaasInvocationInput) -> Vec<u8> {
        let (method, body, pass_req_headers): (&str, Vec<u8>, bool) = match self.payload_format {
            PayloadFormat::RawHttp => (input.method.as_str(), input.body.to_vec(), true),
            PayloadFormat::ApiGatewayV2 => ("POST", encode_api_gateway_v2_event(input), false),
            PayloadFormat::JsonEnvelope => ("POST", encode_json_envelope(input), false),
        };

        let mut req = Vec::with_capacity(self.static_headers.len() + 256 + body.len());
        req.extend_from_slice(method.as_bytes());
        req.push(b' ');
        match &self.path {
            BakedPath::Fixed(fixed) => req.extend_from_slice(fixed),
            BakedPath::BasePrefix(base) => {
                let joined = join_base_and_suffix(base, &input.path);
                req.extend_from_slice(joined.as_bytes());
            }
        }
        if !input.query.is_empty() {
            req.push(b'?');
            req.extend_from_slice(input.query.as_bytes());
        }
        req.extend_from_slice(b" HTTP/1.1\r\n");
        req.extend_from_slice(&self.static_headers);
        append_content_length(&mut req, body.len());
        if pass_req_headers {
            append_forwarded_request_headers(&mut req, &input.headers);
        }
        if let Some(ref hmac) = self.hmac {
            append_hmac_header(&mut req, hmac, &body);
        }
        req.extend_from_slice(b"\r\n");
        req.extend_from_slice(&body);
        req
    }
}

pub enum BakedProvider {
    AwsLambda(aws_lambda::AwsLambdaProvider),
    GcpCloudFunctions(gcp_cloud_functions::GcpCloudFunctionsProvider),
    GcpCloudRun(gcp_cloud_run::GcpCloudRunProvider),
    AzureFunctions(azure_functions::AzureFunctionsProvider),
    CloudflareWorkers(cloudflare_workers::CloudflareWorkersProvider),
    VercelFunctions(vercel_functions::VercelFunctionsProvider),
    SupabaseEdge(supabase_edge::SupabaseEdgeProvider),
    DenoDeploy(deno_deploy::DenoDeployProvider),
    FastlyCompute(fastly_compute::FastlyComputeProvider),
    NetlifyFunctions(netlify_functions::NetlifyFunctionsProvider),
    OpenWhisk(openwhisk::OpenWhiskProvider),
    OpenFaaS(openfaas::OpenFaaSProvider),
    Knative(knative::KnativeProvider),
    AlibabaFc(alibaba_fc::AlibabaFcProvider),
    TencentScf(tencent_scf::TencentScfProvider),
    HttpFaas(http_faas::HttpFaasProvider),
}

impl BakedProvider {
    pub fn bake_from_backend(
        plugin_cfg: &ServerlessInvokeConfig,
        backend: &EtpBackend,
    ) -> Option<(Self, Arc<StreamPool>)> {
        match backend {
            EtpBackend::AwsLambda(etp) => Some((
                Self::AwsLambda(aws_lambda::AwsLambdaProvider::bake(plugin_cfg, &etp.config)),
                Arc::clone(&etp.pool),
            )),
            EtpBackend::GcpCloudFunctions(etp) => Some((
                Self::GcpCloudFunctions(gcp_cloud_functions::GcpCloudFunctionsProvider::bake(
                    plugin_cfg,
                    &etp.config,
                )),
                Arc::clone(&etp.pool),
            )),
            EtpBackend::GcpCloudRun(etp) => Some((
                Self::GcpCloudRun(gcp_cloud_run::GcpCloudRunProvider::bake(
                    plugin_cfg,
                    &etp.config,
                )),
                Arc::clone(&etp.pool),
            )),
            EtpBackend::AzureFunctions(etp) => Some((
                Self::AzureFunctions(azure_functions::AzureFunctionsProvider::bake(
                    plugin_cfg,
                    &etp.config,
                )),
                Arc::clone(&etp.pool),
            )),
            EtpBackend::CloudflareWorkers(etp) => Some((
                Self::CloudflareWorkers(cloudflare_workers::CloudflareWorkersProvider::bake(
                    plugin_cfg,
                    &etp.config,
                )),
                Arc::clone(&etp.pool),
            )),
            EtpBackend::VercelFunctions(etp) => Some((
                Self::VercelFunctions(vercel_functions::VercelFunctionsProvider::bake(
                    plugin_cfg,
                    &etp.config,
                )),
                Arc::clone(&etp.pool),
            )),
            EtpBackend::SupabaseEdge(etp) => Some((
                Self::SupabaseEdge(supabase_edge::SupabaseEdgeProvider::bake(
                    plugin_cfg,
                    &etp.config,
                )),
                Arc::clone(&etp.pool),
            )),
            EtpBackend::DenoDeploy(etp) => Some((
                Self::DenoDeploy(deno_deploy::DenoDeployProvider::bake(
                    plugin_cfg,
                    &etp.config,
                )),
                Arc::clone(&etp.pool),
            )),
            EtpBackend::FastlyCompute(etp) => Some((
                Self::FastlyCompute(fastly_compute::FastlyComputeProvider::bake(
                    plugin_cfg,
                    &etp.config,
                )),
                Arc::clone(&etp.pool),
            )),
            EtpBackend::NetlifyFunctions(etp) => Some((
                Self::NetlifyFunctions(netlify_functions::NetlifyFunctionsProvider::bake(
                    plugin_cfg,
                    &etp.config,
                )),
                Arc::clone(&etp.pool),
            )),
            EtpBackend::OpenWhisk(etp) => Some((
                Self::OpenWhisk(openwhisk::OpenWhiskProvider::bake(plugin_cfg, &etp.config)),
                Arc::clone(&etp.pool),
            )),
            EtpBackend::OpenFaaS(etp) => Some((
                Self::OpenFaaS(openfaas::OpenFaaSProvider::bake(plugin_cfg, &etp.config)),
                Arc::clone(&etp.pool),
            )),
            EtpBackend::Knative(etp) => Some((
                Self::Knative(knative::KnativeProvider::bake(plugin_cfg, &etp.config)),
                Arc::clone(&etp.pool),
            )),
            EtpBackend::AlibabaFc(etp) => Some((
                Self::AlibabaFc(alibaba_fc::AlibabaFcProvider::bake(plugin_cfg, &etp.config)),
                Arc::clone(&etp.pool),
            )),
            EtpBackend::TencentScf(etp) => Some((
                Self::TencentScf(tencent_scf::TencentScfProvider::bake(
                    plugin_cfg,
                    &etp.config,
                )),
                Arc::clone(&etp.pool),
            )),
            EtpBackend::HttpFaas(etp) => Some((
                Self::HttpFaas(http_faas::HttpFaasProvider::bake(plugin_cfg, &etp.config)),
                Arc::clone(&etp.pool),
            )),
            _ => None,
        }
    }

    #[inline]
    pub fn build_http1_request(&self, input: &FaasInvocationInput) -> Vec<u8> {
        match self {
            Self::AwsLambda(p) => p.build_request(input),
            Self::GcpCloudFunctions(p) => p.build_request(input),
            Self::GcpCloudRun(p) => p.build_request(input),
            Self::AzureFunctions(p) => p.build_request(input),
            Self::CloudflareWorkers(p) => p.build_request(input),
            Self::VercelFunctions(p) => p.build_request(input),
            Self::SupabaseEdge(p) => p.build_request(input),
            Self::DenoDeploy(p) => p.build_request(input),
            Self::FastlyCompute(p) => p.build_request(input),
            Self::NetlifyFunctions(p) => p.build_request(input),
            Self::OpenWhisk(p) => p.build_request(input),
            Self::OpenFaaS(p) => p.build_request(input),
            Self::Knative(p) => p.build_request(input),
            Self::AlibabaFc(p) => p.build_request(input),
            Self::TencentScf(p) => p.build_request(input),
            Self::HttpFaas(p) => p.build_request(input),
        }
    }

    #[inline]
    pub fn is_aws_lambda(&self) -> bool {
        matches!(self, Self::AwsLambda(_))
    }
}

pub(crate) fn resolve_function_name<'a>(
    plugin_cfg: &'a ServerlessInvokeConfig,
    default_function: Option<&'a str>,
) -> Option<&'a str> {
    plugin_cfg
        .function_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| default_function.map(str::trim).filter(|s| !s.is_empty()))
}

pub(crate) fn resolve_path_override(plugin_cfg: &ServerlessInvokeConfig) -> Option<&str> {
    plugin_cfg
        .path_override
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub(crate) fn resolve_standard_baked_path(
    plugin_cfg: &ServerlessInvokeConfig,
    base_path: &str,
    default_function: Option<&str>,
) -> BakedPath {
    if let Some(ov) = resolve_path_override(plugin_cfg) {
        return BakedPath::Fixed(ov.as_bytes().to_vec().into_boxed_slice());
    }
    if let Some(fn_seg) = resolve_function_name(plugin_cfg, default_function) {
        let joined = join_base_and_suffix(base_path, fn_seg);
        return BakedPath::Fixed(joined.into_bytes().into_boxed_slice());
    }
    BakedPath::BasePrefix(base_path.into())
}

pub(crate) fn join_base_and_suffix(base: &str, suffix: &str) -> String {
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

pub(crate) fn bake_static_headers_wire(
    host_header: &str,
    forced_content_type: Option<&str>,
    etp_custom_headers: &[(String, String)],
    plugin_cfg: &ServerlessInvokeConfig,
    provider_headers: &[(&str, &str)],
    generic_auth: Option<&HttpTargetSpec<'_>>,
) -> Box<[u8]> {
    let mut out = Vec::with_capacity(256);
    append_wire_header(&mut out, "Host", host_header);
    out.extend_from_slice(b"Connection: keep-alive\r\n");
    if let Some(ct) = forced_content_type {
        append_wire_header(&mut out, "Content-Type", ct);
    }
    for (k, v) in etp_custom_headers {
        append_wire_header_sanitized(&mut out, k, v);
    }
    for (k, v) in &plugin_cfg.extra_headers {
        append_wire_header_sanitized(&mut out, k, v);
    }
    for &(k, v) in provider_headers {
        append_wire_header_sanitized(&mut out, k, v);
    }
    if let Some(auth) = generic_auth {
        if let Some(tok) = auth.bearer_token {
            out.extend_from_slice(b"Authorization: Bearer ");
            out.extend_from_slice(tok.as_bytes());
            out.extend_from_slice(b"\r\n");
        } else if let (Some(user), Some(pass)) = (auth.username, auth.password) {
            let b64 = BASE64_STD.encode(format!("{user}:{pass}").as_bytes());
            out.extend_from_slice(b"Authorization: Basic ");
            out.extend_from_slice(b64.as_bytes());
            out.extend_from_slice(b"\r\n");
        }
        if let Some(api_key) = auth.api_key {
            append_wire_header(&mut out, auth.api_key_header, api_key);
        }
    }
    out.into_boxed_slice()
}

pub(crate) fn bake_generic_hmac(hmac_secret: Option<&str>, hmac_header: &str) -> Option<BakedHmac> {
    let secret = hmac_secret?;
    let mut prefix = Vec::with_capacity(hmac_header.len() + 9);
    prefix.extend_from_slice(hmac_header.as_bytes());
    prefix.extend_from_slice(b": sha256=");
    Some(BakedHmac {
        key: hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes()),
        header_prefix: prefix.into_boxed_slice(),
    })
}

#[inline]
pub(crate) fn append_wire_header(out: &mut Vec<u8>, k: &str, v: &str) {
    out.extend_from_slice(k.as_bytes());
    out.extend_from_slice(b": ");
    out.extend_from_slice(v.as_bytes());
    out.extend_from_slice(b"\r\n");
}

#[inline]
pub(crate) fn append_wire_header_sanitized(out: &mut Vec<u8>, k: &str, v: &str) {
    out.extend_from_slice(k.as_bytes());
    out.extend_from_slice(b": ");
    for &b in v.as_bytes() {
        out.push(if b == b'\r' || b == b'\n' { b' ' } else { b });
    }
    out.extend_from_slice(b"\r\n");
}

#[inline]
pub(crate) fn append_content_length(out: &mut Vec<u8>, len: usize) {
    out.extend_from_slice(b"Content-Length: ");
    let mut buf = itoa::Buffer::new();
    out.extend_from_slice(buf.format(len).as_bytes());
    out.extend_from_slice(b"\r\n");
}

#[inline]
pub(crate) fn append_forwarded_request_headers(out: &mut Vec<u8>, headers: &[(String, String)]) {
    for (k, v) in headers {
        if is_hop_by_hop_header(k) {
            continue;
        }
        append_wire_header_sanitized(out, k, v);
    }
}

#[inline]
pub(crate) fn append_hmac_header(out: &mut Vec<u8>, baked: &BakedHmac, body: &[u8]) {
    let tag = hmac::sign(&baked.key, body);
    let mut arr = [0u8; 32];
    arr.copy_from_slice(tag.as_ref());
    let mut hex = [0u8; 64];
    format_hex64(&arr, &mut hex);
    out.extend_from_slice(&baked.header_prefix);
    out.extend_from_slice(&hex);
    out.extend_from_slice(b"\r\n");
}

#[inline]
pub(crate) fn sha256_hex_buf(bytes: &[u8]) -> [u8; 64] {
    let d = digest(&SHA256, bytes);
    let mut arr = [0u8; 32];
    arr.copy_from_slice(d.as_ref());
    let mut hex = [0u8; 64];
    format_hex64(&arr, &mut hex);
    hex
}

#[inline]
pub(crate) fn hmac_sha256_raw(key: &[u8], data: &[u8]) -> [u8; 32] {
    let k = hmac::Key::new(hmac::HMAC_SHA256, key);
    let tag = hmac::sign(&k, data);
    let mut arr = [0u8; 32];
    arr.copy_from_slice(tag.as_ref());
    arr
}

#[inline]
pub(crate) fn hmac_sha256_with_key(key: &hmac::Key, data: &[u8]) -> [u8; 32] {
    let tag = hmac::sign(key, data);
    let mut arr = [0u8; 32];
    arr.copy_from_slice(tag.as_ref());
    arr
}

pub(crate) fn encode_api_gateway_v2_event(input: &FaasInvocationInput) -> Vec<u8> {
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

pub(crate) fn encode_json_envelope(input: &FaasInvocationInput) -> Vec<u8> {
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

#[inline]
pub(crate) fn is_hop_by_hop_header(name: &str) -> bool {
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

pub async fn invoke_baked(
    pool: &std::sync::Arc<StreamPool>,
    provider: &BakedProvider,
    max_response_body_bytes: usize,
    input: &FaasInvocationInput,
) -> Result<FaasWireResponse, EtpError> {
    let req_bytes = provider.build_http1_request(input);
    let mut lease = pool.acquire().await?;
    let mut received_any_byte = false;
    match send_and_read_faas_http1(
        &mut lease,
        &req_bytes,
        max_response_body_bytes,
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
                max_response_body_bytes,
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
    provider: &BakedProvider,
    wire: FaasWireResponse,
) -> L7Response {
    if provider.is_aws_lambda() {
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

pub(crate) fn write_hex32(bytes: &[u8; 32], out: &mut [u8; 64]) {
    format_hex64(bytes, out);
}
