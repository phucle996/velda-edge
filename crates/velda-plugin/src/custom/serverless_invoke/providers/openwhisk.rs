use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use velda_etp::openwhisk::OpenWhiskEtpConfig;

use crate::custom::serverless_invoke::config::{
    InvocationMode, PayloadFormat, ServerlessInvokeConfig,
};
use crate::custom::serverless_invoke::providers::{
    BakedPath, FaasInvocationInput, append_content_length, append_forwarded_request_headers,
    bake_static_headers_wire, encode_api_gateway_v2_event, encode_json_envelope,
    resolve_function_name, resolve_path_override,
};

pub struct OpenWhiskProvider {
    payload_format: PayloadFormat,
    web_action: bool,
    path: BakedPath,
    fixed_query: Option<&'static [u8]>,
    static_headers: Box<[u8]>,
}

impl OpenWhiskProvider {
    pub fn bake(plugin_cfg: &ServerlessInvokeConfig, etp_cfg: &OpenWhiskEtpConfig) -> Self {
        let ns = etp_cfg.namespace.as_str();
        let web_action = etp_cfg.web_action;

        let (path, fixed_query) = if let Some(ov) = resolve_path_override(plugin_cfg) {
            (
                BakedPath::Fixed(ov.as_bytes().to_vec().into_boxed_slice()),
                None,
            )
        } else {
            let prefix = if web_action {
                format!("/api/v1/web/{ns}")
            } else {
                format!("/api/v1/namespaces/{ns}/actions")
            };
            let q = if web_action {
                None
            } else {
                Some(match plugin_cfg.invocation_mode {
                    InvocationMode::Sync => b"blocking=true&result=true".as_slice(),
                    InvocationMode::Async => b"blocking=false&result=true".as_slice(),
                })
            };
            let p = if let Some(action) =
                resolve_function_name(plugin_cfg, etp_cfg.default_function.as_deref())
            {
                BakedPath::Fixed(format!("{prefix}/{action}").into_bytes().into_boxed_slice())
            } else {
                BakedPath::BasePrefix(prefix.into_boxed_str())
            };
            (p, q)
        };

        let forced_ct = if !web_action || plugin_cfg.payload_format != PayloadFormat::RawHttp {
            Some("application/json")
        } else {
            None
        };

        let auth_val: Option<String> = if let Some(api_key) = etp_cfg.api_key.as_deref() {
            Some(format!("Basic {}", BASE64_STD.encode(api_key.as_bytes())))
        } else {
            etp_cfg
                .bearer_token
                .as_deref()
                .map(|t| format!("Bearer {t}"))
        };
        let mut extra = Vec::with_capacity(1);
        if let Some(ref a) = auth_val {
            extra.push(("Authorization", a.as_str()));
        }

        let static_headers = bake_static_headers_wire(
            &etp_cfg.host_header,
            forced_ct,
            &etp_cfg.custom_headers,
            plugin_cfg,
            &extra,
            None,
        );

        Self {
            payload_format: plugin_cfg.payload_format,
            web_action,
            path,
            fixed_query,
            static_headers,
        }
    }

    pub fn build_request(&self, input: &FaasInvocationInput) -> Vec<u8> {
        let (method, body, pass_req_headers): (&str, Vec<u8>, bool) = if !self.web_action {
            let payload = match self.payload_format {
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
            ("POST", payload, false)
        } else {
            match self.payload_format {
                PayloadFormat::RawHttp => (input.method.as_str(), input.body.to_vec(), true),
                PayloadFormat::ApiGatewayV2 => ("POST", encode_api_gateway_v2_event(input), false),
                PayloadFormat::JsonEnvelope => ("POST", encode_json_envelope(input), false),
            }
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
        let query = self.fixed_query.unwrap_or(input.query.as_bytes());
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
        req.extend_from_slice(b"\r\n");
        req.extend_from_slice(&body);
        req
    }
}
