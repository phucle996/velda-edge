use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RdmaTransportType {
    InfiniBand,
    RoceV2,
    RoceV1,
    Iwarp,
    Efa,
    Unknown,
}

impl RdmaTransportType {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::InfiniBand => "InfiniBand",
            Self::RoceV2 => "RoCE v2",
            Self::RoceV1 => "RoCE v1",
            Self::Iwarp => "iWARP",
            Self::Efa => "AWS EFA",
            Self::Unknown => "Unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RdmaVendor {
    Mellanox,
    Intel,
    Broadcom,
    Amazon,
    Other(u16),
    Unknown,
}

impl RdmaVendor {
    pub const fn from_pci_vendor_id(id: u16) -> Self {
        match id {
            0x15b3 => Self::Mellanox,
            0x8086 => Self::Intel,
            0x14e4 => Self::Broadcom,
            0x1d0f => Self::Amazon,
            other => Self::Other(other),
        }
    }

    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Mellanox => "NVIDIA/Mellanox",
            Self::Intel => "Intel",
            Self::Broadcom => "Broadcom",
            Self::Amazon => "Amazon AWS",
            Self::Other(_) => "Other",
            Self::Unknown => "Unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RdmaProfile {
    pub is_available: bool,
    pub transport: RdmaTransportType,
    pub vendor: RdmaVendor,
    pub device_count: u8,
    pub active_ports: u8,
    pub numa_node: i32,
    pub max_rate_gbps: u16,
    pub reason: &'static str,
}

impl RdmaProfile {
    pub const fn none(reason: &'static str) -> Self {
        Self {
            is_available: false,
            transport: RdmaTransportType::Unknown,
            vendor: RdmaVendor::Unknown,
            device_count: 0,
            active_ports: 0,
            numa_node: -1,
            max_rate_gbps: 0,
            reason,
        }
    }

    pub fn display_summary(&self) -> String {
        if !self.is_available {
            return "None (Standard Sockets)".to_string();
        }
        let mut s = String::with_capacity(64);
        s.push_str(self.transport.as_str());

        let mut details = Vec::new();
        if self.max_rate_gbps > 0 {
            details.push(format!("{} Gbps", self.max_rate_gbps));
        }
        if self.numa_node >= 0 {
            details.push(format!("NUMA {}", self.numa_node));
        }
        if self.vendor != RdmaVendor::Unknown {
            details.push(self.vendor.as_str().to_string());
        }

        if !details.is_empty() {
            s.push_str(" (");
            s.push_str(&details.join(", "));
            s.push(')');
        }
        s
    }
}

pub fn probe_rdma() -> RdmaProfile {
    if let Ok(val) = std::env::var("VELDA_RDMA") {
        let v = val.trim().to_ascii_lowercase();
        if matches!(v.as_str(), "disabled" | "0" | "false" | "off" | "none") {
            return RdmaProfile::none("disabled via VELDA_RDMA environment variable");
        }
    }
    if let Ok(sysfs_path) = std::env::var("VELDA_RDMA_SYSFS") {
        return probe_rdma_from(Path::new(&sysfs_path));
    }
    probe_rdma_from(Path::new("/sys/class/infiniband"))
}

