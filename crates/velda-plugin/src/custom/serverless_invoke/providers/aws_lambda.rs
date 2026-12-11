use ring::hmac;
use velda_etp::aws_lambda::AwsLambdaEtpConfig;

use crate::custom::serverless_invoke::config::{
    InvocationMode, PayloadFormat, ServerlessInvokeConfig,
};
use crate::custom::serverless_invoke::providers::{
    BakedPath, FaasInvocationInput, append_content_length, append_forwarded_request_headers,
    bake_static_headers_wire, encode_api_gateway_v2_event, encode_json_envelope, hmac_sha256_raw,
    hmac_sha256_with_key, join_base_and_suffix, resolve_function_name, resolve_path_override,
    sha256_hex_buf, write_hex32,
};
use crate::wire_baked::format_amz_timestamps_bytes;

struct BakedAwsSigV4 {
    secret_key: hmac::Key,
    access_key: Box<[u8]>,
    region: Box<[u8]>,
    host_header: Box<[u8]>,
    scope_suffix: Box<[u8]>,
    signed_headers: &'static [u8],
    invocation_type: &'static [u8],
    session_token: Option<Box<[u8]>>,
}

pub struct AwsLambdaProvider {
    payload_format: PayloadFormat,
    force_post_json: bool,
    path: BakedPath,
    fixed_query: Option<Box<[u8]>>,
    static_headers: Box<[u8]>,
    sigv4: Option<BakedAwsSigV4>,
}

impl AwsLambdaProvider {
    pub fn bake(plugin_cfg: &ServerlessInvokeConfig, etp_cfg: &AwsLambdaEtpConfig) -> Self {
        let fn_name = resolve_function_name(plugin_cfg, etp_cfg.default_function.as_deref());
        let force_post_json = fn_name.is_some();

        let (path, fixed_query) = if let Some(ov) = resolve_path_override(plugin_cfg) {
            (
                BakedPath::Fixed(ov.as_bytes().to_vec().into_boxed_slice()),
                None,
            )
        } else if let Some(fn_id) = fn_name {
            let p = format!("/2015-03-31/functions/{fn_id}/invocations");
            let qualifier = plugin_cfg
                .qualifier
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or(etp_cfg.qualifier.as_deref());
            let q = qualifier
                .map(|qv| format!("Qualifier={qv}").into_bytes().into_boxed_slice())
                .unwrap_or_else(|| Box::new([]));
            (BakedPath::Fixed(p.into_bytes().into_boxed_slice()), Some(q))
        } else {
            (
                BakedPath::BasePrefix(etp_cfg.base_path.clone().into_boxed_str()),
                None,
            )
        };

        let inv_type_str = match plugin_cfg.invocation_mode {
            InvocationMode::Sync => "RequestResponse",
            InvocationMode::Async => "Event",
        };
        let has_sigv4 = etp_cfg.access_key_id.is_some() && etp_cfg.secret_access_key.is_some();

        let forced_ct = if force_post_json || plugin_cfg.payload_format != PayloadFormat::RawHttp {
            Some("application/json")
        } else {
            None
        };

        let mut extra_static: Vec<(&str, &str)> = Vec::with_capacity(3);
        extra_static.push(("X-Amz-Invocation-Type", inv_type_str));
        if has_sigv4 && let Some(tok) = etp_cfg.session_token.as_deref() {
            extra_static.push(("X-Amz-Security-Token", tok));
        }
        let bearer_hdr: Option<String> = if !has_sigv4 {
            etp_cfg
                .bearer_token
                .as_deref()
                .map(|t| format!("Bearer {t}"))
        } else {
            None
        };
        if let Some(ref b) = bearer_hdr {
            extra_static.push(("Authorization", b.as_str()));
        }

        let static_headers = bake_static_headers_wire(
            &etp_cfg.host_header,
            forced_ct,
            &etp_cfg.custom_headers,
            plugin_cfg,
            &extra_static,
            None,
        );

        let sigv4 = if has_sigv4 {
            let region = etp_cfg.region.as_str();
            let access_key = etp_cfg.access_key_id.as_deref().unwrap_or("");
            let secret_key = etp_cfg.secret_access_key.as_deref().unwrap_or("");
            let mut prefixed = Vec::with_capacity(4 + secret_key.len());
            prefixed.extend_from_slice(b"AWS4");
            prefixed.extend_from_slice(secret_key.as_bytes());
            let signed_headers: &'static [u8] = if etp_cfg.session_token.is_some() {
                b"host;x-amz-content-sha256;x-amz-date;x-amz-invocation-type;x-amz-security-token"
            } else {
                b"host;x-amz-content-sha256;x-amz-date;x-amz-invocation-type"
            };
            Some(BakedAwsSigV4 {
                secret_key: hmac::Key::new(hmac::HMAC_SHA256, &prefixed),
                access_key: access_key.as_bytes().to_vec().into_boxed_slice(),
                region: region.as_bytes().to_vec().into_boxed_slice(),
                host_header: etp_cfg.host_header.as_bytes().to_vec().into_boxed_slice(),
                scope_suffix: format!("/{region}/lambda/aws4_request")
                    .into_bytes()
                    .into_boxed_slice(),
                signed_headers,
                invocation_type: inv_type_str.as_bytes(),
                session_token: etp_cfg
                    .session_token
                    .as_deref()
                    .map(|t| t.as_bytes().to_vec().into_boxed_slice()),
            })
        } else {
            None
        };

