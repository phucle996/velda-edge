use crate::l4::request::L4Request;
use crate::l7::request::L7Request;
use crate::lut::HttpMethod;

pub const UNMATCHED_ROUTE_ID: u16 = u16::MAX;
pub const UNASSIGNED_UPSTREAM_ID: u16 = u16::MAX;
pub const TARGET_KIND_MASK: u16 = 0xC000;
pub const TARGET_INDEX_MASK: u16 = 0x3FFF;
pub const TARGET_KIND_UPSTREAM: u16 = 0x0000;
pub const TARGET_KIND_CONTAINER: u16 = 0x4000;
pub const TARGET_KIND_ETP: u16 = 0x8000;
pub const TARGET_CONTAINER_BIT: u16 = TARGET_KIND_CONTAINER;
pub const MAX_UPSTREAM_TARGETS: usize = 16_384;
pub const MAX_CONTAINER_TARGETS: usize = 16_384;
pub const MAX_ETP_TARGETS: usize = 16_384;

#[inline(always)]
pub const fn target_index(id: u16) -> usize {
    (id & TARGET_INDEX_MASK) as usize
}

#[inline(always)]
pub const fn is_upstream_target(id: u16) -> bool {
    id != UNASSIGNED_UPSTREAM_ID && (id & TARGET_KIND_MASK) == TARGET_KIND_UPSTREAM
}

#[inline(always)]
pub const fn is_container_target(id: u16) -> bool {
    id != UNASSIGNED_UPSTREAM_ID && (id & TARGET_KIND_MASK) == TARGET_KIND_CONTAINER
}

#[inline(always)]
pub const fn is_etp_target(id: u16) -> bool {
    id != UNASSIGNED_UPSTREAM_ID && (id & TARGET_KIND_MASK) == TARGET_KIND_ETP
}

#[inline(always)]
pub const fn upstream_target_id(index: u16) -> u16 {
    TARGET_KIND_UPSTREAM | (index & TARGET_INDEX_MASK)
}

#[inline(always)]
pub const fn container_target_id(index: u16) -> u16 {
    TARGET_KIND_CONTAINER | (index & TARGET_INDEX_MASK)
}

#[inline(always)]
pub const fn etp_target_id(index: u16) -> u16 {
    TARGET_KIND_ETP | (index & TARGET_INDEX_MASK)
}

#[inline(always)]
pub const fn container_target_index(id: u16) -> usize {
    target_index(id)
}

#[inline(always)]
pub const fn etp_target_index(id: u16) -> usize {
    target_index(id)
}

#[inline]
pub const fn fnv1a_hash_32(name: &str) -> u32 {
    let bytes = name.as_bytes();
    let mut hash: u32 = 0x811c_9dc5;
    let mut i = 0;
    while i < bytes.len() {
        hash ^= bytes[i] as u32;
        hash = hash.wrapping_mul(0x0100_0193);
        i += 1;
    }
    hash
}

#[inline]
pub const fn ja4_fingerprint_id_bytes(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut i = 0;
    while i < bytes.len() {
        hash ^= bytes[i] as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
        i += 1;
    }
    if hash == 0 { 1 } else { hash }
}

#[inline]
pub const fn ja4_fingerprint_id(ja4: &str) -> u64 {
    ja4_fingerprint_id_bytes(ja4.as_bytes())
}

#[derive(Debug, Clone)]
pub struct RequestContext {
    pub l4: L4Request,
    pub l7: L7Request,
    pub state: RequestState,
}

impl RequestContext {
    #[inline]
    pub fn new(l4: L4Request, l7: L7Request, request_id: u128) -> Self {
        Self {
            l4,
            l7,
            state: RequestState::new(request_id),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestState {
    pub request_id: u128,
    pub ingress_time_nanos: u64,
    pub ja4: u64,
    pub wire_traits_lo: u32,
    pub client_ip: u128,
    pub route_id: u16,
    pub upstream_id: u16,
    pub tls_traits: u16,
    pub method: HttpMethod,
    pub is_tls: bool,
    pub routed: bool,
    pub upstream_started: bool,
    pub upstream_completed: bool,
    pub wire_traits_hi: u8,
}

const _: () = assert!(std::mem::size_of::<RequestState>() == 64);

impl Default for RequestState {
    #[inline]
    fn default() -> Self {
        Self::new(0)
    }
}

impl RequestState {
    #[inline]
    pub const fn new(request_id: u128) -> Self {
        let ingress_time_nanos = crate::request_id::timestamp_nanos(request_id);
        Self {
            request_id,
            ingress_time_nanos,
            ja4: 0,
            wire_traits_lo: 0,
            client_ip: 0,
            route_id: UNMATCHED_ROUTE_ID,
            upstream_id: UNASSIGNED_UPSTREAM_ID,
            tls_traits: 0,
            method: HttpMethod::Unknown,
            is_tls: false,
            routed: false,
            upstream_started: false,
            upstream_completed: false,
            wire_traits_hi: 0,
        }
    }

    #[inline(always)]
    pub const fn wire_traits(&self) -> u64 {
        (self.wire_traits_lo as u64) | ((self.wire_traits_hi as u64) << 32)
    }

    #[inline(always)]
    pub fn set_wire_traits(&mut self, wire_traits: u64) {
        self.wire_traits_lo = wire_traits as u32;
        self.wire_traits_hi = ((wire_traits >> 32) & 0xFF) as u8;
    }

    #[inline(always)]
    pub fn with_ingress_time(mut self, ingress_time_nanos: u64) -> Self {
        self.ingress_time_nanos = ingress_time_nanos;
        self
    }

    #[inline(always)]
    pub fn ingress_time_sec(&self) -> u64 {
        self.ingress_time_nanos / 1_000_000_000
    }

    #[inline(always)]
    pub const fn with_method(mut self, method: HttpMethod) -> Self {
        self.method = method;
        self
    }

    #[inline(always)]
    pub fn set_method(&mut self, method: HttpMethod) {
        self.method = method;
    }

    #[inline]
    pub fn set_route(&mut self, route_id: u16) {
        self.route_id = route_id;
        self.routed = true;
    }

    #[inline]
    pub fn set_upstream(&mut self, upstream_id: u16) {
        self.upstream_id = upstream_id;
    }
}