pub fn probe_rdma_from(sysfs_infiniband: &Path) -> RdmaProfile {
    if !sysfs_infiniband.exists() {
        return RdmaProfile::none("no /sys/class/infiniband directory found");
    }
    let Ok(entries) = std::fs::read_dir(sysfs_infiniband) else {
        return RdmaProfile::none("cannot read /sys/class/infiniband directory");
    };

    let mut device_count = 0u8;
    let mut total_active_ports = 0u8;
    let mut best_transport = RdmaTransportType::Unknown;
    let mut best_vendor = RdmaVendor::Unknown;
    let mut best_numa = -1i32;
    let mut max_rate = 0u16;

    for entry in entries.flatten() {
        let dev_path = entry.path();
        if !dev_path.is_dir() {
            continue;
        }
        device_count = device_count.saturating_add(1);

        let vendor = read_trim_file(&dev_path.join("device/vendor"))
            .and_then(|v| parse_hex_u16(&v))
            .map(RdmaVendor::from_pci_vendor_id)
            .unwrap_or(RdmaVendor::Unknown);

        let numa = read_trim_file(&dev_path.join("device/numa_node"))
            .and_then(|n| n.parse::<i32>().ok())
            .unwrap_or(-1);

        let node_type = read_trim_file(&dev_path.join("node_type")).unwrap_or_default();
        let is_efa =
            vendor == RdmaVendor::Amazon || node_type.contains("EFA") || node_type.starts_with('6');

        let Ok(port_entries) = std::fs::read_dir(dev_path.join("ports")) else {
            continue;
        };
        for port_entry in port_entries.flatten() {
            let port_path = port_entry.path();
            if !port_path.is_dir() {
                continue;
            }

            let state_str = read_trim_file(&port_path.join("state")).unwrap_or_default();
            if !state_str.starts_with('4') && !state_str.contains("ACTIVE") {
                continue;
            }

            total_active_ports = total_active_ports.saturating_add(1);

            let rate_gbps = read_trim_file(&port_path.join("rate"))
                .and_then(|r| parse_rate_gbps(&r))
                .unwrap_or(0);
            if rate_gbps > max_rate {
                max_rate = rate_gbps;
            }

            let transport = if is_efa {
                RdmaTransportType::Efa
            } else {
                let link_layer = read_trim_file(&port_path.join("link_layer")).unwrap_or_default();
                if link_layer.eq_ignore_ascii_case("infiniband") {
                    RdmaTransportType::InfiniBand
                } else if link_layer.eq_ignore_ascii_case("ethernet") {
                    classify_roce_or_iwarp(&port_path)
                } else {
                    RdmaTransportType::Unknown
                }
            };

            if (best_transport == RdmaTransportType::Unknown
                && transport != RdmaTransportType::Unknown)
                || (transport == RdmaTransportType::InfiniBand
                    && best_transport != RdmaTransportType::InfiniBand)
            {
                best_transport = transport;
                best_vendor = vendor;
                best_numa = numa;
            }
        }
    }

    if total_active_ports == 0 || best_transport == RdmaTransportType::Unknown {
        if device_count > 0 {
            return RdmaProfile {
                is_available: false,
                transport: best_transport,
                vendor: best_vendor,
                device_count,
                active_ports: 0,
                numa_node: best_numa,
                max_rate_gbps: max_rate,
                reason: "RDMA devices registered in sysfs but no active link ports",
            };
        }
        return RdmaProfile::none("no active RDMA devices found in sysfs");
    }

    RdmaProfile {
        is_available: true,
        transport: best_transport,
        vendor: best_vendor,
        device_count,
        active_ports: total_active_ports,
        numa_node: best_numa,
        max_rate_gbps: max_rate,
        reason: "hardware RDMA verified active",
    }
}

fn classify_roce_or_iwarp(port_path: &Path) -> RdmaTransportType {
    let Ok(entries) = std::fs::read_dir(port_path.join("gid_attrs/types")) else {
        return RdmaTransportType::RoceV2;
    };

    let mut has_roce_v1 = false;
    let mut has_iwarp = false;

    for entry in entries.flatten() {
        let Some(content) = read_trim_file(&entry.path()) else {
            continue;
        };
        if content.contains("RoCE v2") {
            return RdmaTransportType::RoceV2;
        }
        if content.contains("RoCE v1") || content.contains("IB/RoCE v1") {
            has_roce_v1 = true;
        }
        if content.contains("iWARP") {
            has_iwarp = true;
        }
    }

    if has_roce_v1 {
        return RdmaTransportType::RoceV1;
    }
    if has_iwarp {
        return RdmaTransportType::Iwarp;
    }
    RdmaTransportType::RoceV2
}

