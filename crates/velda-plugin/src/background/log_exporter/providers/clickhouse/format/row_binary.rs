use velda_core::lut::ip::{fast_write_ip_ptr, fast_write_ipv4_ptr};
use velda_observability::{TelemetryBatch, TelemetryRecord};

const MAX_ROW_BYTES: usize = 512;

// SAFETY: Caller must ensure ptr has at least 10 writable bytes for a usize LEB128 varint.
#[inline(always)]
unsafe fn write_leb128_varint_ptr(mut ptr: *mut u8, mut value: usize) -> usize {
    // SAFETY: Guaranteed by caller precondition (at most 10 bytes written).
    unsafe {
        let start = ptr;
        while value >= 0x80 {
            *ptr = (value as u8 & 0x7F) | 0x80;
            ptr = ptr.add(1);
            value >>= 7;
        }
        *ptr = value as u8;
        ptr = ptr.add(1);
        ptr as usize - start as usize
    }
}

// SAFETY: Caller must ensure s.len() < 128 and ptr has at least 1 + s.len() writable bytes.
#[inline(always)]
unsafe fn write_fixed_str_ptr(ptr: *mut u8, s: &[u8]) -> usize {
    // SAFETY: Guaranteed by caller precondition.
    unsafe {
        *ptr = s.len() as u8;
        core::ptr::copy_nonoverlapping(s.as_ptr(), ptr.add(1), s.len());
        1 + s.len()
    }
}

