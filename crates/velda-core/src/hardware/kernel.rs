use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct KernelVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl KernelVersion {
    #[inline]
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }

    #[inline]
    pub const fn is_at_least(&self, req_major: u32, req_minor: u32) -> bool {
        if self.major > req_major {
            true
        } else if self.major == req_major {
            self.minor >= req_minor
        } else {
            false
        }
    }
}

impl fmt::Display for KernelVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KernelProfile {
    pub version: KernelVersion,
    pub rmem_max: Option<u64>,
    pub wmem_max: Option<u64>,
}

impl KernelProfile {
    #[inline]
    pub const fn new(version: KernelVersion) -> Self {
        Self {
            version,
            rmem_max: None,
            wmem_max: None,
        }
    }

    #[inline]
    pub const fn with_socket_buffers(
        mut self,
        rmem_max: Option<u64>,
        wmem_max: Option<u64>,
    ) -> Self {
        self.rmem_max = rmem_max;
        self.wmem_max = wmem_max;
        self
    }

    #[inline]
    pub const fn supports_defer_accept(&self) -> bool {
        self.version.is_at_least(2, 4)
    }

    #[inline]
    pub const fn supports_ip_freebind(&self) -> bool {
        self.version.is_at_least(2, 4)
    }

    #[inline]
    pub const fn supports_quickack(&self) -> bool {
        self.version.is_at_least(2, 4)
    }

    #[inline]
    pub const fn supports_tcp_syncnt(&self) -> bool {
        self.version.is_at_least(2, 4)
    }

    #[inline]
    pub const fn supports_tcp_keepalive_tuning(&self) -> bool {
        self.version.is_at_least(2, 4)
    }

    #[inline]
    pub const fn supports_tcp_user_timeout(&self) -> bool {
        self.version.is_at_least(2, 6)
    }

    #[inline]
    pub const fn supports_so_rxq_ovfl(&self) -> bool {
        self.version.is_at_least(2, 6)
    }

    #[inline]
    pub const fn supports_tcp_fastopen_server(&self) -> bool {
        self.version.is_at_least(3, 7)
    }

    #[inline]
    pub const fn supports_busy_poll(&self) -> bool {
        self.version.is_at_least(3, 11)
    }

    #[inline]
    pub const fn supports_tcp_notsent_lowat(&self) -> bool {
        self.version.is_at_least(3, 12)
    }

    #[inline]
    pub const fn supports_incoming_cpu(&self) -> bool {
        self.version.is_at_least(3, 19)
    }

    #[inline]
    pub const fn supports_ip_bind_address_no_port(&self) -> bool {
        self.version.is_at_least(4, 2)
    }

    #[inline]
    pub const fn supports_so_attach_reuseport_cbpf(&self) -> bool {
        self.version.is_at_least(4, 5)
    }

    #[inline]
    pub const fn supports_bbr(&self) -> bool {
        self.version.is_at_least(4, 9)
    }

    #[inline]
    pub const fn supports_tcp_fastopen_connect(&self) -> bool {
        self.version.is_at_least(4, 11)
    }

    #[inline]
    pub const fn supports_udp_segment(&self) -> bool {
        self.version.is_at_least(4, 18)
    }

    #[inline]
    pub const fn supports_udp_gro(&self) -> bool {
        self.version.is_at_least(5, 0)
    }

    #[inline]
    pub const fn supports_so_prefer_busy_poll(&self) -> bool {
        self.version.is_at_least(5, 11)
    }

    #[inline]
    pub const fn supports_so_txrehash(&self) -> bool {
        self.version.is_at_least(5, 18)
    }

    #[inline]
    pub const fn supports_tcp_microsecond_rto(&self) -> bool {
        self.version.is_at_least(6, 9)
    }

