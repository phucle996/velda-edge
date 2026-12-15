use std::collections::HashMap;

use velda_core::WireProtocol;
use velda_observability::{TelemetryBatch, TelemetryRecord};

use velda_core::lut::decimal::fast_write_u64;
use velda_core::lut::ip::{fast_write_ip, fast_write_ipv4};
use velda_core::request_id::fast_write_hex32;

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

#[derive(Debug, Clone)]
struct LokiStreamTemplate {
    http_prefix: Vec<u8>,
    grpc_prefix: Vec<u8>,
    tcp_prefix: Vec<u8>,
    udp_prefix: Vec<u8>,
}

impl LokiStreamTemplate {
    fn new(service_name: &str, static_labels: &HashMap<String, String>) -> Self {
        fn build_header(
            service_name: &str,
            protocol: &str,
            static_labels: &HashMap<String, String>,
        ) -> Vec<u8> {
            let mut buf = Vec::with_capacity(128);
            buf.extend_from_slice(b"{\"stream\":{\"service_name\":\"");
            buf.extend_from_slice(service_name.as_bytes());
            buf.extend_from_slice(b"\",\"protocol\":\"");
            buf.extend_from_slice(protocol.as_bytes());
            buf.push(b'"');
            for (k, v) in static_labels {
                buf.extend_from_slice(b",\"");
                buf.extend_from_slice(k.as_bytes());
                buf.extend_from_slice(b"\":\"");
                buf.extend_from_slice(v.as_bytes());
                buf.push(b'"');
            }
            buf.extend_from_slice(b"},\"values\":[");
            buf
        }

        Self {
            http_prefix: build_header(service_name, "http", static_labels),
            grpc_prefix: build_header(service_name, "grpc", static_labels),
            tcp_prefix: build_header(service_name, "tcp", static_labels),
            udp_prefix: build_header(service_name, "udp", static_labels),
        }
    }
}

pub(crate) struct LokiJsonFormatter {
    template: LokiStreamTemplate,
    http_values: Vec<u8>,
    grpc_values: Vec<u8>,
    tcp_values: Vec<u8>,
    udp_values: Vec<u8>,
}

impl LokiJsonFormatter {
    pub(crate) fn new(service_name: &str, static_labels: &HashMap<String, String>) -> Self {
        Self {
            template: LokiStreamTemplate::new(service_name, static_labels),
            http_values: Vec::with_capacity(16 * 1024),
            grpc_values: Vec::with_capacity(8 * 1024),
            tcp_values: Vec::with_capacity(4 * 1024),
            udp_values: Vec::with_capacity(4 * 1024),
        }
    }