#[inline(never)]
pub(crate) fn format_row_binary(batches: &[TelemetryBatch], out: &mut Vec<u8>) -> usize {
    let total_recs: usize = batches.iter().map(|b| b.len()).sum();
    out.reserve(total_recs * 256);
    let mut serialized_count = 0;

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

            serialized_count += 1;

            out.reserve(MAX_ROW_BYTES);

            // SAFETY: out has at least MAX_ROW_BYTES (512) spare capacity, exceeding the maximum binary row size.
            unsafe {
                let base_ptr = out.as_mut_ptr();
                let mut ptr = base_ptr.add(out.len());

                core::ptr::write_unaligned(ptr as *mut u64, rec.ingress_time_nanos.to_le());
                ptr = ptr.add(8);

                core::ptr::write_unaligned(ptr as *mut u64, rec.request_id.to_le());
                ptr = ptr.add(8);

                core::ptr::write_unaligned(ptr as *mut u64, rec.duration_ns.to_le());
                ptr = ptr.add(8);

                let ip_len = fast_write_ip_ptr(ptr.add(1), rec.peer_ip);
                *ptr = ip_len as u8;
                ptr = ptr.add(1 + ip_len);

                if rec.upstream_ip != 0 {
                    let up_len = fast_write_ipv4_ptr(ptr.add(1), rec.upstream_ip);
                    *ptr = up_len as u8;
                    ptr = ptr.add(1 + up_len);
                } else {
                    core::ptr::copy_nonoverlapping(b"\x04none".as_ptr(), ptr, 5);
                    ptr = ptr.add(5);
                }

                let port_route = (rec.upstream_port as u32) | ((rec.route_id as u32) << 16);
                core::ptr::write_unaligned(ptr as *mut u32, port_route.to_le());
                ptr = ptr.add(4);

                ptr = ptr.add(write_fixed_str_ptr(ptr, rec.pipe.as_bytes()));

                ptr = ptr.add(write_fixed_str_ptr(ptr, rec.method.as_bytes()));

                let url = rec.url().as_bytes();
                let v_len = write_leb128_varint_ptr(ptr, url.len());
                ptr = ptr.add(v_len);
                core::ptr::copy_nonoverlapping(url.as_ptr(), ptr, url.len());
                ptr = ptr.add(url.len());

                let bytes_rx_tx = (rec.bytes_rx as u64) | ((rec.bytes_tx as u64) << 32);
                core::ptr::write_unaligned(ptr as *mut u64, bytes_rx_tx.to_le());
                ptr = ptr.add(8);

                core::ptr::write_unaligned(ptr as *mut u16, rec.status_code.to_le());
                ptr = ptr.add(2);

                ptr = ptr.add(write_fixed_str_ptr(ptr, rec.reason.as_bytes()));

                ptr = ptr.add(write_fixed_str_ptr(ptr, rec.ua_family.as_bytes()));

                ptr = ptr.add(write_fixed_str_ptr(ptr, rec.ua_os.as_bytes()));

                out.set_len(ptr as usize - base_ptr as usize);
            }
        }
    }

    serialized_count
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use velda_core::{HttpMethod, PipeKind, Reason, UaFamily, UaOs};
    use velda_observability::TelemetryRecord;

    fn make_test_record() -> TelemetryRecord {
        let mut rec = TelemetryRecord::zeroed();
        rec.ingress_time_nanos = 1_732_011_000_123_456_789;
        rec.request_id = 987654321;
        rec.duration_ns = 250_000;
        rec.peer_ip = 0x0000_0000_0000_0000_0000_FFFF_C0A8_0164;
        rec.upstream_ip = 0x0A000001;
        rec.upstream_port = 8080;
        rec.route_id = 42;
        rec.pipe = PipeKind::BufferedH1H1;
        rec.method = HttpMethod::Get;
        rec.status_code = 200;
        rec.reason = Reason::Ok;
        rec.ua_family = UaFamily::Curl;
        rec.ua_os = UaOs::Linux;
        rec.bytes_rx = 128;
        rec.bytes_tx = 4096;
        rec.set_url("/api/v1/orders?id=123");
        rec
    }

    #[test]
    fn encode_row_binary() {
        let rec = make_test_record();
        let batch = TelemetryBatch::from_arc(Arc::new([rec]));
        let mut out = Vec::new();

        assert_eq!(format_row_binary(&[batch], &mut out), 1);
        let mut off = 0;

        assert_eq!(
            u64::from_le_bytes(out[off..off + 8].try_into().unwrap()),
            1_732_011_000_123_456_789
        );
        off += 8;
        assert_eq!(
            u64::from_le_bytes(out[off..off + 8].try_into().unwrap()),
            987654321
        );
        off += 8;
        assert_eq!(
            u64::from_le_bytes(out[off..off + 8].try_into().unwrap()),
            250_000
        );
        off += 8;

        let read_str = |buf: &[u8], pos: &mut usize| -> String {
            let len = buf[*pos] as usize;
            *pos += 1;
            let s = std::str::from_utf8(&buf[*pos..*pos + len])
                .unwrap()
                .to_string();
            *pos += len;
            s
        };

        assert_eq!(read_str(&out, &mut off), "192.168.1.100");
        assert_eq!(read_str(&out, &mut off), "10.0.0.1");
        assert_eq!(
            u16::from_le_bytes(out[off..off + 2].try_into().unwrap()),
            8080
        );
        off += 2;
        assert_eq!(
            u16::from_le_bytes(out[off..off + 2].try_into().unwrap()),
            42
        );
        off += 2;
        assert_eq!(read_str(&out, &mut off), PipeKind::BufferedH1H1.as_str());
        assert_eq!(read_str(&out, &mut off), HttpMethod::Get.as_str());
        assert_eq!(read_str(&out, &mut off), "/api/v1/orders?id=123");
        assert_eq!(
            u32::from_le_bytes(out[off..off + 4].try_into().unwrap()),
            128
        );
        off += 4;
        assert_eq!(
            u32::from_le_bytes(out[off..off + 4].try_into().unwrap()),
            4096
        );
        off += 4;
        assert_eq!(
            u16::from_le_bytes(out[off..off + 2].try_into().unwrap()),
            200
        );
        off += 2;
        assert_eq!(read_str(&out, &mut off), Reason::Ok.as_str());
        assert_eq!(read_str(&out, &mut off), UaFamily::Curl.as_str());
        assert_eq!(read_str(&out, &mut off), UaOs::Linux.as_str());
        assert_eq!(off, out.len());
    }
}
