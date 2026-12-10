use velda_core::lut::{HttpMethod, PipeKind, Reason, UaFamily, UaOs, WireProtocol};

pub const RECORD_KIND_REQUEST: u8 = 0;
pub const RECORD_KIND_CONTAINER_SPAN: u8 = 1;

#[repr(C, align(64))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TelemetryRecord {
    pub request_id: u64,
    pub duration_ns: u64,
    pub peer_ip: u128,
    pub ingress_time_nanos: u64,
    pub bytes_rx: u32,
    pub bytes_tx: u32,
    pub upstream_ip: u32,
    pub upstream_port: u16,
    pub status_code: u16,
    pub route_id: u16,
    pub upstream_id: u16,
    pub method: HttpMethod,
    pub pipe: PipeKind,
    pub reason: Reason,
    pub record_kind: u8,
    pub ua_major_version: u16,
    pub rpc_msgs_or_flags: u16,
    pub ua_family: UaFamily,
    pub ua_os: UaOs,
    pub url_len: u16,
    pub url_bytes: [u8; 184],
}

const _: () = assert!(std::mem::size_of::<TelemetryRecord>() == 256);
const _: () = assert!(std::mem::align_of::<TelemetryRecord>() == 64);
const _: () = assert!(std::mem::offset_of!(TelemetryRecord, duration_ns) == 8);
const _: () = assert!(std::mem::offset_of!(TelemetryRecord, peer_ip) == 16);
const _: () = assert!(std::mem::offset_of!(TelemetryRecord, ingress_time_nanos) == 32);
const _: () = assert!(std::mem::offset_of!(TelemetryRecord, bytes_rx) == 40);
const _: () = assert!(std::mem::offset_of!(TelemetryRecord, bytes_tx) == 44);
const _: () = assert!(std::mem::offset_of!(TelemetryRecord, upstream_ip) == 48);
const _: () = assert!(std::mem::offset_of!(TelemetryRecord, upstream_port) == 52);
const _: () = assert!(std::mem::offset_of!(TelemetryRecord, status_code) == 54);
const _: () = assert!(std::mem::offset_of!(TelemetryRecord, route_id) == 56);
const _: () = assert!(std::mem::offset_of!(TelemetryRecord, upstream_id) == 58);
const _: () = assert!(std::mem::offset_of!(TelemetryRecord, method) == 60);
const _: () = assert!(std::mem::offset_of!(TelemetryRecord, pipe) == 61);
const _: () = assert!(std::mem::offset_of!(TelemetryRecord, reason) == 62);
const _: () = assert!(std::mem::offset_of!(TelemetryRecord, record_kind) == 63);
const _: () = assert!(std::mem::offset_of!(TelemetryRecord, ua_major_version) == 64);
const _: () = assert!(std::mem::offset_of!(TelemetryRecord, rpc_msgs_or_flags) == 66);
const _: () = assert!(std::mem::offset_of!(TelemetryRecord, ua_family) == 68);
const _: () = assert!(std::mem::offset_of!(TelemetryRecord, ua_os) == 69);
const _: () = assert!(std::mem::offset_of!(TelemetryRecord, url_len) == 70);
const _: () = assert!(std::mem::offset_of!(TelemetryRecord, url_bytes) == 72);

pub const BATCH_FLAG_HAS_ERRORS: u8 = 1 << 0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TelemetryBatchSummary {
    pub first_ts_ns: u64,
    pub last_ts_ns: u64,
    pub error_count: u32,
    pub payload_bytes: u32,
    pub url_bytes_sum: u32,
    pub flags: u8,
}

impl TelemetryBatchSummary {
    pub fn from_slice(records: &[TelemetryRecord]) -> Self {
        let Some(first) = records.first() else {
            return Self::default();
        };
        let mut error_count: u32 = 0;
        let mut payload_bytes: u32 = 0;
        let mut url_bytes_sum: u32 = 0;
        for rec in records {
            if rec.reason != velda_core::lut::Reason::Ok {
                error_count += 1;
            }
            payload_bytes = payload_bytes.saturating_add(rec.bytes_rx.saturating_add(rec.bytes_tx));
            url_bytes_sum = url_bytes_sum.saturating_add((rec.url_len as u32).min(184));
        }
        Self {
            first_ts_ns: first.ingress_time_nanos,
            last_ts_ns: records
                .last()
                .map_or(first.ingress_time_nanos, |r| r.ingress_time_nanos),
            error_count,
            payload_bytes,
            url_bytes_sum,
            flags: if error_count > 0 {
                BATCH_FLAG_HAS_ERRORS
            } else {
                0
            },
        }
    }
}

impl Default for TelemetryRecord {
    #[inline(always)]
    fn default() -> Self {
        Self::zeroed()
    }
}

