use velda_observability::{TelemetryBatch, TelemetryRecord};

const OTLP_SCHEMA_URL: &[u8] = b"https://opentelemetry.io/schemas/1.26.0";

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

#[inline(always)]
fn write_str_attribute(buf: &mut Vec<u8>, field_tag: u8, key_wire_bytes: &[u8], s: &[u8]) {
    let str_val_len = 1 + varint_len(s.len() as u64) + s.len();
    let any_val_len = str_val_len;
    let kv_len = key_wire_bytes.len() + 1 + varint_len(any_val_len as u64) + any_val_len;

    buf.push(field_tag);
    write_varint(buf, kv_len as u64);
    buf.extend_from_slice(key_wire_bytes);
    buf.push(0x12);
    write_varint(buf, any_val_len as u64);
    buf.push(0x0A);
    write_varint(buf, s.len() as u64);
    buf.extend_from_slice(s);
}

const SKELETON_INFO: &[u8] = b"\x10\x09\x1a\x04INFO\x2a\x11\x0a\x0fHTTP access log\x32\x30\x0a\x0arequest_id\x12\x22\x0a\x20";
const SKELETON_WARN: &[u8] = b"\x10\x0d\x1a\x04WARN\x2a\x11\x0a\x0fHTTP access log\x32\x30\x0a\x0arequest_id\x12\x22\x0a\x20";
const SKELETON_ERROR: &[u8] = b"\x10\x11\x1a\x05ERROR\x2a\x11\x0a\x0fHTTP access log\x32\x30\x0a\x0arequest_id\x12\x22\x0a\x20";

const PRE_STATUS_CODE: &[u8] = b"\x32\x00\x0a\x0bstatus_code\x12\x00\x18";
const PRE_DURATION_NS: &[u8] = b"\x32\x00\x0a\x0bduration_ns\x12\x00\x18";
const PRE_RESP_BODY_SIZE: &[u8] = b"\x32\x00\x0a\x17http.response.body.size\x12\x00\x18";
const PRE_REQ_BODY_SIZE: &[u8] = b"\x32\x00\x0a\x16http.request.body.size\x12\x00\x18";
const PRE_ROUTE_ID: &[u8] = b"\x32\x00\x0a\x0evelda.route_id\x12\x00\x18";
const PRE_UA_MAJOR: &[u8] = b"\x32\x00\x0a\x18user_agent.major_version\x12\x00\x18";

const PRE_CLIENT_ADDR: &[u8] = b"\x32\x00\x0a\x0eclient.address\x12\x00\x0a\x00";

const MAX_LOG_RECORD_BYTES: usize = 1024;

// SAFETY: Caller must ensure p has at least 10 writable bytes for a usize varint.
#[inline(always)]
unsafe fn write_varint_ptr(mut p: *mut u8, mut v: usize) -> *mut u8 {
    // SAFETY: Guaranteed by caller precondition (at most 10 bytes written).
    unsafe {
        while v >= 0x80 {
            *p = (v as u8 & 0x7F) | 0x80;
            p = p.add(1);
            v >>= 7;
        }
        *p = v as u8;
        p.add(1)
    }
}

// SAFETY: Caller must ensure p has enough writable capacity for the length-delimited KeyValue attribute (tag + varints + key_wire_bytes + s).
#[inline(always)]
unsafe fn stamp_str_attribute(p: *mut u8, key_wire_bytes: &[u8], s: &[u8]) -> *mut u8 {
    // SAFETY: Guaranteed by caller capacity reservation (MAX_LOG_RECORD_BYTES).
    unsafe {
        let s_len = s.len();
        let any_val_len = 1 + varint_len(s_len as u64) + s_len;
        let kv_len = key_wire_bytes.len() + 1 + varint_len(any_val_len as u64) + any_val_len;

        *p = 0x32;
        let mut cur = write_varint_ptr(p.add(1), kv_len);
        core::ptr::copy_nonoverlapping(key_wire_bytes.as_ptr(), cur, key_wire_bytes.len());
        cur = cur.add(key_wire_bytes.len());
        *cur = 0x12;
        cur = write_varint_ptr(cur.add(1), any_val_len);
        *cur = 0x0A;
        cur = write_varint_ptr(cur.add(1), s_len);
        core::ptr::copy_nonoverlapping(s.as_ptr(), cur, s_len);
        cur.add(s_len)
    }
}

