use std::net::SocketAddr;

use velda_ingress::{IngressBinding, TcpBinding, UdpBinding};
use velda_sock::{TcpListenerConfig, UdpSocketConfig};
use velda_sync::post_sync::listener::ListenerConfig;

use crate::error::EdgeError;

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

    if config.transport.protocol.eq_ignore_ascii_case("tcp") {
        let mut tcp = TcpBinding::new(&config.id, ip, port_be, config.tls.enabled);
        if let Some(cfg) = tcp_config {
            tcp.config = cfg.clone();
        }
        Ok(IngressBinding::Tcp(tcp))
    } else if config.transport.protocol.eq_ignore_ascii_case("udp") {
        let mut udp = UdpBinding::new(&config.id, ip, port_be, config.tls.enabled);
        if let Some(cfg) = udp_config {
            udp.config = cfg.clone();
        }
        Ok(IngressBinding::Udp(udp))
    } else {
        Err(EdgeError::InvalidConfig {
            detail: format!(
                "unsupported transport protocol '{}' for listener '{}' (must be 'tcp' or 'udp')",
                config.transport.protocol, config.id
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velda_sync::post_sync::listener::{
        ListenerApplicationConfig, ListenerTlsConfig, ListenerTransportConfig,
    };

    fn listener(id: &str, transport: &str, tls: bool) -> ListenerConfig {
        ListenerConfig {
            id: id.into(),
            address: "127.0.0.1:9000".into(),
            transport: ListenerTransportConfig {
                protocol: transport.into(),
            },
            application: ListenerApplicationConfig {
                protocol: "raw".into(),
                version: None,
                streaming: velda_sync::StreamingMode::DISABLED,
            },
            tls: ListenerTlsConfig { enabled: tls },
            http1: None,
            http2: None,
            grpc: None,
            http3: None,
            raw: None,
            telemetry_sampling: None,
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

        assert!(listener_to_binding(&listener("bad", "sctp", false), None, None).is_err());
        assert!(listener_to_binding(&listener(" ", "tcp", false), None, None).is_err());
    }
}
