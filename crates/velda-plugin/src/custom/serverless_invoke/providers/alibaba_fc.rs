use ring::hmac;
use velda_etp::alibaba_fc::AlibabaFcEtpConfig;

use crate::custom::serverless_invoke::config::{PayloadFormat, ServerlessInvokeConfig};
use crate::custom::serverless_invoke::providers::{
    BakedHmac, BakedPath, FaasInvocationInput, HttpTargetSpec, append_content_length,
    append_forwarded_request_headers, append_hmac_header, bake_generic_hmac,
    bake_static_headers_wire, encode_api_gateway_v2_event, encode_json_envelope,
    hmac_sha256_with_key, join_base_and_suffix, resolve_standard_baked_path, sha256_hex_buf,
    write_hex32,
};
use crate::wire_baked::format_amz_timestamps_bytes;

struct BakedAcs3 {
    secret_key: hmac::Key,
    access_key: Box<[u8]>,
    host_header: Box<[u8]>,
}

pub struct AlibabaFcProvider {
    payload_format: PayloadFormat,
    path: BakedPath,
    static_headers: Box<[u8]>,
    acs3: Option<BakedAcs3>,
    generic_hmac: Option<BakedHmac>,
}

impl AlibabaFcProvider {
    pub fn bake(plugin_cfg: &ServerlessInvokeConfig, etp_cfg: &AlibabaFcEtpConfig) -> Self {
        let has_acs3 = etp_cfg.access_key_id.is_some() && etp_cfg.secret_access_key.is_some();
        let forced_ct = if plugin_cfg.payload_format != PayloadFormat::RawHttp {
            Some("application/json")
        } else {
            None
        };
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
            hmac_secret: etp_cfg.hmac_secret.as_deref(),
            hmac_header: etp_cfg.hmac_header.as_deref().unwrap_or("X-Signature-256"),
        };
        let static_headers = bake_static_headers_wire(
            &etp_cfg.host_header,
            forced_ct,
            &etp_cfg.custom_headers,
            plugin_cfg,
            &[],
            if has_acs3 { None } else { Some(&target) },
        );
        let acs3 = if has_acs3 {
            let ak = etp_cfg.access_key_id.as_deref().unwrap_or("");
            let sk = etp_cfg.secret_access_key.as_deref().unwrap_or("");
            Some(BakedAcs3 {
                secret_key: hmac::Key::new(hmac::HMAC_SHA256, sk.as_bytes()),
                access_key: ak.as_bytes().to_vec().into_boxed_slice(),
                host_header: etp_cfg.host_header.as_bytes().to_vec().into_boxed_slice(),
            })
        } else {
            None
        };
        let generic_hmac = if has_acs3 {
            None
        } else {
            bake_generic_hmac(target.hmac_secret, target.hmac_header)
        };
        Self {
            payload_format: plugin_cfg.payload_format,
            path: resolve_standard_baked_path(
                plugin_cfg,
                &etp_cfg.base_path,
                etp_cfg.default_function.as_deref(),
            ),
            static_headers,
            acs3,
            generic_hmac,
        }
    }

    pub fn build_request(&self, input: &FaasInvocationInput) -> Vec<u8> {
        let (method, body, pass_req_headers): (&str, Vec<u8>, bool) = match self.payload_format {
            PayloadFormat::RawHttp => (input.method.as_str(), input.body.to_vec(), true),
            PayloadFormat::ApiGatewayV2 => ("POST", encode_api_gateway_v2_event(input), false),
            PayloadFormat::JsonEnvelope => ("POST", encode_json_envelope(input), false),
        };
        let dyn_path: String;
        let uri_path: &[u8] = match &self.path {
            BakedPath::Fixed(p) => p,
            BakedPath::BasePrefix(base) => {
                dyn_path = join_base_and_suffix(base, &input.path);
                dyn_path.as_bytes()
            }
        };
        let query = input.query.as_bytes();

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
        if let Some(ref acs3) = self.acs3 {
            append_acs3_headers(
                &mut req,
                acs3,
                method.as_bytes(),
                uri_path,
                query,
                &body,
                input.epoch_sec,
            );
        } else if let Some(ref hmac) = self.generic_hmac {
            append_hmac_header(&mut req, hmac, &body);
        }
        req.extend_from_slice(b"\r\n");
        req.extend_from_slice(&body);
        req
    }
}

fn append_acs3_headers(
    out: &mut Vec<u8>,
    acs3: &BakedAcs3,
    method: &[u8],
    uri_path: &[u8],
    canonical_query: &[u8],
    payload: &[u8],
    epoch_sec: u64,
) {
    let (_, full) = format_amz_timestamps_bytes(epoch_sec);
    let iso_date: [u8; 20] = [
        full[0], full[1], full[2], full[3], b'-', full[4], full[5], b'-', full[6], full[7], b'T',
        full[9], full[10], b':', full[11], full[12], b':', full[13], full[14], b'Z',
    ];
    let mut ts_buf = itoa::Buffer::new();
    let ts_str = ts_buf.format(epoch_sec).as_bytes();
    let payload_hash = sha256_hex_buf(payload);
    const SIGNED: &[u8] = b"host;x-acs-content-sha256;x-acs-date;x-acs-signature-nonce";

    let mut canonical = Vec::with_capacity(256 + uri_path.len() + canonical_query.len());
    canonical.extend_from_slice(method);
    canonical.push(b'\n');
    canonical.extend_from_slice(uri_path);
    canonical.push(b'\n');
    canonical.extend_from_slice(canonical_query);
    canonical.extend_from_slice(b"\nhost:");
    canonical.extend_from_slice(&acs3.host_header);
    canonical.extend_from_slice(b"\nx-acs-content-sha256:");
    canonical.extend_from_slice(&payload_hash);
    canonical.extend_from_slice(b"\nx-acs-date:");
    canonical.extend_from_slice(&iso_date);
    canonical.extend_from_slice(b"\nx-acs-signature-nonce:velda-");
    canonical.extend_from_slice(ts_str);
    canonical.extend_from_slice(b"\n\n");
    canonical.extend_from_slice(SIGNED);
    canonical.push(b'\n');
    canonical.extend_from_slice(&payload_hash);

    let canonical_hash = sha256_hex_buf(&canonical);
    let mut sts = [0u8; 81];
    sts[..17].copy_from_slice(b"ACS3-HMAC-SHA256\n");
    sts[17..].copy_from_slice(&canonical_hash);

    let raw_sig = hmac_sha256_with_key(&acs3.secret_key, &sts);
    let mut sig_hex = [0u8; 64];
    write_hex32(&raw_sig, &mut sig_hex);

    out.extend_from_slice(b"x-acs-date: ");
    out.extend_from_slice(&iso_date);
    out.extend_from_slice(b"\r\nx-acs-content-sha256: ");
    out.extend_from_slice(&payload_hash);
    out.extend_from_slice(b"\r\nx-acs-signature-nonce: velda-");
    out.extend_from_slice(ts_str);
    out.extend_from_slice(b"\r\nAuthorization: ACS3-HMAC-SHA256 Credential=");
    out.extend_from_slice(&acs3.access_key);
    out.extend_from_slice(b",SignedHeaders=");
    out.extend_from_slice(SIGNED);
    out.extend_from_slice(b",Signature=");
    out.extend_from_slice(&sig_hex);
    out.extend_from_slice(b"\r\n");
}
