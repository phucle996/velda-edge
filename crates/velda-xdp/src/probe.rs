use std::ffi::CString;
use std::fs;
use std::path::Path;

use velda_core::hardware::probe_kernel;

use crate::config::{XdpAttachMode, XdpConfig, XdpEngineKind};
use crate::error::{Result, XdpError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceProfile {
    pub name: String,
    pub ifindex: u32,
    pub driver: Option<String>,
    pub rx_queues: u32,
    pub operstate: String,
    pub mtu: u32,
    pub supports_native_xdp: bool,
    pub supports_hw_offload: bool,
}

const KNOWN_NATIVE_XDP_DRIVERS: &[&str] = &[
    "mlx5_core",
    "mlx4_en",
    "i40e",
    "ixgbe",
    "ice",
    "igb",
    "virtio_net",
    "ena",
    "gve",
    "r8169",
    "bnxt_en",
    "thunder_nic",
    "nfp",
];

const KNOWN_HW_OFFLOAD_DRIVERS: &[&str] = &["nfp"];

pub fn resolve_ifindex(interface: &str) -> Result<u32> {
    let c_name =
        CString::new(interface).map_err(|_| XdpError::InterfaceNotFound(interface.to_string()))?;
    // SAFETY: `c_name` is a valid NUL-terminated C string for the duration of the call.
    let idx = unsafe { libc::if_nametoindex(c_name.as_ptr()) };
    if idx == 0 {
        return Err(XdpError::InterfaceNotFound(interface.to_string()));
    }
    Ok(idx)
}

pub fn probe_interface(interface: &str) -> Result<InterfaceProfile> {
    let ifindex = resolve_ifindex(interface)?;
    let base_path = format!("/sys/class/net/{interface}");
    let path = Path::new(&base_path);

    if !path.exists() {
        return Err(XdpError::InterfaceNotFound(interface.to_string()));
    }

    let operstate = fs::read_to_string(path.join("operstate"))
        .unwrap_or_else(|_| "unknown".to_string())
        .trim()
        .to_string();

    let mtu = fs::read_to_string(path.join("mtu"))
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .unwrap_or(1500);

    let driver = fs::read_link(path.join("device/driver"))
        .ok()
        .and_then(|p| p.file_name().map(|f| f.to_string_lossy().to_string()));

    let mut rx_queues = 0;
    if let Ok(entries) = fs::read_dir(path.join("queues")) {
        for entry in entries.flatten() {
            if let Some(file_name) = entry.file_name().to_str()
                && file_name.starts_with("rx-")
            {
                rx_queues += 1;
            }
        }
    }
    if rx_queues == 0 {
        rx_queues = 1;
    }

    let supports_native_xdp = driver
        .as_deref()
        .is_some_and(|d| KNOWN_NATIVE_XDP_DRIVERS.contains(&d));
    let supports_hw_offload = driver
        .as_deref()
        .is_some_and(|d| KNOWN_HW_OFFLOAD_DRIVERS.contains(&d));

    Ok(InterfaceProfile {
        name: interface.to_string(),
        ifindex,
        driver,
        rx_queues,
        operstate,
        mtu,
        supports_native_xdp,
        supports_hw_offload,
    })
}

pub fn validate_xdp_config(config: &XdpConfig) -> Result<InterfaceProfile> {
    let kernel = probe_kernel();
    if !kernel.version.is_at_least(4, 18) {
        return Err(XdpError::CapabilityMismatch {
            interface: config.interface.clone(),
            required: "Linux Kernel >= 4.18".to_string(),
            actual: format!("Linux {}", kernel.version),
            reason: "AF_XDP sockets require Linux kernel version 4.18 or higher",
        });
    }

    if config.need_wakeup && !kernel.version.is_at_least(5, 4) {
        return Err(XdpError::CapabilityMismatch {
            interface: config.interface.clone(),
            required: "Linux Kernel >= 5.4".to_string(),
            actual: format!("Linux {}", kernel.version),
            reason: "XDP_USE_NEED_WAKEUP optimization requires Linux kernel version 5.4 or higher",
        });
    }

    let profile = probe_interface(&config.interface)?;

    if config.queue_id >= profile.rx_queues && config.interface != "lo" {
        return Err(XdpError::CapabilityMismatch {
            interface: config.interface.clone(),
            required: format!("Queue ID < {}", profile.rx_queues),
            actual: format!("Queue ID {}", config.queue_id),
            reason: "Configured RX queue ID exceeds total available hardware RX queues on the interface",
        });
    }

    match config.attach_mode {
        XdpAttachMode::Skb => {}
        XdpAttachMode::Drv => {
            if config.interface == "lo" {
                return Err(XdpError::DriverNotSupported {
                    interface: config.interface.clone(),
                    driver: "loopback".to_string(),
                    mode: "drv",
                    reason: "Loopback is a synthetic kernel interface without DMA hardware rings. Use Skb mode for loopback testing.",
                });
            }
            if !profile.supports_native_xdp {
                let driver_name = profile
                    .driver
                    .clone()
                    .unwrap_or_else(|| "unknown".to_string());
                return Err(XdpError::DriverNotSupported {
                    interface: config.interface.clone(),
                    driver: driver_name,
                    mode: "drv",
                    reason: "Network interface driver does not implement the ndo_bpf native XDP driver hook",
                });
            }
        }
        XdpAttachMode::Hw => {
            if !profile.supports_hw_offload {
                let driver_name = profile
                    .driver
                    .clone()
                    .unwrap_or_else(|| "unknown".to_string());
                return Err(XdpError::DriverNotSupported {
                    interface: config.interface.clone(),
                    driver: driver_name,
                    mode: "hw",
                    reason: "Network interface lacks SmartNIC hardware offload capability for on-chip eBPF execution",
                });
            }
        }
    }

    if config.zero_copy && config.attach_mode == XdpAttachMode::Skb {
        return Err(XdpError::CapabilityMismatch {
            interface: config.interface.clone(),
            required: "Native driver mode (Drv)".to_string(),
            actual: "Generic SKB mode".to_string(),
            reason: "Zero-copy DMA requires direct NIC driver cooperation (Drv mode) and cannot be enabled on Generic Skb mode",
        });
    }

    if config.engine_kind == XdpEngineKind::Sockmap && !kernel.version.is_at_least(5, 10) {
        return Err(XdpError::CapabilityMismatch {
            interface: config.interface.clone(),
            required: "Linux Kernel >= 5.10".to_string(),
            actual: format!("Linux {}", kernel.version),
            reason: "In-kernel BPF sockmap stream splicing requires Linux kernel version 5.10 or higher for memory safety",
        });
    }

    Ok(profile)
}