    pub fn is_containerized(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            std::path::Path::new("/.dockerenv").exists()
                || std::path::Path::new("/run/.containerenv").exists()
                || std::fs::read_to_string("/proc/1/cgroup")
                    .map(|s| {
                        s.contains("docker") || s.contains("kubepods") || s.contains("containerd")
                    })
                    .unwrap_or(false)
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }
}

#[inline]
fn parse_version_bytes(bytes: &[u8]) -> KernelVersion {
    let mut split = bytes.split(|&b| b == b'.' || b == b'-');
    let major = split.next().map(parse_ascii_digits).unwrap_or(0);
    let minor = split.next().map(parse_ascii_digits).unwrap_or(0);
    let patch = split.next().map(parse_ascii_digits).unwrap_or(0);
    KernelVersion::new(major, minor, patch)
}

#[inline]
fn parse_ascii_digits(slice: &[u8]) -> u32 {
    let mut acc = 0u32;
    for &b in slice {
        if !b.is_ascii_digit() {
            break;
        }
        acc = acc.saturating_mul(10).saturating_add((b - b'0') as u32);
    }
    acc
}

#[cfg(target_os = "linux")]
#[inline]
fn read_sysctl_u64(path: &str) -> Option<u64> {
    std::fs::read_to_string(path)
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
}

#[cfg(target_os = "linux")]
pub fn probe_kernel() -> KernelProfile {
    let rmem_max = read_sysctl_u64("/proc/sys/net/core/rmem_max");
    let wmem_max = read_sysctl_u64("/proc/sys/net/core/wmem_max");

    let mut uts = std::mem::MaybeUninit::<libc::utsname>::uninit();
    // SAFETY: `uts.as_mut_ptr()` points to valid writable storage for `libc::utsname`.
    let res = unsafe { libc::uname(uts.as_mut_ptr()) };
    if res != 0 {
        return KernelProfile::new(KernelVersion::default())
            .with_socket_buffers(rmem_max, wmem_max);
    }
    // SAFETY: `libc::uname` returned `0`, fully initializing `uts`.
    let uts = unsafe { uts.assume_init() };

    let mut buf = [0u8; 64];
    let mut len = 0;
    while len < 63 && uts.release[len] != 0 {
        buf[len] = uts.release[len] as u8;
        len += 1;
    }

    let version = parse_version_bytes(&buf[..len]);
    KernelProfile::new(version).with_socket_buffers(rmem_max, wmem_max)
}

#[cfg(not(target_os = "linux"))]
pub fn probe_kernel() -> KernelProfile {
    KernelProfile::new(KernelVersion::new(0, 0, 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_version() {
        assert_eq!(
            parse_version_bytes(b"6.8.0-45-generic"),
            KernelVersion::new(6, 8, 0)
        );
        assert_eq!(
            parse_version_bytes(b"5.15.12-arch1-1"),
            KernelVersion::new(5, 15, 12)
        );
        assert_eq!(parse_version_bytes(b"5.19.0"), KernelVersion::new(5, 19, 0));
        assert_eq!(
            parse_version_bytes(b"invalid-kernel"),
            KernelVersion::new(0, 0, 0)
        );
    }

    #[test]
    fn version_is_at_least() {
        let v_old = KernelVersion::new(5, 15, 0);
        assert!(!v_old.is_at_least(5, 19));
        assert!(v_old.is_at_least(5, 10));

        assert!(KernelVersion::new(5, 19, 0).is_at_least(5, 19));

        let v_new = KernelVersion::new(6, 8, 0);
        assert!(v_new.is_at_least(5, 19));
        assert!(v_new.is_at_least(6, 0));
        assert!(!v_new.is_at_least(6, 9));
    }

    #[test]
    fn probe_kernel_valid() {
        let profile = probe_kernel();
        #[cfg(target_os = "linux")]
        assert!(profile.version.major >= 2);
        #[cfg(not(target_os = "linux"))]
        assert_eq!(profile.version, KernelVersion::new(0, 0, 0));
    }
}