#[inline]
fn read_trim_file(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

#[inline]
fn parse_hex_u16(s: &str) -> Option<u16> {
    let s = s.trim();
    let hex = s
        .strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .unwrap_or(s);
    u16::from_str_radix(hex, 16).ok()
}

#[inline]
fn parse_rate_gbps(s: &str) -> Option<u16> {
    s.split_whitespace().next()?.parse::<u16>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn rdma_missing_dir() {
        let profile = probe_rdma_from(Path::new("/sys/class/definitely_not_existing_infiniband"));
        assert!(!profile.is_available);
        assert_eq!(profile.transport, RdmaTransportType::Unknown);
        assert_eq!(profile.display_summary(), "None (Standard Sockets)");
    }

    #[test]
    fn parse_hex() {
        assert_eq!(parse_hex_u16("0x15b3"), Some(0x15b3));
        assert_eq!(parse_hex_u16("0X8086"), Some(0x8086));
        assert_eq!(parse_hex_u16("14e4"), Some(0x14e4));
        assert_eq!(parse_hex_u16("invalid"), None);
    }

    #[test]
    fn parse_rate() {
        assert_eq!(parse_rate_gbps("100 Gb/sec (4X EDR)"), Some(100));
        assert_eq!(parse_rate_gbps("200 Gb/sec (4X HDR)"), Some(200));
        assert_eq!(parse_rate_gbps("400 Gb/sec (4X NDR)"), Some(400));
        assert_eq!(parse_rate_gbps("25 Gb/sec"), Some(25));
        assert_eq!(parse_rate_gbps(""), None);
    }

    #[test]
    fn mock_rocev2() {
        let test_dir =
            std::env::temp_dir().join(format!("velda_rdma_mock_mellanox_{}", std::process::id()));
        let _ = fs::remove_dir_all(&test_dir);

        let dev_dir = test_dir.join("mlx5_0");
        let port_dir = dev_dir.join("ports/1");
        let gid_dir = port_dir.join("gid_attrs/types");
        fs::create_dir_all(&gid_dir).unwrap();
        fs::create_dir_all(dev_dir.join("device")).unwrap();

        fs::write(dev_dir.join("device/vendor"), "0x15b3\n").unwrap();
        fs::write(dev_dir.join("device/numa_node"), "0\n").unwrap();
        fs::write(dev_dir.join("node_type"), "1: CA\n").unwrap();
        fs::write(port_dir.join("state"), "4: ACTIVE\n").unwrap();
        fs::write(port_dir.join("link_layer"), "Ethernet\n").unwrap();
        fs::write(port_dir.join("rate"), "100 Gb/sec (4X EDR)\n").unwrap();
        fs::write(gid_dir.join("0"), "RoCE v2\n").unwrap();

        let profile = probe_rdma_from(&test_dir);
        assert!(profile.is_available);
        assert_eq!(profile.transport, RdmaTransportType::RoceV2);
        assert_eq!(profile.vendor, RdmaVendor::Mellanox);
        assert_eq!(profile.numa_node, 0);
        assert_eq!(profile.max_rate_gbps, 100);
        assert_eq!(profile.active_ports, 1);
        assert_eq!(profile.device_count, 1);
        assert_eq!(
            profile.display_summary(),
            "RoCE v2 (100 Gbps, NUMA 0, NVIDIA/Mellanox)"
        );

        let _ = fs::remove_dir_all(&test_dir);
    }

    #[test]
    fn mock_infiniband() {
        let test_dir =
            std::env::temp_dir().join(format!("velda_rdma_mock_ib_{}", std::process::id()));
        let _ = fs::remove_dir_all(&test_dir);

        let dev_dir = test_dir.join("mlx5_0");
        let port_dir = dev_dir.join("ports/1");
        fs::create_dir_all(&port_dir).unwrap();
        fs::create_dir_all(dev_dir.join("device")).unwrap();

        fs::write(dev_dir.join("device/vendor"), "0x15b3\n").unwrap();
        fs::write(dev_dir.join("device/numa_node"), "1\n").unwrap();
        fs::write(port_dir.join("state"), "4: ACTIVE\n").unwrap();
        fs::write(port_dir.join("link_layer"), "InfiniBand\n").unwrap();
        fs::write(port_dir.join("rate"), "400 Gb/sec (4X NDR)\n").unwrap();

        let profile = probe_rdma_from(&test_dir);
        assert!(profile.is_available);
        assert_eq!(profile.transport, RdmaTransportType::InfiniBand);
        assert_eq!(profile.vendor, RdmaVendor::Mellanox);
        assert_eq!(profile.numa_node, 1);
        assert_eq!(profile.max_rate_gbps, 400);
        assert_eq!(
            profile.display_summary(),
            "InfiniBand (400 Gbps, NUMA 1, NVIDIA/Mellanox)"
        );

        let _ = fs::remove_dir_all(&test_dir);
    }

    #[test]
    fn mock_efa() {
        let test_dir =
            std::env::temp_dir().join(format!("velda_rdma_mock_efa_{}", std::process::id()));
        let _ = fs::remove_dir_all(&test_dir);

        let dev_dir = test_dir.join("efa0");
        let port_dir = dev_dir.join("ports/1");
        fs::create_dir_all(&port_dir).unwrap();
        fs::create_dir_all(dev_dir.join("device")).unwrap();

        fs::write(dev_dir.join("device/vendor"), "0x1d0f\n").unwrap();
        fs::write(dev_dir.join("node_type"), "6: EFA\n").unwrap();
        fs::write(port_dir.join("state"), "4: ACTIVE\n").unwrap();
        fs::write(port_dir.join("rate"), "100 Gb/sec\n").unwrap();

        let profile = probe_rdma_from(&test_dir);
        assert!(profile.is_available);
        assert_eq!(profile.transport, RdmaTransportType::Efa);
        assert_eq!(profile.vendor, RdmaVendor::Amazon);
        assert_eq!(profile.max_rate_gbps, 100);

        let _ = fs::remove_dir_all(&test_dir);
    }

    #[test]
    fn mock_down_port() {
        let test_dir =
            std::env::temp_dir().join(format!("velda_rdma_mock_down_{}", std::process::id()));
        let _ = fs::remove_dir_all(&test_dir);

        let dev_dir = test_dir.join("mlx5_0");
        let port_dir = dev_dir.join("ports/1");
        fs::create_dir_all(&port_dir).unwrap();
        fs::write(port_dir.join("state"), "2: DOWN\n").unwrap();

        let profile = probe_rdma_from(&test_dir);
        assert!(!profile.is_available);
        assert_eq!(profile.active_ports, 0);

        let _ = fs::remove_dir_all(&test_dir);
    }
}
