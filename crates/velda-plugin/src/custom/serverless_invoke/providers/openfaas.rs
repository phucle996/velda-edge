use velda_etp::openfaas::OpenFaaSEtpConfig;

use crate::custom::serverless_invoke::config::{
    InvocationMode, PayloadFormat, ServerlessInvokeConfig,
};
use crate::custom::serverless_invoke::providers::{
    BakedHmac, BakedPath, FaasInvocationInput, HttpTargetSpec, append_content_length,
    append_forwarded_request_headers, append_hmac_header, bake_generic_hmac,
    bake_static_headers_wire, encode_api_gateway_v2_event, encode_json_envelope,
    resolve_function_name, resolve_path_override,
};

pub struct OpenFaaSProvider {
    payload_format: PayloadFormat,
    path: BakedPath,
    static_headers: Box<[u8]>,
    hmac: Option<BakedHmac>,
}

impl OpenFaaSProvider {
    pub fn bake(plugin_cfg: &ServerlessInvokeConfig, etp_cfg: &OpenFaaSEtpConfig) -> Self {
        let prefix = match plugin_cfg.invocation_mode {
            InvocationMode::Sync => "/function",
            InvocationMode::Async => "/async-function",
        };
        let path = if let Some(ov) = resolve_path_override(plugin_cfg) {
            BakedPath::Fixed(ov.as_bytes().to_vec().into_boxed_slice())
        } else if let Some(fn_seg) =
            resolve_function_name(plugin_cfg, etp_cfg.default_function.as_deref())
        {
            BakedPath::Fixed(format!("{prefix}/{fn_seg}").into_bytes().into_boxed_slice())
        } else {
            BakedPath::BasePrefix(prefix.into())
        };
        let forced_ct = if plugin_cfg.payload_format != PayloadFormat::RawHttp {
            Some("application/json")
        } else {
            None
        };
        let target = HttpTargetSpec {
            host_header: &etp_cfg.host_header,
            base_path: "",
            default_function: etp_cfg.default_function.as_deref(),
            custom_headers: &etp_cfg.custom_headers,
            bearer_token: etp_cfg.bearer_token.as_deref(),
            username: etp_cfg.username.as_deref(),
            password: etp_cfg.password.as_deref(),
            api_key: None,
            api_key_header: "",
            hmac_secret: etp_cfg.hmac_secret.as_deref(),
            hmac_header: etp_cfg.hmac_header.as_str(),
        };
        let static_headers = bake_static_headers_wire(
            &etp_cfg.host_header,
            forced_ct,
            &etp_cfg.custom_headers,
            plugin_cfg,
            &[],
            Some(&target),
        );
        Self {
            payload_format: plugin_cfg.payload_format,
            path,
            static_headers,
            hmac: bake_generic_hmac(target.hmac_secret, target.hmac_header),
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
            BakedPath::Fixed(p) => req.extend_from_slice(p),
            BakedPath::BasePrefix(prefix) => {
                req.extend_from_slice(prefix.as_bytes());
                req.push(b'/');
                req.extend_from_slice(input.path.trim_start_matches('/').as_bytes());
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