// SAFETY: Caller must ensure prefix.len() >= 4 and p has at least prefix.len() + 10 writable bytes.
#[inline(always)]
unsafe fn stamp_int_attribute(p: *mut u8, prefix: &[u8], val: u64) -> *mut u8 {
    // SAFETY: Guaranteed by caller precondition.
    unsafe {
        core::ptr::copy_nonoverlapping(prefix.as_ptr(), p, prefix.len());
        let kv_len_ptr = p.add(1);
        let any_val_len_ptr = p.add(prefix.len() - 2);
        let val_ptr = p.add(prefix.len());

        let v_len = if val < 0x80 {
            *val_ptr = val as u8;
            1
        } else if val < 0x4000 {
            *val_ptr = (val as u8 & 0x7F) | 0x80;
            *val_ptr.add(1) = (val >> 7) as u8;
            2
        } else {
            let mut v = val;
            let mut count = 0;
            while v >= 0x80 {
                *val_ptr.add(count) = (v as u8 & 0x7F) | 0x80;
                v >>= 7;
                count += 1;
            }
            *val_ptr.add(count) = v as u8;
            count + 1
        };

        *kv_len_ptr = (prefix.len() - 2 + v_len) as u8;
        *any_val_len_ptr = (1 + v_len) as u8;
        val_ptr.add(v_len)
    }
}