impl TelemetryRecord {
    #[inline(always)]
    pub const fn zeroed() -> Self {
        Self {
            request_id: 0,
            duration_ns: 0,
            peer_ip: 0,
            ingress_time_nanos: 0,
            bytes_rx: 0,
            bytes_tx: 0,
            upstream_ip: 0,
            upstream_port: 0,
            status_code: 0,
            route_id: velda_core::UNMATCHED_ROUTE_ID,
            upstream_id: velda_core::UNASSIGNED_UPSTREAM_ID,
            method: HttpMethod::Unknown,
            pipe: PipeKind::BufferedH1H1,
            reason: Reason::Ok,
            record_kind: RECORD_KIND_REQUEST,
            ua_major_version: 0,
            rpc_msgs_or_flags: 0,
            ua_family: UaFamily::None,
            ua_os: UaOs::Unknown,
            url_len: 0,
            url_bytes: [0; 184],
        }
    }

    #[inline(always)]
    pub const fn trace_id_bytes(&self) -> [u8; 16] {
        (((self.ingress_time_nanos as u128) << 64) | (self.request_id as u128)).to_be_bytes()
    }

    #[inline(always)]
    pub const fn span_id_bytes(&self) -> [u8; 8] {
        self.request_id.to_be_bytes()
    }

    #[inline(always)]
    pub const fn is_container_span(&self) -> bool {
        self.record_kind == RECORD_KIND_CONTAINER_SPAN
    }

    #[allow(clippy::too_many_arguments)]
    #[inline]
    pub fn container_span(
        request_id: u64,
        ingress_time_nanos: u64,
        route_id: u16,
        start_ns: u64,
        duration_ns: u64,
        fuel_used: u64,
        host_calls: u32,
        dirty_pages: u32,
        plugin_uid: u32,
        phase: u16,
        action_code: u16,
        trap_code: u16,
        plugin_name: &str,
    ) -> Self {
        let (url_len, url_bytes) = Self::from_url_bytes(plugin_name.as_bytes());
        Self {
            request_id,
            duration_ns,
            peer_ip: ((start_ns as u128) << 64) | (fuel_used as u128),
            ingress_time_nanos,
            bytes_rx: host_calls,
            bytes_tx: dirty_pages,
            upstream_ip: plugin_uid,
            upstream_port: phase,
            status_code: action_code,
            route_id,
            upstream_id: trap_code,
            method: HttpMethod::Unknown,
            pipe: PipeKind::BufferedH1H1,
            reason: if trap_code != 0 {
                Reason::InternalError
            } else {
                Reason::Ok
            },
            record_kind: RECORD_KIND_CONTAINER_SPAN,
            ua_major_version: 0,
            rpc_msgs_or_flags: 0,
            ua_family: UaFamily::None,
            ua_os: UaOs::Unknown,
            url_len,
            url_bytes,
        }
    }

    #[inline(always)]
    pub const fn container_start_ns(&self) -> u64 {
        (self.peer_ip >> 64) as u64
    }

    #[inline(always)]
    pub const fn container_fuel_used(&self) -> u64 {
        self.peer_ip as u64
    }

    #[inline(always)]
    pub const fn container_host_calls(&self) -> u32 {
        self.bytes_rx
    }

    #[inline(always)]
    pub const fn container_dirty_pages(&self) -> u32 {
        self.bytes_tx
    }

    #[inline(always)]
    pub const fn container_plugin_uid(&self) -> u32 {
        self.upstream_ip
    }

    #[inline(always)]
    pub const fn container_phase(&self) -> u16 {
        self.upstream_port
    }

    #[inline(always)]
    pub const fn container_action_code(&self) -> u16 {
        self.status_code
    }

    #[inline(always)]
    pub const fn container_trap_code(&self) -> u16 {
        self.upstream_id
    }

    #[inline(always)]
    pub const fn parent_span_id_bytes(&self) -> [u8; 8] {
        self.request_id.to_be_bytes()
    }

    #[inline(always)]
    pub const fn container_span_id_bytes(&self) -> [u8; 8] {
        let mut x = self.request_id
            ^ self.container_start_ns().rotate_left(17)
            ^ ((self.upstream_ip as u64) << 32)
            ^ ((self.upstream_port as u64) << 48);
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^= x >> 31;
        if x == 0 || x == self.request_id {
            x = x.wrapping_add(1);
        }
        x.to_be_bytes()
    }

    #[inline(always)]
    pub fn url(&self) -> &str {
        if self.url_len == 0 {
            "-"
        } else {
            let len = (self.url_len as usize).min(184);
            std::str::from_utf8(&self.url_bytes[..len]).unwrap_or("-")
        }
    }

    #[inline(always)]
    pub fn set_url(&mut self, url: &str) {
        let b = url.as_bytes();
        let len = b.len().min(184);
        self.url_len = len as u16;
        self.url_bytes[..len].copy_from_slice(&b[..len]);
        if len < 184 {
            self.url_bytes[len..].fill(0);
        }
    }

