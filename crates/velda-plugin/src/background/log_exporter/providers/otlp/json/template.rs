use velda_observability::{TelemetryBatch, TelemetryRecord};

use velda_core::lut::decimal::fast_write_u64;
use velda_core::lut::ip::fast_write_ip;
use velda_core::request_id::fast_write_hex32;

const OTLP_SCHEMA_URL: &[u8] = b"https://opentelemetry.io/schemas/1.26.0";

#[derive(Debug, Clone)]
pub(crate) struct OtlpJsonEnvelope {
    prefix: Vec<u8>,
    suffix: &'static [u8],
}

impl OtlpJsonEnvelope {
    pub(crate) fn new(service_name: &str) -> Self {
        let mut prefix = Vec::with_capacity(512);
        prefix.extend_from_slice(b"{\"resourceLogs\":[{\"resource\":{\"attributes\":[{\"key\":\"service.name\",\"value\":{\"stringValue\":\"");
        prefix.extend_from_slice(service_name.as_bytes());
        prefix.extend_from_slice(b"\"}},{\"key\":\"telemetry.sdk.name\",\"value\":{\"stringValue\":\"velda-edge\"}},{\"key\":\"telemetry.sdk.language\",\"value\":{\"stringValue\":\"rust\"}}]},\"schemaUrl\":\"");
        prefix.extend_from_slice(OTLP_SCHEMA_URL);
        prefix.extend_from_slice(b"\",\"scopeLogs\":[{\"scope\":{\"name\":\"velda.access_log\",\"version\":\"0.1.0\"},\"schemaUrl\":\"");
        prefix.extend_from_slice(OTLP_SCHEMA_URL);
        prefix.extend_from_slice(b"\",\"logRecords\":[");

        Self {
            prefix,
            suffix: b"]}]}]}",
        }
    }
}

const OTLP_K0: &[u8] = b"{\"timeUnixNano\":\"";

const JSON_SEV_INFO_BODY_REQ: &[u8] = b"\",\"severityNumber\":9,\"severityText\":\"INFO\",\"body\":{\"stringValue\":\"HTTP access log\"},\"attributes\":[{\"key\":\"request_id\",\"value\":{\"stringValue\":\"";
const JSON_SEV_WARN_BODY_REQ: &[u8] = b"\",\"severityNumber\":13,\"severityText\":\"WARN\",\"body\":{\"stringValue\":\"HTTP access log\"},\"attributes\":[{\"key\":\"request_id\",\"value\":{\"stringValue\":\"";
const JSON_SEV_ERROR_BODY_REQ: &[u8] = b"\",\"severityNumber\":17,\"severityText\":\"ERROR\",\"body\":{\"stringValue\":\"HTTP access log\"},\"attributes\":[{\"key\":\"request_id\",\"value\":{\"stringValue\":\"";

const OTLP_K6: &[u8] = b"\"}},{\"key\":\"downstream_protocol\",\"value\":{\"stringValue\":\"";
const OTLP_K6_UP: &[u8] = b"\"}},{\"key\":\"upstream_protocol\",\"value\":{\"stringValue\":\"";
const OTLP_K7: &[u8] = b"\"}},{\"key\":\"http.request.method\",\"value\":{\"stringValue\":\"";
const OTLP_K8: &[u8] = b"\"}},{\"key\":\"url\",\"value\":{\"stringValue\":\"";
const OTLP_K8_STATUS: &[u8] = b"\"}},{\"key\":\"status_code\",\"value\":{\"intValue\":\"";
const OTLP_K9: &[u8] = b"\"}},{\"key\":\"velda.reason\",\"value\":{\"stringValue\":\"";
const OTLP_K10: &[u8] = b"\"}},{\"key\":\"duration_ns\",\"value\":{\"intValue\":\"";
const OTLP_K11: &[u8] = b"\"}},{\"key\":\"http.response.body.size\",\"value\":{\"intValue\":\"";
const OTLP_K12: &[u8] = b"\"}},{\"key\":\"http.request.body.size\",\"value\":{\"intValue\":\"";
const OTLP_K13: &[u8] = b"\"}},{\"key\":\"velda.route_id\",\"value\":{\"intValue\":\"";
const OTLP_K14: &[u8] = b"\"}},{\"key\":\"client.address\",\"value\":{\"stringValue\":\"";
const OTLP_K16: &[u8] = b"\"}},{\"key\":\"user_agent.family\",\"value\":{\"stringValue\":\"";
const OTLP_K17: &[u8] = b"\"}},{\"key\":\"user_agent.major_version\",\"value\":{\"intValue\":\"";
const OTLP_K18: &[u8] = b"\"}},{\"key\":\"user_agent.os\",\"value\":{\"stringValue\":\"";
const OTLP_REC_END: &[u8] = b"\"}}]}";

