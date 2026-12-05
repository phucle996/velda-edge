use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use velda_core::lut::ip::{is_v4_u128, v4_to_u128, v4itoaddr, v6itoaddr};

use crate::channel::{HardwareChannel, RdmaChannel, RdmaStream};
use crate::config::RdmaConfig;
use crate::error::RdmaError;
use crate::ffi::ibv_gid;
use crate::mock::MockChannel;
use crate::verbs::cq::CompletionQueue;
use crate::verbs::device::RdmaDevice;
use crate::verbs::pd::ProtectionDomain;
use crate::verbs::qp::{QpAddress, QueuePair};

const OOB_MAGIC: &[u8; 4] = b"VRDM";

#[inline]
fn socket_addr_to_u128_port(addr: SocketAddr) -> (u128, u16) {
    match addr {
        SocketAddr::V4(v4) => (v4_to_u128(v4.ip().to_bits()), v4.port().to_be()),
        SocketAddr::V6(v6) => (v6.ip().to_bits(), v6.port().to_be()),
    }
}

fn encode_oob_frame(addr: &QpAddress) -> [u8; 32] {
    let mut buf = [0u8; 32];
    buf[0..4].copy_from_slice(OOB_MAGIC);
    buf[4..8].copy_from_slice(&addr.qpn.to_be_bytes());
    buf[8..12].copy_from_slice(&addr.psn.to_be_bytes());
    buf[12..14].copy_from_slice(&addr.lid.to_be_bytes());
    buf[16..32].copy_from_slice(&addr.gid.raw);
    buf
}

fn decode_oob_frame(buf: &[u8; 32], role: &str) -> Result<QpAddress, RdmaError> {
    if &buf[0..4] != OOB_MAGIC {
        return Err(RdmaError::Disconnected(format!(
            "Invalid OOB handshake magic header from {role}"
        )));
    }

    let qpn = u32::from_be_bytes(buf[4..8].try_into().unwrap());
    let psn = u32::from_be_bytes(buf[8..12].try_into().unwrap());
    let lid = u16::from_be_bytes(buf[12..14].try_into().unwrap());
    let mut gid = ibv_gid { raw: [0; 16] };
    gid.raw.copy_from_slice(&buf[16..32]);

    if qpn == 0 {
        return Err(RdmaError::Disconnected(
            "Invalid remote QPN (0) rejected in OOB bootstrap".into(),
        ));
    }
    if gid.raw == [0u8; 16] && lid == 0 {
        return Err(RdmaError::Disconnected(
            "Invalid empty remote GID and LID rejected in OOB bootstrap".into(),
        ));
    }

    Ok(QpAddress { qpn, psn, lid, gid })
}

fn select_device(
    device_name: &Option<String>,
    devices: Vec<RdmaDevice>,
) -> Result<RdmaDevice, RdmaError> {
    match device_name {
        Some(name) => devices
            .into_iter()
            .find(|d| d.name() == name)
            .ok_or_else(|| RdmaError::DeviceNotFound(name.clone())),
        None => devices.into_iter().next().ok_or_else(|| {
            RdmaError::DeviceNotFound("No active RDMA hardware devices detected on host".into())
        }),
    }
}

pub struct RdmaConnector;

impl RdmaConnector {
    pub async fn connect(
        target_ip: u128,
        target_port_be: u16,
        config: &RdmaConfig,
    ) -> Result<RdmaChannel, RdmaError> {
        Self::connect_with_pd(target_ip, target_port_be, config, None).await
    }