    pub(crate) fn format_batches(
        &mut self,
        batches: &[TelemetryBatch],
        out: &mut Vec<u8>,
    ) -> usize {
        out.clear();
        self.http_values.clear();
        self.grpc_values.clear();
        self.tcp_values.clear();
        self.udp_values.clear();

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
                total_records += 1;
                let downstream_protocol = rec.downstream_protocol();
                let reason = rec.reason;
                let method = rec.method;
                let ua_fam = rec.ua_family;
                let ua_os = rec.ua_os;

                let dst = match downstream_protocol {
                    WireProtocol::H1 | WireProtocol::H2 | WireProtocol::H3 => &mut self.http_values,
                    WireProtocol::GrpcH2 | WireProtocol::GrpcH3 => &mut self.grpc_values,
                    WireProtocol::Tcp => &mut self.tcp_values,
                    WireProtocol::Udp => &mut self.udp_values,
                };
                if !dst.is_empty() {
                    dst.push(b',');
                }
                dst.extend_from_slice(b"[\"");
                fast_write_u64(dst, rec.ingress_time_nanos);
                dst.extend_from_slice(b"\",\"level=");
                dst.extend_from_slice(rec.log_level_str().as_bytes());
                dst.extend_from_slice(b" request_id=");
                fast_write_hex32(dst, rec.ingress_time_nanos, rec.request_id);
                dst.extend_from_slice(b" pipe=");
                dst.extend_from_slice(rec.pipe_name().as_bytes());
                dst.extend_from_slice(b" method=");
                dst.extend_from_slice(method.as_str().as_bytes());
                dst.extend_from_slice(b" url=");
                write_json_escaped(dst, rec.url().as_bytes());
                dst.extend_from_slice(b" route=");
                velda_router::with_route_bytes(rec.route_id, |bytes| {
                    dst.extend_from_slice(bytes);
                });
                dst.extend_from_slice(b" status_code=");
                rec.write_status_code_text(dst);
                dst.extend_from_slice(b" reason=");
                dst.extend_from_slice(reason.as_str().as_bytes());
                dst.extend_from_slice(b" duration_ns=");
                fast_write_u64(dst, rec.duration_ns);
                dst.extend_from_slice(b" bytes_rx=");
                fast_write_u64(dst, rec.bytes_rx as u64);
                dst.extend_from_slice(b" bytes_tx=");
                fast_write_u64(dst, rec.bytes_tx as u64);
                dst.extend_from_slice(b" client=");
                fast_write_ip(dst, rec.peer_ip);
                dst.extend_from_slice(b" endpoint=");
                fast_write_ipv4(dst, rec.upstream_ip);
                dst.push(b':');
                fast_write_u64(dst, rec.upstream_port as u64);
                dst.extend_from_slice(b" user_agent=");
                dst.extend_from_slice(ua_fam.as_str().as_bytes());
                dst.push(b'/');
                fast_write_u64(dst, rec.ua_major_version as u64);
                dst.extend_from_slice(b" client_os=");
                dst.extend_from_slice(ua_os.as_str().as_bytes());
                dst.extend_from_slice(b"\"]");
            }
        }

        if total_records == 0 {
            return 0;
        }

        out.extend_from_slice(b"{\"streams\":[");
        let mut first_stream = true;

        if !self.http_values.is_empty() {
            first_stream = false;
            out.extend_from_slice(&self.template.http_prefix);
            out.extend_from_slice(&self.http_values);
            out.extend_from_slice(b"]}");
        }

        if !self.grpc_values.is_empty() {
            if !first_stream {
                out.push(b',');
            }
            first_stream = false;
            out.extend_from_slice(&self.template.grpc_prefix);
            out.extend_from_slice(&self.grpc_values);
            out.extend_from_slice(b"]}");
        }

        if !self.tcp_values.is_empty() {
            if !first_stream {
                out.push(b',');
            }
            first_stream = false;
            out.extend_from_slice(&self.template.tcp_prefix);
            out.extend_from_slice(&self.tcp_values);
            out.extend_from_slice(b"]}");
        }

        if !self.udp_values.is_empty() {
            if !first_stream {
                out.push(b',');
            }
            out.extend_from_slice(&self.template.udp_prefix);
            out.extend_from_slice(&self.udp_values);
            out.extend_from_slice(b"]}");
        }

        out.extend_from_slice(b"]}");
        total_records
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velda_core::{HttpMethod, PipeKind, Reason};

    #[test]
    fn format_json() {
        let mut labels = HashMap::new();
        labels.insert("env".to_string(), "prod".to_string());
        let mut formatter = LokiJsonFormatter::new("test-service", &labels);

        let mut out = Vec::new();
        assert_eq!(formatter.format_batches(&[], &mut out), 0);
        assert!(out.is_empty());

        let mut http_rec = TelemetryRecord::zeroed();
        http_rec.request_id = 0xaaaa_bbbb_cccc_dddd;
        http_rec.ingress_time_nanos = 1_710_000_001_123_456_789;
        http_rec.duration_ns = 320;
        http_rec.peer_ip = velda_core::lut::ip::encode_ip_u128("192.168.1.10".parse().unwrap());
        http_rec.upstream_ip =
            velda_core::lut::ip::encode_upstream_ip_u32("10.0.0.1".parse().unwrap());
        http_rec.upstream_port = 8080;
        http_rec.bytes_rx = 128;
        http_rec.bytes_tx = 512;
        http_rec.route_id = 1;
        http_rec.status_code = 200;
        http_rec.pipe = PipeKind::BufferedH2H1;
        http_rec.reason = Reason::Ok;
        http_rec.method = HttpMethod::Get;
        let (fam, os, ver) = velda_core::lut::classify_user_agent(b"curl/8.6.0");
        http_rec.ua_family = fam;
        http_rec.ua_os = os;
        http_rec.ua_major_version = ver;

        let mut grpc_rec = TelemetryRecord::zeroed();
        grpc_rec.request_id = 0x1111_2222_3333_4444;
        grpc_rec.ingress_time_nanos = 1_710_000_002_987_654_321;
        grpc_rec.duration_ns = 890;
        grpc_rec.peer_ip = velda_core::lut::ip::encode_ip_u128("::1".parse().unwrap());
        grpc_rec.upstream_ip =
            velda_core::lut::ip::encode_upstream_ip_u32("10.0.0.2".parse().unwrap());
        grpc_rec.upstream_port = 9090;
        grpc_rec.bytes_rx = 64;
        grpc_rec.bytes_tx = 256;
        grpc_rec.route_id = 2;
        grpc_rec.status_code = 0;
        grpc_rec.rpc_msgs_or_flags = 4;
        grpc_rec.pipe = PipeKind::DuplexGrpcTcpTcp;
        grpc_rec.reason = Reason::Ok;
        grpc_rec.method = HttpMethod::Post;
        let (fam, os, ver) = velda_core::lut::classify_user_agent(b"grpc-go/1.64.0");
        grpc_rec.ua_family = fam;
        grpc_rec.ua_os = os;
        grpc_rec.ua_major_version = ver;

        let batches = vec![TelemetryBatch::from_arc(std::sync::Arc::from(vec![
            http_rec, grpc_rec,
        ]))];
        assert_eq!(formatter.format_batches(&batches, &mut out), 2);

        let json_str = std::str::from_utf8(&out).expect("Valid JSON");
        assert!(json_str.starts_with("{\"streams\":["));
        assert!(json_str.contains("\"service_name\":\"test-service\""));
        assert!(json_str.contains("\"protocol\":\"http\""));
        assert!(json_str.contains("\"protocol\":\"grpc\""));
        assert!(json_str.contains("\"env\":\"prod\""));
        assert!(json_str.contains(
            "[\"1710000001123456789\",\"level=info request_id=17bb23f0e8e19715aaaabbbbccccdddd"
        ));
        assert!(json_str.contains("status_code=200 reason=ok"));
        assert!(json_str.contains(
            "[\"1710000002987654321\",\"level=info request_id=17bb23f157fefcb11111222233334444"
        ));
        assert!(json_str.contains("status_code=00 reason=ok"));
        assert!(json_str.contains("client=::1"));
        assert!(json_str.contains("client=192.168.1.10"));
    }
}