    #[inline(always)]
    pub fn encode_url(is_tls: bool, host: Option<&str>, path_and_query: &str) -> (u16, [u8; 184]) {
        let mut bytes = [0u8; 184];
        let mut len = 0usize;

        if let Some(h) = host {
            let scheme: &[u8] = if is_tls { b"https://" } else { b"http://" };
            bytes[..scheme.len()].copy_from_slice(scheme);
            len = scheme.len();

            let h_bytes = h.as_bytes();
            let copy_h = h_bytes.len().min(184 - len);
            if copy_h > 0 {
                bytes[len..len + copy_h].copy_from_slice(&h_bytes[..copy_h]);
                len += copy_h;
            }
        }

        let pq_bytes = path_and_query.as_bytes();
        let copy_pq = pq_bytes.len().min(184 - len);
        if copy_pq > 0 {
            bytes[len..len + copy_pq].copy_from_slice(&pq_bytes[..copy_pq]);
            len += copy_pq;
        }

        (len as u16, bytes)
    }

    #[inline(always)]
    pub const fn from_url_bytes(url: &[u8]) -> (u16, [u8; 184]) {
        let len = if url.len() > 184 { 184 } else { url.len() };
        let mut bytes = [0u8; 184];
        let mut i = 0;
        while i < len {
            bytes[i] = url[i];
            i += 1;
        }
        (len as u16, bytes)
    }

    #[inline(always)]
    pub const fn pipe_name(&self) -> &'static str {
        self.pipe.as_str()
    }

    #[inline(always)]
    pub const fn downstream_protocol(&self) -> WireProtocol {
        self.pipe.downstream_protocol()
    }

    #[inline(always)]
    pub const fn upstream_protocol(&self) -> WireProtocol {
        self.pipe.upstream_protocol()
    }

    #[inline(always)]
    pub const fn is_error_status(&self) -> bool {
        if !matches!(self.reason, Reason::Ok) {
            return true;
        }
        match self.downstream_protocol() {
            WireProtocol::H1 | WireProtocol::H2 | WireProtocol::H3 => self.status_code >= 500,
            WireProtocol::GrpcTcp | WireProtocol::GrpcUdp => self.status_code != 0,
            WireProtocol::RawTcp | WireProtocol::RawUdp => false,
        }
    }

    #[inline(always)]
    pub const fn log_level_str(&self) -> &'static str {
        if matches!(
            self.reason,
            Reason::UpstreamError
                | Reason::UpstreamTimeout
                | Reason::InternalError
                | Reason::ServiceUnavailable
        ) {
            return "error";
        }
        match self.downstream_protocol() {
            WireProtocol::H1 | WireProtocol::H2 | WireProtocol::H3 => {
                if self.status_code >= 500 {
                    return "error";
                }
                if self.status_code >= 400 || !matches!(self.reason, Reason::Ok) {
                    return "warn";
                }
                "info"
            }
            WireProtocol::GrpcTcp | WireProtocol::GrpcUdp => match self.status_code {
                0 => {
                    if matches!(self.reason, Reason::Ok) {
                        "info"
                    } else {
                        "warn"
                    }
                }
                2 | 4 | 13 | 14 | 15 => "error",
                _ => "warn",
            },
            WireProtocol::RawTcp | WireProtocol::RawUdp => {
                if matches!(self.reason, Reason::Ok) {
                    "info"
                } else {
                    "warn"
                }
            }
        }
    }

    #[inline(always)]
    pub fn write_status_code_text(&self, out: &mut Vec<u8>) {
        match self.downstream_protocol() {
            WireProtocol::GrpcTcp | WireProtocol::GrpcUdp => {
                let code = self.status_code;
                if code < 100 {
                    out.push(b'0' + (code / 10) as u8);
                    out.push(b'0' + (code % 10) as u8);
                } else {
                    velda_core::lut::decimal::fast_write_u64(out, code as u64);
                }
            }
            _ => {
                velda_core::lut::decimal::fast_write_u64(out, self.status_code as u64);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_layout() {
        assert_eq!(std::mem::size_of::<TelemetryRecord>(), 256);
        assert_eq!(std::mem::align_of::<TelemetryRecord>(), 64);
        assert_eq!(std::mem::offset_of!(TelemetryRecord, upstream_id), 58);
        assert_eq!(std::mem::offset_of!(TelemetryRecord, method), 60);
        assert_eq!(std::mem::offset_of!(TelemetryRecord, url_bytes), 72);

        let mut rec = TelemetryRecord::zeroed();
        rec.ingress_time_nanos = 0x1122_3344_5566_7788;
        rec.request_id = 0x99aa_bbcc_ddee_ff00;
        assert_eq!(
            rec.trace_id_bytes(),
            [
                0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee,
                0xff, 0x00
            ]
        );
        assert_eq!(
            rec.span_id_bytes(),
            [0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff, 0x00]
        );
    }

    #[test]
    fn record_url() {
        let mut rec = TelemetryRecord::zeroed();
        assert_eq!(rec.url(), "-");

        rec.set_url("/api/v1/checkout?user=123");
        assert_eq!(rec.url(), "/api/v1/checkout?user=123");
        assert_eq!(rec.url_len, 25);
    }
}
