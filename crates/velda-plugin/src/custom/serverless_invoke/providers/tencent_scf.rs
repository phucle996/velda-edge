use ring::hmac;
use velda_etp::tencent_scf::TencentScfEtpConfig;

use crate::custom::serverless_invoke::config::{
    InvocationMode, PayloadFormat, ServerlessInvokeConfig,
};
use crate::custom::serverless_invoke::providers::{
    FaasInvocationInput, HttpTargetSpec, StandardHttpBaked, append_content_length,
    bake_static_headers_wire, encode_api_gateway_v2_event, encode_json_envelope, hmac_sha256_raw,
    hmac_sha256_with_key, resolve_function_name, sha256_hex_buf, write_hex32,
};
use crate::wire_baked::format_amz_timestamps_bytes;

struct BakedTencentRpc {
    payload_format: PayloadFormat,
    fn_name: Box<str>,
    namespace: Box<str>,
    invocation_type: &'static str,
    static_prefix: Box<[u8]>,
    canonical_prefix: Box<[u8]>,
    secret_key: hmac::Key,
    secret_id: Box<[u8]>,
}

enum TencentScfMode {
    Rpc(BakedTencentRpc),
    Http(StandardHttpBaked),
}

pub struct TencentScfProvider {
    mode: TencentScfMode,
}

impl TencentScfProvider {
    pub fn bake(plugin_cfg: &ServerlessInvokeConfig, etp_cfg: &TencentScfEtpConfig) -> Self {
        let use_rpc = etp_cfg.access_key_id.is_some() && etp_cfg.secret_access_key.is_some();
        if !use_rpc {
            let target = HttpTargetSpec {
                host_header: &etp_cfg.host_header,
                base_path: &etp_cfg.base_path,
                default_function: etp_cfg.default_function.as_deref(),
                custom_headers: &etp_cfg.custom_headers,
                bearer_token: etp_cfg.bearer_token.as_deref(),
                username: None,
                password: None,
                api_key: etp_cfg.api_key.as_deref(),
                api_key_header: "X-Api-Key",
                hmac_secret: None,
                hmac_header: "",
            };
            return Self {
                mode: TencentScfMode::Http(StandardHttpBaked::bake(plugin_cfg, &target, &[])),
            };
        }
        let region = etp_cfg.region.as_str();
        let secret_id = etp_cfg.access_key_id.as_deref().unwrap_or("");
        let secret_key = etp_cfg.secret_access_key.as_deref().unwrap_or("");
        let fn_name = resolve_function_name(plugin_cfg, etp_cfg.default_function.as_deref())
            .unwrap_or("default");
        let namespace = etp_cfg.namespace.as_str();
        let invocation_type = match plugin_cfg.invocation_mode {
            InvocationMode::Sync => "RequestResponse",
            InvocationMode::Async => "Event",
        };

        let headers_wire = bake_static_headers_wire(
            &etp_cfg.host_header,
            Some("application/json"),
            &etp_cfg.custom_headers,
            plugin_cfg,
            &[
                ("X-TC-Action", "Invoke"),
                ("X-TC-Version", "2018-04-16"),
                ("X-TC-Region", region),
            ],
            None,
        );
        let mut static_prefix = Vec::with_capacity(20 + headers_wire.len());
        static_prefix.extend_from_slice(b"POST / HTTP/1.1\r\n");
        static_prefix.extend_from_slice(&headers_wire);

        let canonical_prefix = format!(
            "POST\n/\n\ncontent-type:application/json\nhost:{}\n\ncontent-type;host\n",
            etp_cfg.host_header
        )
        .into_bytes()
        .into_boxed_slice();

        let mut tc3_key = Vec::with_capacity(3 + secret_key.len());
        tc3_key.extend_from_slice(b"TC3");
        tc3_key.extend_from_slice(secret_key.as_bytes());

        Self {
            mode: TencentScfMode::Rpc(BakedTencentRpc {
                payload_format: plugin_cfg.payload_format,
                fn_name: fn_name.into(),
                namespace: namespace.into(),
                invocation_type,
                static_prefix: static_prefix.into_boxed_slice(),
                canonical_prefix,
                secret_key: hmac::Key::new(hmac::HMAC_SHA256, &tc3_key),
                secret_id: secret_id.as_bytes().to_vec().into_boxed_slice(),
            }),
        }
    }