        Self {
            payload_format: plugin_cfg.payload_format,
            force_post_json,
            path,
            fixed_query,
            static_headers,
            sigv4,
        }
    }

    pub fn build_request(&self, input: &FaasInvocationInput) -> Vec<u8> {
        let (method, body, pass_req_headers): (&str, Vec<u8>, bool) = if self.force_post_json {
            let payload = match self.payload_format {
                PayloadFormat::ApiGatewayV2 => encode_api_gateway_v2_event(input),
                PayloadFormat::JsonEnvelope => encode_json_envelope(input),
                PayloadFormat::RawHttp => input.body.to_vec(),
            };
            ("POST", payload, false)
        } else {
            match self.payload_format {
                PayloadFormat::RawHttp => (input.method.as_str(), input.body.to_vec(), true),
                PayloadFormat::ApiGatewayV2 => ("POST", encode_api_gateway_v2_event(input), false),
                PayloadFormat::JsonEnvelope => ("POST", encode_json_envelope(input), false),
            }
        };

        let dyn_path: String;
        let uri_path: &[u8] = match &self.path {
            BakedPath::Fixed(p) => p,
            BakedPath::BasePrefix(base) => {
                dyn_path = join_base_and_suffix(base, &input.path);
                dyn_path.as_bytes()
            }
        };
        let query: &[u8] = match &self.fixed_query {
            Some(q) => q,
            None => input.query.as_bytes(),
        };

        let mut req = Vec::with_capacity(self.static_headers.len() + 384 + body.len());
        req.extend_from_slice(method.as_bytes());
        req.push(b' ');
        req.extend_from_slice(uri_path);
        if !query.is_empty() {
            req.push(b'?');
            req.extend_from_slice(query);
        }
        req.extend_from_slice(b" HTTP/1.1\r\n");
        req.extend_from_slice(&self.static_headers);
        append_content_length(&mut req, body.len());
        if pass_req_headers {
            append_forwarded_request_headers(&mut req, &input.headers);
        }
        if let Some(ref sig) = self.sigv4 {
            append_sigv4_headers(
                &mut req,
                sig,
                method.as_bytes(),
                uri_path,
                query,
                &body,
                input.epoch_sec,
            );
        }
        req.extend_from_slice(b"\r\n");
        req.extend_from_slice(&body);
        req
    }
}

fn append_sigv4_headers(
    out: &mut Vec<u8>,
    sig: &BakedAwsSigV4,
    method: &[u8],
    uri_path: &[u8],
    canonical_query: &[u8],
    payload: &[u8],
    epoch_sec: u64,
) {
    let (date_short, amz_date) = format_amz_timestamps_bytes(epoch_sec);
    let payload_hash = sha256_hex_buf(payload);

    let mut canonical = Vec::with_capacity(256 + uri_path.len() + canonical_query.len());
    canonical.extend_from_slice(method);
    canonical.push(b'\n');
    canonical.extend_from_slice(uri_path);
    canonical.push(b'\n');
    canonical.extend_from_slice(canonical_query);
    canonical.extend_from_slice(b"\nhost:");
    canonical.extend_from_slice(&sig.host_header);
    canonical.extend_from_slice(b"\nx-amz-content-sha256:");
    canonical.extend_from_slice(&payload_hash);
    canonical.extend_from_slice(b"\nx-amz-date:");
    canonical.extend_from_slice(&amz_date);
    canonical.extend_from_slice(b"\nx-amz-invocation-type:");
    canonical.extend_from_slice(sig.invocation_type);
    if let Some(ref tok) = sig.session_token {
        canonical.extend_from_slice(b"\nx-amz-security-token:");
        canonical.extend_from_slice(tok);
    }
    canonical.extend_from_slice(b"\n\n");
    canonical.extend_from_slice(sig.signed_headers);
    canonical.push(b'\n');
    canonical.extend_from_slice(&payload_hash);

    let canonical_hash = sha256_hex_buf(&canonical);

    let mut sts = Vec::with_capacity(128 + sig.scope_suffix.len());
    sts.extend_from_slice(b"AWS4-HMAC-SHA256\n");
    sts.extend_from_slice(&amz_date);
    sts.push(b'\n');
    sts.extend_from_slice(&date_short);
    sts.extend_from_slice(&sig.scope_suffix);
    sts.push(b'\n');
    sts.extend_from_slice(&canonical_hash);

    let k_date = hmac_sha256_with_key(&sig.secret_key, &date_short);
    let k_region = hmac_sha256_raw(&k_date, &sig.region);
    let k_service = hmac_sha256_raw(&k_region, b"lambda");
    let k_sign = hmac_sha256_raw(&k_service, b"aws4_request");
    let raw_sig = hmac_sha256_raw(&k_sign, &sts);
    let mut sig_hex = [0u8; 64];
    write_hex32(&raw_sig, &mut sig_hex);

    out.extend_from_slice(b"X-Amz-Date: ");
    out.extend_from_slice(&amz_date);
    out.extend_from_slice(b"\r\nX-Amz-Content-Sha256: ");
    out.extend_from_slice(&payload_hash);
    out.extend_from_slice(b"\r\nAuthorization: AWS4-HMAC-SHA256 Credential=");
    out.extend_from_slice(&sig.access_key);
    out.push(b'/');
    out.extend_from_slice(&date_short);
    out.extend_from_slice(&sig.scope_suffix);
    out.extend_from_slice(b", SignedHeaders=");
    out.extend_from_slice(sig.signed_headers);
    out.extend_from_slice(b", Signature=");
    out.extend_from_slice(&sig_hex);
    out.extend_from_slice(b"\r\n");
}
