use std::fmt;
use std::sync::RwLock;

pub const ALPN_NONE: u8 = 0xFF;
pub const SNI_NONE: u32 = 0xFFFF_FFFF;

pub const PROTO_TCP: u8 = 0;
pub const PROTO_HTTP1: u8 = 1;
pub const PROTO_HTTP2: u8 = 2;
pub const PROTO_HTTP3: u8 = 3;
pub const PROTO_GRPC: u8 = 4;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompactPoolKey {
    pub ip_hi: u64,
    pub ip_lo: u64,
    pub port_be: u16,
    pub proto_id: u8,
    pub alpn_id: u8,
    pub sni_id: u32,
}

const _: () = assert!(std::mem::size_of::<CompactPoolKey>() == 24);
const _: () = assert!(std::mem::align_of::<CompactPoolKey>() == 8);

impl CompactPoolKey {
    #[inline]
    pub const fn tcp(target_ip: u128, target_port_be: u16) -> Self {
        Self::new(target_ip, target_port_be, PROTO_TCP, SNI_NONE, ALPN_NONE)
    }

    #[inline]
    pub const fn http1(target_ip: u128, target_port_be: u16) -> Self {
        Self::new(target_ip, target_port_be, PROTO_HTTP1, SNI_NONE, ALPN_NONE)
    }

    #[inline]
    pub const fn new(
        target_ip: u128,
        target_port_be: u16,
        proto_id: u8,
        sni_id: u32,
        alpn_id: u8,
    ) -> Self {
        Self {
            ip_hi: (target_ip >> 64) as u64,
            ip_lo: target_ip as u64,
            port_be: target_port_be,
            proto_id,
            alpn_id,
            sni_id,
        }
    }

    #[inline]
    pub const fn target_ip(&self) -> u128 {
        ((self.ip_hi as u128) << 64) | (self.ip_lo as u128)
    }

    #[inline]
    pub const fn with_sni_id(mut self, sni_id: u32) -> Self {
        self.sni_id = sni_id;
        self
    }

    #[inline]
    pub const fn with_alpn_id(mut self, alpn_id: u8) -> Self {
        self.alpn_id = alpn_id;
        self
    }
}

impl fmt::Display for CompactPoolKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ip = self.target_ip();
        let (buf, len) = velda_core::lut::ip::format_ip_bytes(ip);
        let ip_str = std::str::from_utf8(&buf[..len]).unwrap_or("invalid-ip");
        let port = u16::from_be(self.port_be);
        let proto = match self.proto_id {
            PROTO_TCP => "tcp",
            PROTO_HTTP1 => "http1",
            PROTO_HTTP2 => "http2",
            PROTO_HTTP3 => "http3",
            PROTO_GRPC => "grpc",
            _ => "other",
        };
        if velda_core::lut::ip::is_v4_u128(ip) {
            write!(
                f,
                "{ip_str}:{port} [{proto}] (sni_id={:#x}, alpn_id={:#x})",
                self.sni_id, self.alpn_id
            )
        } else {
            write!(
                f,
                "[{ip_str}]:{port} [{proto}] (sni_id={:#x}, alpn_id={:#x})",
                self.sni_id, self.alpn_id
            )
        }
    }
}

#[derive(Debug, Default)]
pub struct TlsStringArena {
    snis: RwLock<Vec<Box<str>>>,
    alpns: RwLock<Vec<Box<str>>>,
}

fn intern_str(table: &RwLock<Vec<Box<str>>>, value: &str, max: usize, kind: &str) -> usize {
    {
        let guard = table.read().unwrap_or_else(|e| e.into_inner());
        if let Some(pos) = guard.iter().position(|item| item.as_ref() == value) {
            return pos;
        }
    }
    let mut guard = table.write().unwrap_or_else(|e| e.into_inner());
    if let Some(pos) = guard.iter().position(|item| item.as_ref() == value) {
        return pos;
    }
    let idx = guard.len();
    assert!(idx < max, "TlsStringArena {kind} capacity exceeded");
    guard.push(value.into());
    idx
}

impl TlsStringArena {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn intern_sni(&self, sni: Option<&str>) -> u32 {
        let Some(s) = sni.filter(|v| !v.is_empty()) else {
            return SNI_NONE;
        };
        intern_str(&self.snis, s, SNI_NONE as usize, "SNI") as u32
    }

    pub fn intern_alpn(&self, alpn: Option<&str>) -> u8 {
        let Some(s) = alpn.filter(|v| !v.is_empty()) else {
            return ALPN_NONE;
        };
        intern_str(&self.alpns, s, ALPN_NONE as usize, "ALPN") as u8
    }

    pub fn resolve_sni(&self, id: u32) -> Option<String> {
        if id == SNI_NONE {
            return None;
        }
        let guard = self.snis.read().unwrap_or_else(|e| e.into_inner());
        guard.get(id as usize).map(|s| s.to_string())
    }

    pub fn resolve_alpn(&self, id: u8) -> Option<String> {
        if id == ALPN_NONE {
            return None;
        }
        let guard = self.alpns.read().unwrap_or_else(|e| e.into_inner());
        guard.get(id as usize).map(|s| s.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velda_core::lut::ip::v4_to_u128;

    #[test]
    fn compact_key_layout() {
        assert_eq!(std::mem::size_of::<CompactPoolKey>(), 24);
        assert_eq!(4096 / std::mem::size_of::<CompactPoolKey>(), 170);

        let ip = v4_to_u128(0x0a000001);
        let k1 = CompactPoolKey::tcp(ip, 8080u16.to_be());
        assert_eq!(k1.target_ip(), ip);
        assert_eq!(k1.sni_id, SNI_NONE);
        assert_eq!(k1.alpn_id, ALPN_NONE);
        assert_eq!(k1.proto_id, PROTO_TCP);
    }

    #[test]
    fn tls_arena_intern() {
        let arena = TlsStringArena::new();
        assert_eq!(arena.intern_sni(None), SNI_NONE);
        assert_eq!(arena.intern_sni(Some("")), SNI_NONE);
        assert_eq!(arena.intern_alpn(None), ALPN_NONE);

        let s1 = arena.intern_sni(Some("api.velda.internal"));
        let s2 = arena.intern_sni(Some("api.velda.internal"));
        let s3 = arena.intern_sni(Some("db.velda.internal"));
        assert_eq!(s1, s2);
        assert_ne!(s1, s3);
        assert_eq!(arena.resolve_sni(s1).as_deref(), Some("api.velda.internal"));
        assert_eq!(arena.resolve_sni(SNI_NONE), None);

        let a1 = arena.intern_alpn(Some("h2"));
        let a2 = arena.intern_alpn(Some("http/1.1"));
        assert_ne!(a1, a2);
        assert_eq!(arena.resolve_alpn(a1).as_deref(), Some("h2"));
        assert_eq!(arena.resolve_alpn(ALPN_NONE), None);
    }
}