    pub fn build_request(&self, input: &FaasInvocationInput) -> Vec<u8> {
        match &self.mode {
            TencentScfMode::Http(std_http) => std_http.build_request(input),
            TencentScfMode::Rpc(rpc) => {
                let client_ctx = match rpc.payload_format {
                    PayloadFormat::ApiGatewayV2 => {
                        String::from_utf8_lossy(&encode_api_gateway_v2_event(input)).into_owned()
                    }
                    PayloadFormat::JsonEnvelope => {
                        String::from_utf8_lossy(&encode_json_envelope(input)).into_owned()
                    }
                    PayloadFormat::RawHttp => String::from_utf8_lossy(&input.body).into_owned(),
                };
                let body = serde_json::to_vec(&serde_json::json!({
                    "FunctionName": rpc.fn_name.as_ref(),
                    "Namespace": rpc.namespace.as_ref(),
                    "InvocationType": rpc.invocation_type,
                    "ClientContext": client_ctx,
                }))
                .unwrap_or_default();

                let (date_raw, _) = format_amz_timestamps_bytes(input.epoch_sec);
                let date_dash: [u8; 10] = [
                    date_raw[0],
                    date_raw[1],
                    date_raw[2],
                    date_raw[3],
                    b'-',
                    date_raw[4],
                    date_raw[5],
                    b'-',
                    date_raw[6],
                    date_raw[7],
                ];
                let mut ts_buf = itoa::Buffer::new();
                let ts_str = ts_buf.format(input.epoch_sec).as_bytes();
                let payload_hash = sha256_hex_buf(&body);

                let mut canonical = Vec::with_capacity(rpc.canonical_prefix.len() + 64);
                canonical.extend_from_slice(&rpc.canonical_prefix);
                canonical.extend_from_slice(&payload_hash);
                let canonical_hash = sha256_hex_buf(&canonical);

                let mut sts = Vec::with_capacity(128);
                sts.extend_from_slice(b"TC3-HMAC-SHA256\n");
                sts.extend_from_slice(ts_str);
                sts.push(b'\n');
                sts.extend_from_slice(&date_dash);
                sts.extend_from_slice(b"/scf/tc3_request\n");
                sts.extend_from_slice(&canonical_hash);

                let k_date = hmac_sha256_with_key(&rpc.secret_key, &date_dash);
                let k_service = hmac_sha256_raw(&k_date, b"scf");
                let k_sign = hmac_sha256_raw(&k_service, b"tc3_request");
                let raw_sig = hmac_sha256_raw(&k_sign, &sts);
                let mut sig_hex = [0u8; 64];
                write_hex32(&raw_sig, &mut sig_hex);

                let mut req = Vec::with_capacity(rpc.static_prefix.len() + 256 + body.len());
                req.extend_from_slice(&rpc.static_prefix);
                append_content_length(&mut req, body.len());
                req.extend_from_slice(b"X-TC-Timestamp: ");
                req.extend_from_slice(ts_str);
                req.extend_from_slice(b"\r\nAuthorization: TC3-HMAC-SHA256 Credential=");
                req.extend_from_slice(&rpc.secret_id);
                req.push(b'/');
                req.extend_from_slice(&date_dash);
                req.extend_from_slice(
                    b"/scf/tc3_request, SignedHeaders=content-type;host, Signature=",
                );
                req.extend_from_slice(&sig_hex);
                req.extend_from_slice(b"\r\n\r\n");
                req.extend_from_slice(&body);
                req
            }
        }
    }
}