    pub async fn connect_with_pd(
        target_ip: u128,
        target_port_be: u16,
        config: &RdmaConfig,
        shared_pd: Option<Arc<ProtectionDomain>>,
    ) -> Result<RdmaChannel, RdmaError> {
        if config.force_mock {
            let (client_mock, _server_mock) = MockChannel::pair(config.max_send_wr as usize);
            return Ok(RdmaChannel::from_mock(client_mock));
        }

        let (context, pd) = match shared_pd {
            Some(pd) => (pd.context().clone(), pd),
            None => {
                #[cfg(test)]
                let devices = match RdmaDevice::list_all() {
                    Ok(devs) if !devs.is_empty() => devs,
                    _ => {
                        let (client_mock, _server_mock) =
                            MockChannel::pair(config.max_send_wr as usize);
                        return Ok(RdmaChannel::from_mock(client_mock));
                    }
                };

                #[cfg(not(test))]
                let devices = RdmaDevice::list_all()?;

                let device = select_device(&config.device_name, devices)?;
                let ctx = device.open()?;
                let pd = ProtectionDomain::new(ctx.clone())?;
                (ctx, pd)
            }
        };

        let send_cq = CompletionQueue::new(context.clone(), config.cq_size, true)?;
        let recv_cq = CompletionQueue::new(context.clone(), config.cq_size, true)?;

        let qp = QueuePair::new(
            pd.clone(),
            send_cq.clone(),
            recv_cq.clone(),
            config.max_send_wr,
            config.max_recv_wr,
            config.max_sge,
        )?;

        qp.to_init(config.port)?;

        let port_attr = context.query_port(config.port)?;
        let local_gid = context
            .query_gid(config.port, config.gid_index as i32)
            .unwrap_or(ibv_gid { raw: [0; 16] });

        let local_psn = rand_psn();
        let local_addr = QpAddress {
            qpn: qp.qp_num(),
            psn: local_psn,
            lid: port_attr.lid,
            gid: local_gid,
        };

        let remote_addr = exchange_oob(
            target_ip,
            target_port_be,
            &local_addr,
            Duration::from_millis(config.timeout_ms),
        )
        .await?;

        qp.to_rtr(&remote_addr, config.port, config.gid_index, None)?;
        qp.to_rts(local_psn, 14, 7, config.rnr_retry)?;

        let hw_channel = HardwareChannel::new(qp, send_cq, recv_cq, pd, config)?;
        Ok(RdmaChannel::from_hardware(hw_channel))
    }

    pub async fn connect_stream(
        target_ip: u128,
        target_port_be: u16,
        config: &RdmaConfig,
    ) -> Result<RdmaStream, RdmaError> {
        let channel = Self::connect(target_ip, target_port_be, config).await?;
        Ok(RdmaStream::new(channel))
    }
}

fn rand_psn() -> u32 {
    let mut buf = [0u8; 4];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        use std::io::Read;
        if f.read_exact(&mut buf).is_ok() {
            return u32::from_ne_bytes(buf) & 0x00FF_FFFF;
        }
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    ((now ^ (now >> 24)) & 0x00FF_FFFF) as u32
}

pub async fn exchange_oob(
    target_ip: u128,
    target_port_be: u16,
    local: &QpAddress,
    timeout: Duration,
) -> Result<QpAddress, RdmaError> {
    let handshake_fut = async {
        let mut stream = if is_v4_u128(target_ip) {
            TcpStream::connect(v4itoaddr(target_ip, target_port_be)).await?
        } else {
            TcpStream::connect(v6itoaddr(target_ip, target_port_be)).await?
        };

        let tx_buf = encode_oob_frame(local);
        stream.write_all(&tx_buf).await?;
        stream.flush().await?;

        let mut rx_buf = [0u8; 32];
        stream.read_exact(&mut rx_buf).await?;
        decode_oob_frame(&rx_buf, "remote peer")
    };

    tokio::time::timeout(timeout, handshake_fut)
        .await
        .map_err(|_| RdmaError::Timeout("OOB handshake timed out".into()))?
}

pub struct RdmaListener {
    listener: TcpListener,
    config: RdmaConfig,
    shared_pd: parking_lot::RwLock<Option<Arc<ProtectionDomain>>>,
}

