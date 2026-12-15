use std::collections::HashMap;

use velda_core::WireProtocol;
use velda_observability::{TelemetryBatch, TelemetryRecord};

use velda_core::lut::decimal::fast_write_u64;
use velda_core::lut::ip::{fast_write_ip, fast_write_ipv4};
use velda_core::request_id::fast_write_hex32;

#[inline(always)]
fn write_varint(buf: &mut Vec<u8>, mut val: u64) {
    while val >= 0x80 {
        buf.push((val as u8 & 0x7F) | 0x80);
        val >>= 7;
    }
    buf.push(val as u8);
}

#[inline(always)]
const fn varint_len(mut val: u64) -> usize {
    let mut len = 1;
    while val >= 0x80 {
        len += 1;
        val >>= 7;
    }
    len
}

#[derive(Debug, Clone)]
struct LokiProtoLabels {
    http_labels: String,
    grpc_labels: String,
    tcp_labels: String,
    udp_labels: String,
}

impl LokiProtoLabels {
    fn new(service_name: &str, static_labels: &HashMap<String, String>) -> Self {
        fn build_labels(
            service_name: &str,
            protocol: &str,
            static_labels: &HashMap<String, String>,
        ) -> String {
            let mut s = String::with_capacity(128);
            s.push('{');
            s.push_str("service_name=\"");
            s.push_str(service_name);
            s.push_str("\",protocol=\"");
            s.push_str(protocol);
            s.push('"');

            let mut sorted_keys: Vec<&String> = static_labels.keys().collect();
            sorted_keys.sort();
            for k in sorted_keys {
                if let Some(v) = static_labels.get(k) {
                    s.push(',');
                    s.push_str(k);
                    s.push_str("=\"");
                    s.push_str(v);
                    s.push('"');
                }
            }
            s.push('}');
            s
        }

        Self {
            http_labels: build_labels(service_name, "http", static_labels),
            grpc_labels: build_labels(service_name, "grpc", static_labels),
            tcp_labels: build_labels(service_name, "tcp", static_labels),
            udp_labels: build_labels(service_name, "udp", static_labels),
        }
    }
}

pub(crate) struct LokiProtoFormatter {
    labels: LokiProtoLabels,
    http_entries_buf: Vec<u8>,
    grpc_entries_buf: Vec<u8>,
    tcp_entries_buf: Vec<u8>,
    udp_entries_buf: Vec<u8>,
    line_buf: Vec<u8>,
}

impl LokiProtoFormatter {
    pub(crate) fn new(service_name: &str, static_labels: &HashMap<String, String>) -> Self {
        Self {
            labels: LokiProtoLabels::new(service_name, static_labels),
            http_entries_buf: Vec::with_capacity(16 * 1024),
            grpc_entries_buf: Vec::with_capacity(8 * 1024),
            tcp_entries_buf: Vec::with_capacity(4 * 1024),
            udp_entries_buf: Vec::with_capacity(4 * 1024),
            line_buf: Vec::with_capacity(512),
        }
    }

