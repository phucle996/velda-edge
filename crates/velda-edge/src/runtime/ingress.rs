use std::net::{Ipv4Addr, SocketAddr};

use velda_ingress::{IngressBinding, TcpBinding, UdpBinding, XdpConfig};
use velda_sock::{TcpListenerConfig, UdpSocketConfig};
use velda_sync::domain::listener::{ListenerConfig, ListenerXdpConfig};
use velda_xdp::{XdpAttachMode, XdpEngineKind, XdpZeroCopyMode};

use crate::error::EdgeError;

fn build_xdp_config(
    listener_id: &str,
    xdp: &ListenerXdpConfig,
    proto: u8,
    port_be: u16,
) -> Result<XdpConfig, EdgeError> {
    let engine_kind = match xdp.engine.as_str() {
        "pass_filter" => XdpEngineKind::PassFilter,
        "af_xdp" => XdpEngineKind::AfXdp,
        other => {
            return Err(EdgeError::InvalidConfig {
                detail: format!("listener '{listener_id}': unsupported xdp.engine '{other}'"),
            });
        }
    };
    let attach_mode = match xdp.attach_mode.as_str() {
        "skb" => XdpAttachMode::Skb,
        "drv" => XdpAttachMode::Drv,
        "hw" => XdpAttachMode::Hw,
        other => {
            return Err(EdgeError::InvalidConfig {
                detail: format!("listener '{listener_id}': unsupported xdp.attach_mode '{other}'"),
            });
        }
    };
    let zero_copy_mode = match xdp.zero_copy_mode.as_str() {
        "copy" => XdpZeroCopyMode::Copy,
        "zero_copy" => XdpZeroCopyMode::ZeroCopy,
        "auto" => XdpZeroCopyMode::Auto,
        other => {
            return Err(EdgeError::InvalidConfig {
                detail: format!(
                    "listener '{listener_id}': unsupported xdp.zero_copy_mode '{other}'"
                ),
            });
        }
    };
    let mut drop_ipv4 = Vec::with_capacity(xdp.drop_ipv4.len());
    for raw in &xdp.drop_ipv4 {
        let ip: Ipv4Addr = raw.parse().map_err(|_| EdgeError::InvalidConfig {
            detail: format!("listener '{listener_id}': invalid xdp.drop_ipv4 '{raw}'"),
        })?;
        drop_ipv4.push(ip);
    }
    let mut cfg = XdpConfig::new(&xdp.interface, 0)
        .with_engine_kind(engine_kind)
        .with_attach_mode(attach_mode)
        .with_zero_copy_mode(zero_copy_mode)
        .with_target(proto, port_be)
        .with_drop_ipv4(drop_ipv4);
    if let Some(fc) = xdp.frame_count {
        cfg = cfg.with_frame_count(fc);
    }
    Ok(cfg)
}

pub(super) fn active_bindings_with_configs(
    listeners: &[ListenerConfig],
    tcp_config: Option<&TcpListenerConfig>,
    udp_config: Option<&UdpSocketConfig>,
) -> Result<Vec<IngressBinding>, EdgeError> {
    let mut bindings = Vec::with_capacity(listeners.len());
    for cfg in listeners {
        let binding = listener_to_binding(cfg, tcp_config, udp_config)?;
        bindings.push(binding);
    }
    Ok(bindings)
}

fn listener_to_binding(
    config: &ListenerConfig,
    tcp_config: Option<&TcpListenerConfig>,
    udp_config: Option<&UdpSocketConfig>,
) -> Result<IngressBinding, EdgeError> {
    if config.id.trim().is_empty() {
        return Err(EdgeError::InvalidConfig {
            detail: "listener ID cannot be empty".to_string(),
        });
    }

    let addr: SocketAddr = config
        .address
        .parse()
        .map_err(|e| EdgeError::InvalidAddress {
            id: config.id.clone(),
            addr: config.address.clone(),
            reason: format!("{e}"),
        })?;

    let (ip, port_be) = velda_sock::socket_addr_to_raw(addr);

    if !config.is_udp() {
        let mut tcp = TcpBinding::new(&config.id, ip, port_be, config.tls.enabled);
        if let Some(cfg) = tcp_config {
            tcp.config = cfg.clone();
        }
        let xdp = config
            .xdp
            .as_ref()
            .map(|x| build_xdp_config(&config.id, x, 6, port_be))
            .transpose()?;
        Ok(IngressBinding::Tcp(tcp).with_xdp(xdp))
    } else {
        let mut udp = UdpBinding::new(&config.id, ip, port_be, config.tls.enabled);
        if let Some(cfg) = udp_config {
            udp.config = cfg.clone();
        }
        let xdp = config
            .xdp
            .as_ref()
            .map(|x| build_xdp_config(&config.id, x, 17, port_be))
            .transpose()?;
        Ok(IngressBinding::Udp(udp).with_xdp(xdp))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velda_sync::domain::listener::{ListenerApplicationConfig, ListenerTlsConfig};

    fn listener(id: &str, proto: &str, tls: bool) -> ListenerConfig {
        ListenerConfig {
            id: id.into(),
            address: "127.0.0.1:9000".into(),
            application: ListenerApplicationConfig {
                protocol: proto.into(),
                streaming: velda_sync::StreamingMode::DISABLED,
            },
            tls: ListenerTlsConfig { enabled: tls },
            http1: None,
            http2: None,
            grpc: None,
            http3: None,
            tcp: None,
            ai: None,
            telemetry_sampling: None,
            xdp: None,
        }
    }

    #[test]
    fn listener_bindings() {
        let tcp = listener_to_binding(&listener("tcp-raw", "tcp", false), None, None).unwrap();
        assert!(tcp.is_tcp());
        assert_eq!(tcp.id(), "tcp-raw");
        assert!(!tcp.tls_enabled());

        let udp = listener_to_binding(&listener("udp-tls", "udp", true), None, None).unwrap();
        assert!(udp.is_udp());
        assert_eq!(udp.id(), "udp-tls");
        assert!(udp.tls_enabled());

        let h3 = listener_to_binding(&listener("h3-quic", "http3", true), None, None).unwrap();
        assert!(h3.is_udp());

        assert!(listener_to_binding(&listener(" ", "tcp", false), None, None).is_err());
    }
}