impl RdmaListener {
    pub async fn bind(ip: u128, port_be: u16, config: RdmaConfig) -> Result<Self, RdmaError> {
        let listener = if is_v4_u128(ip) {
            TcpListener::bind(v4itoaddr(ip, port_be)).await?
        } else {
            TcpListener::bind(v6itoaddr(ip, port_be)).await?
        };
        Ok(Self {
            listener,
            config,
            shared_pd: parking_lot::RwLock::new(None),
        })
    }

    pub fn local_addr(&self) -> Result<(u128, u16), RdmaError> {
        Ok(socket_addr_to_u128_port(self.listener.local_addr()?))
    }

    pub async fn accept(&self) -> Result<(RdmaChannel, u128, u16), RdmaError> {
        let (mut stream, peer_addr) = self.listener.accept().await?;
        let (peer_ip, peer_port_be) = socket_addr_to_u128_port(peer_addr);
        let timeout = Duration::from_millis(self.config.timeout_ms);

        let handshake_fut = async {
            let mut rx_buf = [0u8; 32];
            stream.read_exact(&mut rx_buf).await?;
            let remote_addr = decode_oob_frame(&rx_buf, "client")?;

            #[cfg(test)]
            if self.config.force_mock {
                let (ch1, _ch2) = MockChannel::pair(self.config.max_send_wr as usize);
                return Ok(RdmaChannel::from_mock(ch1));
            }

            #[cfg(test)]
            let devices = match RdmaDevice::list_all() {
                Ok(devs) if !devs.is_empty() => devs,
                _ => {
                    let (ch1, _ch2) = MockChannel::pair(self.config.max_send_wr as usize);
                    return Ok(RdmaChannel::from_mock(ch1));
                }
            };

            #[cfg(not(test))]
            let devices = RdmaDevice::list_all()?;

            let device = select_device(&self.config.device_name, devices)?;

            let pd = if let Some(pd) = self.shared_pd.read().clone() {
                pd
            } else {
                let mut guard = self.shared_pd.write();
                if let Some(pd) = guard.clone() {
                    pd
                } else {
                    let ctx = device.open()?;
                    let pd = ProtectionDomain::new(ctx)?;
                    *guard = Some(pd.clone());
                    pd
                }
            };
            let context = pd.context().clone();
            let send_cq = CompletionQueue::new(context.clone(), self.config.cq_size, true)?;
            let recv_cq = CompletionQueue::new(context.clone(), self.config.cq_size, true)?;

            let qp = QueuePair::new(
                pd.clone(),
                send_cq.clone(),
                recv_cq.clone(),
                self.config.max_send_wr,
                self.config.max_recv_wr,
                self.config.max_sge,
            )?;

            qp.to_init(self.config.port)?;

            let port_attr = context.query_port(self.config.port)?;
            let local_gid = context
                .query_gid(self.config.port, self.config.gid_index as i32)
                .unwrap_or(ibv_gid { raw: [0; 16] });

            let local_psn = rand_psn();
            let local_addr = QpAddress {
                qpn: qp.qp_num(),
                psn: local_psn,
                lid: port_attr.lid,
                gid: local_gid,
            };

            qp.to_rtr(&remote_addr, self.config.port, self.config.gid_index, None)?;
            qp.to_rts(local_psn, 14, 7, self.config.rnr_retry)?;

            let tx_buf = encode_oob_frame(&local_addr);
            stream.write_all(&tx_buf).await?;
            stream.flush().await?;

            let hw_channel = HardwareChannel::new(qp, send_cq, recv_cq, pd, &self.config)?;
            Ok::<RdmaChannel, RdmaError>(RdmaChannel::from_hardware(hw_channel))
        };

        let channel = tokio::time::timeout(timeout, handshake_fut)
            .await
            .map_err(|_| RdmaError::Timeout("OOB accept handshake timed out".into()))??;

        Ok((channel, peer_ip, peer_port_be))
    }

    pub async fn accept_stream(&self) -> Result<(RdmaStream, u128, u16), RdmaError> {
        let (ch, ip, port_be) = self.accept().await?;
        Ok((RdmaStream::new(ch), ip, port_be))
    }
}