    pub(crate) fn format_batches(
        &mut self,
        batches: &[TelemetryBatch],
        out: &mut Vec<u8>,
    ) -> usize {
        out.clear();
        self.http_entries_buf.clear();
        self.grpc_entries_buf.clear();
        self.tcp_entries_buf.clear();
        self.udp_entries_buf.clear();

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
                let seconds = (rec.ingress_time_nanos / 1_000_000_000) as i64;
                let nanos = (rec.ingress_time_nanos % 1_000_000_000) as i32;
                let method = rec.method;
                let ua_fam = rec.ua_family;
                let ua_os = rec.ua_os;

                self.line_buf.clear();
                self.line_buf.extend_from_slice(b"level=");
                self.line_buf
                    .extend_from_slice(rec.log_level_str().as_bytes());
                self.line_buf.extend_from_slice(b" request_id=");
                fast_write_hex32(&mut self.line_buf, rec.ingress_time_nanos, rec.request_id);
                self.line_buf.extend_from_slice(b" pipe=");
                self.line_buf.extend_from_slice(rec.pipe_name().as_bytes());
                self.line_buf.extend_from_slice(b" method=");
                self.line_buf.extend_from_slice(method.as_str().as_bytes());
                self.line_buf.extend_from_slice(b" url=");
                self.line_buf.extend_from_slice(rec.url().as_bytes());
                self.line_buf.extend_from_slice(b" route=");
                velda_router::with_route_bytes(rec.route_id, |bytes| {
                    self.line_buf.extend_from_slice(bytes);
                });
                self.line_buf.extend_from_slice(b" status_code=");
                rec.write_status_code_text(&mut self.line_buf);
                self.line_buf.extend_from_slice(b" reason=");
                self.line_buf.extend_from_slice(reason.as_str().as_bytes());
                self.line_buf.extend_from_slice(b" duration_ns=");
                fast_write_u64(&mut self.line_buf, rec.duration_ns);
                self.line_buf.extend_from_slice(b" bytes_rx=");
                fast_write_u64(&mut self.line_buf, rec.bytes_rx as u64);
                self.line_buf.extend_from_slice(b" bytes_tx=");
                fast_write_u64(&mut self.line_buf, rec.bytes_tx as u64);
                self.line_buf.extend_from_slice(b" client=");
                fast_write_ip(&mut self.line_buf, rec.peer_ip);
                self.line_buf.extend_from_slice(b" endpoint=");
                fast_write_ipv4(&mut self.line_buf, rec.upstream_ip);
                self.line_buf.push(b':');
                fast_write_u64(&mut self.line_buf, rec.upstream_port as u64);
                self.line_buf.extend_from_slice(b" user_agent=");
                self.line_buf.extend_from_slice(ua_fam.as_str().as_bytes());
                self.line_buf.push(b'/');
                fast_write_u64(&mut self.line_buf, rec.ua_major_version as u64);
                self.line_buf.extend_from_slice(b" client_os=");
                self.line_buf.extend_from_slice(ua_os.as_str().as_bytes());

                let target_buf = match downstream_protocol {
                    WireProtocol::H1 | WireProtocol::H2 | WireProtocol::H3 => {
                        &mut self.http_entries_buf
                    }
                    WireProtocol::GrpcH2 | WireProtocol::GrpcH3 => &mut self.grpc_entries_buf,
                    WireProtocol::Tcp => &mut self.tcp_entries_buf,
                    WireProtocol::Udp => &mut self.udp_entries_buf,
                };
                Self::encode_entry_into(target_buf, seconds, nanos, &self.line_buf);
            }
        }

        if total_records == 0 {
            return 0;
        }

        if !self.http_entries_buf.is_empty() {
            Self::encode_stream_into(out, &self.labels.http_labels, &self.http_entries_buf);
        }

        if !self.grpc_entries_buf.is_empty() {
            Self::encode_stream_into(out, &self.labels.grpc_labels, &self.grpc_entries_buf);
        }

        if !self.tcp_entries_buf.is_empty() {
            Self::encode_stream_into(out, &self.labels.tcp_labels, &self.tcp_entries_buf);
        }

        if !self.udp_entries_buf.is_empty() {
            Self::encode_stream_into(out, &self.labels.udp_labels, &self.udp_entries_buf);
        }

        total_records
    }

    #[inline(always)]
    fn encode_entry_into(buf: &mut Vec<u8>, seconds: i64, nanos: i32, line: &[u8]) {
        let ts_msg_len = 1
            + varint_len(seconds as u64)
            + if nanos != 0 {
                1 + varint_len(nanos as u64)
            } else {
                0
            };

        let ts_field_len = 1 + varint_len(ts_msg_len as u64) + ts_msg_len;
        let line_field_len = 1 + varint_len(line.len() as u64) + line.len();

        let entry_msg_len = ts_field_len + line_field_len;

        buf.push(0x12);
        write_varint(buf, entry_msg_len as u64);

        buf.push(0x0A);
        write_varint(buf, ts_msg_len as u64);
        buf.push(0x08);
        write_varint(buf, seconds as u64);
        if nanos != 0 {
            buf.push(0x10);
            write_varint(buf, nanos as u64);
        }

        buf.push(0x12);
        write_varint(buf, line.len() as u64);
        buf.extend_from_slice(line);
    }

    #[inline(always)]
    fn encode_stream_into(out: &mut Vec<u8>, labels: &str, entries_buf: &[u8]) {
        let labels_bytes = labels.as_bytes();
        let labels_field_len = 1 + varint_len(labels_bytes.len() as u64) + labels_bytes.len();
        let stream_msg_len = labels_field_len + entries_buf.len();

        out.push(0x0A);
        write_varint(out, stream_msg_len as u64);

        out.push(0x0A);
        write_varint(out, labels_bytes.len() as u64);
        out.extend_from_slice(labels_bytes);

        out.extend_from_slice(entries_buf);
    }
}