// SAFETY: Caller must ensure p has at least PRE_CLIENT_ADDR.len() + 45 writable bytes (max IPv6 string).
#[inline(always)]
unsafe fn stamp_ip_attribute(p: *mut u8, peer_ip: u128) -> *mut u8 {
    // SAFETY: Guaranteed by caller precondition; format_ip_bytes returns ip_len <= 45.
    unsafe {
        core::ptr::copy_nonoverlapping(PRE_CLIENT_ADDR.as_ptr(), p, PRE_CLIENT_ADDR.len());
        let kv_len_ptr = p.add(1);
        let any_val_len_ptr = p.add(19);
        let str_len_ptr = p.add(21);
        let ip_dest = p.add(22);

        let (ip_buf, ip_len) = velda_core::lut::ip::format_ip_bytes(peer_ip);
        core::ptr::copy_nonoverlapping(ip_buf.as_ptr(), ip_dest, ip_len);

        *kv_len_ptr = (20 + ip_len) as u8;
        *any_val_len_ptr = (2 + ip_len) as u8;
        *str_len_ptr = ip_len as u8;
        ip_dest.add(ip_len)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct OtlpProtoWireEnvelope {
    resource_wire: Vec<u8>,
    scope_wire: Vec<u8>,
}

impl OtlpProtoWireEnvelope {
    pub(crate) fn new(service_name: &str) -> Self {
        let mut resource_payload = Vec::new();
        write_str_attribute(
            &mut resource_payload,
            0x0A,
            b"\x0a\x0cservice.name",
            service_name.as_bytes(),
        );
        write_str_attribute(
            &mut resource_payload,
            0x0A,
            b"\x0a\x12telemetry.sdk.name",
            b"velda-edge",
        );
        write_str_attribute(
            &mut resource_payload,
            0x0A,
            b"\x0a\x16telemetry.sdk.language",
            b"rust",
        );

        let mut resource_wire = Vec::new();
        resource_wire.push(0x0A);
        write_varint(&mut resource_wire, resource_payload.len() as u64);
        resource_wire.extend_from_slice(&resource_payload);
        resource_wire.push(0x1A);
        write_varint(&mut resource_wire, OTLP_SCHEMA_URL.len() as u64);
        resource_wire.extend_from_slice(OTLP_SCHEMA_URL);

        let mut scope_payload = Vec::new();
        scope_payload.push(0x0A);
        write_varint(&mut scope_payload, 16);
        scope_payload.extend_from_slice(b"velda.access_log");
        scope_payload.push(0x12);
        write_varint(&mut scope_payload, 5);
        scope_payload.extend_from_slice(b"0.1.0");

        let mut scope_wire = Vec::new();
        scope_wire.push(0x0A);
        write_varint(&mut scope_wire, scope_payload.len() as u64);
        scope_wire.extend_from_slice(&scope_payload);
        scope_wire.push(0x1A);
        write_varint(&mut scope_wire, OTLP_SCHEMA_URL.len() as u64);
        scope_wire.extend_from_slice(OTLP_SCHEMA_URL);

        Self {
            resource_wire,
            scope_wire,
        }
    }

    #[inline(always)]
    fn encode_log_record_wire(&self, rec: &TelemetryRecord, out: &mut Vec<u8>) {
        out.reserve(MAX_LOG_RECORD_BYTES);

        let reason = rec.reason;
        let ts_nano = rec.ingress_time_nanos;
        let req_hi = rec.ingress_time_nanos;
        let req_lo = rec.request_id;

        // SAFETY: out has at least MAX_LOG_RECORD_BYTES (1024) spare bytes, exceeding the worst-case encoded LogRecord (~650 bytes).
        unsafe {
            let base_ptr = out.as_mut_ptr().add(out.len());
            let mut p = base_ptr;

            *p = 0x12;
            let len_ptr = p.add(1);
            p = p.add(3);
            let start_rec = p;

            #[cfg(target_arch = "x86_64")]
            {
                use core::arch::x86_64::*;
                *p = 0x09;
                let ts_vec = _mm_set1_epi64x(ts_nano as i64);
                _mm_storeu_si128(p.add(1) as *mut __m128i, ts_vec);
                *p.add(9) = 0x59;
                _mm_storeu_si64(p.add(10), ts_vec);
                p = p.add(18);
            }
            #[cfg(not(target_arch = "x86_64"))]
            {
                *p = 0x09;
                core::ptr::copy_nonoverlapping(ts_nano.to_le_bytes().as_ptr(), p.add(1), 8);
                *p.add(9) = 0x59;
                core::ptr::copy_nonoverlapping(ts_nano.to_le_bytes().as_ptr(), p.add(10), 8);
                p = p.add(18);
            }

            let skeleton = match rec.log_level_str() {
                "error" => SKELETON_ERROR,
                "warn" => SKELETON_WARN,
                _ => SKELETON_INFO,
            };
            core::ptr::copy_nonoverlapping(skeleton.as_ptr(), p, skeleton.len());
            p = p.add(skeleton.len());

            let hex_bytes = velda_core::request_id::format_hex32_bytes(req_hi, req_lo);
            core::ptr::copy_nonoverlapping(hex_bytes.as_ptr(), p, 32);
            p = p.add(32);

            p = stamp_str_attribute(
                p,
                b"\x0a\x13downstream_protocol",
                rec.downstream_protocol().as_bytes(),
            );
            p = stamp_str_attribute(
                p,
                b"\x0a\x11upstream_protocol",
                rec.upstream_protocol().as_bytes(),
            );

            p = stamp_str_attribute(p, b"\x0a\x13http.request.method", rec.method.as_bytes());

            p = stamp_str_attribute(p, b"\x0a\x03url", rec.url().as_bytes());

            p = stamp_int_attribute(p, PRE_STATUS_CODE, rec.status_code as u64);

            p = stamp_str_attribute(p, b"\x0a\x0cvelda.reason", reason.as_bytes());

            p = stamp_int_attribute(p, PRE_DURATION_NS, rec.duration_ns);

            p = stamp_int_attribute(p, PRE_RESP_BODY_SIZE, rec.bytes_tx as u64);

            p = stamp_int_attribute(p, PRE_REQ_BODY_SIZE, rec.bytes_rx as u64);

            p = stamp_int_attribute(p, PRE_ROUTE_ID, rec.route_id as u64);

            p = stamp_ip_attribute(p, rec.peer_ip);

            p = stamp_str_attribute(p, b"\x0a\x11user_agent.family", rec.ua_family.as_bytes());

            p = stamp_int_attribute(p, PRE_UA_MAJOR, rec.ua_major_version as u64);

            p = stamp_str_attribute(p, b"\x0a\x0duser_agent.os", rec.ua_os.as_bytes());

            let rec_len = p as usize - start_rec as usize;
            *len_ptr = (rec_len as u8 & 0x7F) | 0x80;
            *len_ptr.add(1) = (rec_len >> 7) as u8;

            let written = p as usize - base_ptr as usize;
            out.set_len(out.len() + written);
        }
    }

    #[inline(always)]
    pub(crate) fn format_records_wire(
        &self,
        batches: &[TelemetryBatch],
        records_buf: &mut Vec<u8>,
        out: &mut Vec<u8>,
    ) -> usize {
        records_buf.clear();
        out.clear();

        let total_recs: usize = batches.iter().map(|b| b.len()).sum();
        if total_recs == 0 {
            return 0;
        }

        records_buf.reserve(total_recs * 480);

        let mut encoded = 0usize;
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
                self.encode_log_record_wire(rec, records_buf);
                encoded += 1;
            }
        }
        if encoded == 0 {
            return 0;
        }

        let scope_payload_len = self.scope_wire.len() + records_buf.len();
        let scope_msg_header_len = 1 + varint_len(scope_payload_len as u64);
        let res_payload_len = self.resource_wire.len() + scope_msg_header_len + scope_payload_len;
        let total_root_len = 1 + varint_len(res_payload_len as u64) + res_payload_len;
        out.reserve(total_root_len);

        out.push(0x0A);
        write_varint(out, res_payload_len as u64);
        out.extend_from_slice(&self.resource_wire);
        out.push(0x12);
        write_varint(out, scope_payload_len as u64);
        out.extend_from_slice(&self.scope_wire);
        out.extend_from_slice(records_buf);

        encoded
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use velda_core::{HttpMethod, PipeKind, Reason};

    #[test]
    fn encode_proto() {
        let envelope = OtlpProtoWireEnvelope::new("edge-prod");
        let (fam, os, ver) = velda_core::lut::classify_user_agent(b"curl/8.6.0");

        let mut info = TelemetryRecord::zeroed();
        info.request_id = 0x4bf9_2f35_77b3_4da6;
        info.ingress_time_nanos = 1_710_000_000_000_000_000;
        info.duration_ns = 2500;
        info.peer_ip = velda_core::lut::ip::encode_ip_u128("192.168.1.50".parse().unwrap());
        info.bytes_rx = 100;
        info.bytes_tx = 200;
        info.route_id = 1;
        info.pipe = PipeKind::BufferedH1H1;
        info.status_code = 200;
        info.reason = Reason::Ok;
        info.method = HttpMethod::Get;
        info.ua_family = fam;
        info.ua_os = os;
        info.ua_major_version = ver;

        let mut warn = info;
        warn.reason = Reason::RouteNotFound;

        let mut err = info;
        err.request_id = u64::MAX;
        err.ingress_time_nanos = u64::MAX;
        err.duration_ns = u64::MAX;
        err.peer_ip = 0x2001_0db8_85a3_1234_5678_8a2e_0370_7334;
        err.bytes_rx = u32::MAX;
        err.bytes_tx = u32::MAX;
        err.route_id = u16::MAX;
        err.ua_major_version = u16::MAX;
        err.pipe = PipeKind::ServerStreamGrpcUdpUdp;
        err.reason = Reason::UpstreamError;
        err.method = HttpMethod::Options;
        err.set_url("/a/long/url/path?query=1");

        let mut single = Vec::new();
        envelope.encode_log_record_wire(&err, &mut single);
        assert!(single.len() < MAX_LOG_RECORD_BYTES);

        let batches = vec![TelemetryBatch::from_arc(Arc::from(vec![info, warn, err]))];
        let mut records_buf = Vec::new();
        let mut out = Vec::new();
        assert_eq!(
            envelope.format_records_wire(&batches, &mut records_buf, &mut out),
            3
        );

        let official = <opentelemetry_proto::tonic::collector::logs::v1::ExportLogsServiceRequest as prost_otlp::Message>::decode(&out[..])
            .expect("must decode against official OpenTelemetry proto schema");
        let off_res = official.resource_logs[0].resource.as_ref().unwrap();
        assert_eq!(off_res.attributes[0].key, "service.name");
        let recs = &official.resource_logs[0].scope_logs[0].log_records;
        assert_eq!(recs.len(), 3);
        assert_eq!(
            (recs[0].severity_number, recs[0].severity_text.as_str()),
            (9, "INFO")
        );
        assert_eq!(
            (recs[1].severity_number, recs[1].severity_text.as_str()),
            (13, "WARN")
        );
        assert_eq!(
            (recs[2].severity_number, recs[2].severity_text.as_str()),
            (17, "ERROR")
        );
        assert_eq!(recs[0].attributes.len(), 15);
        assert_eq!(recs[0].time_unix_nano, 1_710_000_000_000_000_000);
    }
}