#[inline]
fn write_json_escaped(out: &mut Vec<u8>, s: &[u8]) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut start = 0;
    for (i, &b) in s.iter().enumerate() {
        let escaped = match b {
            b'"' | b'\\' => {
                out.extend_from_slice(&s[start..i]);
                out.push(b'\\');
                out.push(b);
                true
            }
            0x00..=0x1F => {
                out.extend_from_slice(&s[start..i]);
                out.extend_from_slice(b"\\u00");
                out.push(HEX[(b >> 4) as usize]);
                out.push(HEX[(b & 0x0f) as usize]);
                true
            }
            _ => false,
        };
        if escaped {
            start = i + 1;
        }
    }
    out.extend_from_slice(&s[start..]);
}

pub(crate) fn format_otlp_records_json(
    batches: &[TelemetryBatch],
    envelope: &OtlpJsonEnvelope,
    out: &mut Vec<u8>,
) -> usize {
    out.clear();
    let total_recs: usize = batches.iter().map(|b| b.len()).sum();
    if total_recs == 0 {
        return 0;
    }

    out.reserve(envelope.prefix.len() + total_recs * 520 + envelope.suffix.len());

    let mut total_records = 0usize;

    for batch in batches {
        let recs = batch.as_ref();
        for (idx, rec) in recs.iter().enumerate() {
            if rec.is_container_span() {
                continue;
            }
            #[cfg(target_arch = "x86_64")]
            if idx + 4 < recs.len() {
                // SAFETY: idx + 4 < recs.len() guarantees the element exists; _mm_prefetch is hint-only.
                unsafe {
                    use core::arch::x86_64::*;
                    let next_rec =
                        recs.get_unchecked(idx + 4) as *const TelemetryRecord as *const i8;
                    _mm_prefetch(next_rec, _MM_HINT_T1);
                    _mm_prefetch(next_rec.add(64), _MM_HINT_T1);
                    _mm_prefetch(next_rec.add(128), _MM_HINT_T1);
                    _mm_prefetch(next_rec.add(192), _MM_HINT_T1);
                }
            }
            if total_records == 0 {
                out.extend_from_slice(&envelope.prefix);
            } else {
                out.push(b',');
            }
            total_records += 1;

            let downstream_protocol = rec.downstream_protocol();
            let upstream_protocol = rec.upstream_protocol();
            let method = rec.method;
            let reason = rec.reason;
            let ua_fam = rec.ua_family;
            let ua_os = rec.ua_os;

            let req_hi = rec.ingress_time_nanos;
            let req_lo = rec.request_id;

            out.extend_from_slice(OTLP_K0);
            fast_write_u64(out, rec.ingress_time_nanos);

            match rec.log_level_str() {
                "error" => out.extend_from_slice(JSON_SEV_ERROR_BODY_REQ),
                "warn" => out.extend_from_slice(JSON_SEV_WARN_BODY_REQ),
                _ => out.extend_from_slice(JSON_SEV_INFO_BODY_REQ),
            }

            fast_write_hex32(out, req_hi, req_lo);

            out.extend_from_slice(OTLP_K6);
            out.extend_from_slice(downstream_protocol.as_str().as_bytes());

            out.extend_from_slice(OTLP_K6_UP);
            out.extend_from_slice(upstream_protocol.as_str().as_bytes());

            out.extend_from_slice(OTLP_K7);
            out.extend_from_slice(method.as_str().as_bytes());

            out.extend_from_slice(OTLP_K8);
            write_json_escaped(out, rec.url().as_bytes());

            out.extend_from_slice(OTLP_K8_STATUS);
            fast_write_u64(out, rec.status_code as u64);

            out.extend_from_slice(OTLP_K9);
            out.extend_from_slice(reason.as_bytes());

            out.extend_from_slice(OTLP_K10);
            fast_write_u64(out, rec.duration_ns);

            out.extend_from_slice(OTLP_K11);
            fast_write_u64(out, rec.bytes_tx as u64);

            out.extend_from_slice(OTLP_K12);
            fast_write_u64(out, rec.bytes_rx as u64);

            out.extend_from_slice(OTLP_K13);
            fast_write_u64(out, rec.route_id as u64);

            out.extend_from_slice(OTLP_K14);
            fast_write_ip(out, rec.peer_ip);

            out.extend_from_slice(OTLP_K16);
            out.extend_from_slice(ua_fam.as_str().as_bytes());

            out.extend_from_slice(OTLP_K17);
            fast_write_u64(out, rec.ua_major_version as u64);

            out.extend_from_slice(OTLP_K18);
            out.extend_from_slice(ua_os.as_str().as_bytes());

            out.extend_from_slice(OTLP_REC_END);
        }
    }

    if total_records > 0 {
        out.extend_from_slice(envelope.suffix);
    }

    total_records
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use velda_core::{HttpMethod, PipeKind, Reason};

    #[test]
    fn encode_json() {
        let envelope = OtlpJsonEnvelope::new("edge-test");
        let mut rec = TelemetryRecord::zeroed();
        rec.request_id = 0x4bf9_2f35_77b3_4da6;
        rec.ingress_time_nanos = 1_710_000_000_000_000_000;
        rec.duration_ns = 1500;
        rec.peer_ip = velda_core::lut::ip::encode_ip_u128("192.168.1.50".parse().unwrap());
        rec.bytes_rx = 100;
        rec.bytes_tx = 200;
        rec.route_id = 1;
        rec.pipe = PipeKind::BufferedH1H1;
        rec.status_code = 200;
        rec.reason = Reason::Ok;
        rec.method = HttpMethod::Get;
        let (fam, os, ver) = velda_core::lut::classify_user_agent(b"curl/8.6.0");
        rec.ua_family = fam;
        rec.ua_os = os;
        rec.ua_major_version = ver;
        let batches = vec![TelemetryBatch::from_arc(Arc::from(vec![rec]))];
        let mut out = Vec::new();
        let count = format_otlp_records_json(&batches, &envelope, &mut out);
        assert_eq!(count, 1);

        let json_str = std::str::from_utf8(&out).expect("Valid UTF-8 JSON");
        assert!(json_str.contains("https://opentelemetry.io/schemas/1.26.0"));
        assert!(json_str.contains("\"service.name\",\"value\":{\"stringValue\":\"edge-test\"}"));
        assert!(json_str.contains("\"body\":{\"stringValue\":\"HTTP access log\"}"));
        assert!(
            json_str.contains("\"client.address\",\"value\":{\"stringValue\":\"192.168.1.50\"}")
        );
        assert!(json_str.contains("17bb23f0a5eb00004bf92f3577b34da6"));

        let official: opentelemetry_proto::tonic::collector::logs::v1::ExportLogsServiceRequest =
            serde_json::from_slice(&out).expect(
                "OTLP JSON must deserialize cleanly into official opentelemetry-proto schema",
            );
        let off_rec = &official.resource_logs[0].scope_logs[0].log_records[0];
        assert_eq!(off_rec.attributes.len(), 15);
        assert_eq!(off_rec.severity_number, 9);
    }
}