#[cfg(test)]
mod tests {
    use super::super::model::PushRequest;
    use super::*;
    use prost::Message;
    use std::sync::Arc;
    use velda_core::{HttpMethod, PipeKind, Reason};

    #[test]
    fn encode_proto() {
        let mut labels = HashMap::new();
        labels.insert("env".to_string(), "staging".to_string());
        let mut formatter = LokiProtoFormatter::new("my-service", &labels);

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
        grpc_rec.status_code = 7;
        grpc_rec.rpc_msgs_or_flags = 4;
        grpc_rec.pipe = PipeKind::DuplexGrpcTcpTcp;
        grpc_rec.reason = Reason::Ok;
        grpc_rec.method = HttpMethod::Post;
        let (fam, os, ver) = velda_core::lut::classify_user_agent(b"grpc-go/1.64.0");
        grpc_rec.ua_family = fam;
        grpc_rec.ua_os = os;
        grpc_rec.ua_major_version = ver;

        let batches = vec![TelemetryBatch::from_arc(Arc::from(vec![
            http_rec, grpc_rec,
        ]))];
        let mut wire_out = Vec::new();
        let count = formatter.format_batches(&batches, &mut wire_out);
        assert_eq!(count, 2);
        assert!(!wire_out.is_empty());

        let decoded = PushRequest::decode(&wire_out[..]).expect("Valid Protobuf PushRequest");
        assert_eq!(decoded.streams.len(), 2);

        let s0 = &decoded.streams[0];
        assert_eq!(
            s0.labels,
            "{service_name=\"my-service\",protocol=\"http\",env=\"staging\"}"
        );
        assert_eq!(s0.entries.len(), 1);
        let e0 = &s0.entries[0];
        assert_eq!(e0.timestamp.as_ref().unwrap().seconds, 1_710_000_001);
        assert_eq!(e0.timestamp.as_ref().unwrap().nanos, 123_456_789);
        assert!(
            e0.line
                .contains("level=info request_id=17bb23f0e8e19715aaaabbbbccccdddd")
        );
        assert!(e0.line.contains("status_code=200 reason=ok"));
        assert!(e0.line.contains("client=192.168.1.10"));

        let s1 = &decoded.streams[1];
        assert_eq!(
            s1.labels,
            "{service_name=\"my-service\",protocol=\"grpc\",env=\"staging\"}"
        );
        assert_eq!(s1.entries.len(), 1);
        let e1 = &s1.entries[0];
        assert_eq!(e1.timestamp.as_ref().unwrap().seconds, 1_710_000_002);
        assert_eq!(e1.timestamp.as_ref().unwrap().nanos, 987_654_321);
        assert!(
            e1.line
                .contains("level=warn request_id=17bb23f157fefcb11111222233334444")
        );
        assert!(e1.line.contains("client=::1"));
        assert!(!e1.line.contains("internal_code="));
        assert!(e1.line.contains("status_code=07 reason=ok"));
    }
}
