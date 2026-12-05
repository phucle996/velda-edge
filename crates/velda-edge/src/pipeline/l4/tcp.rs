use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use velda_sock::Connection;

use crate::runtime::Runtime;
use crate::runtime::pipeline::L4TcpConfig;
use crate::upstream::RawUpstream;

static ACTIVE_L4_TCP_CONNS: AtomicUsize = AtomicUsize::new(0);

#[inline]
pub fn active_l4_tcp_conns() -> usize {
    ACTIVE_L4_TCP_CONNS.load(Ordering::Acquire)
}

struct L4TcpConnGuard;

impl Drop for L4TcpConnGuard {
    fn drop(&mut self) {
        ACTIVE_L4_TCP_CONNS.fetch_sub(1, Ordering::Release);
    }
}

pub async fn handle_l4_tcp(
    conn: Connection,
    listener_id: Arc<str>,
    config: L4TcpConfig,
    rt: &Runtime,
) {
    let peer = velda_sock::raw_to_socket_addr(conn.peer_ip, conn.peer_port_be);

    let current_conns = ACTIVE_L4_TCP_CONNS.load(Ordering::Acquire);
    if current_conns >= config.max_connections || rt.overload.level().is_shedding() {
        velda_observability::global_metrics()
            .global()
            .connection_rejected();
        tracing::trace!(
            listener = %listener_id,
            peer = %peer,
            current = current_conns,
            max = config.max_connections,
            "Shedding L4 TCP connection: capacity limit or memory saturation"
        );
        return;
    }

    ACTIVE_L4_TCP_CONNS.fetch_add(1, Ordering::Release);
    let _conn_guard = L4TcpConnGuard;
    let _metric_guard = crate::pipeline::ConnMetricGuard::enter();

    let Some(route) = rt.router.route_tcp(velda_core::fnv1a_hash_32(&listener_id)) else {
        tracing::warn!(
            listener = %listener_id,
            peer = %peer,
            "No L4 TCP route configured for listener; dropping connection"
        );
        return;
    };

    let Some(raw_upstream) = rt.upstreams.raw.get(route.upstream_id) else {
        tracing::error!(
            listener = %listener_id,
            route = %route.id,
            upstream = %route.upstream_id,
            peer = %peer,
            "No backend upstream available in Raw upstream table; dropping connection"
        );
        return;
    };

    match raw_upstream.as_ref() {
        RawUpstream::Tcp(upstream) => {
            let (peer_ip, peer_port_be) = (conn.peer_ip, conn.peer_port_be);
            super::pipe::tcp_tcp::serve(
                conn,
                upstream,
                &config,
                route.id,
                route.upstream_id,
                peer_ip,
                peer_port_be,
                &listener_id,
            )
            .await;
        }
        RawUpstream::Rdma(upstream) => {
            let (peer_ip, peer_port_be) = (conn.peer_ip, conn.peer_port_be);
            super::pipe::tcp_rdma::serve(
                conn,
                upstream,
                &config,
                route.id,
                route.upstream_id,
                peer_ip,
                peer_port_be,
                &listener_id,
            )
            .await;
        }
        RawUpstream::Udp(_) => {
            tracing::error!(
                listener = %listener_id,
                route = %route.id,
                upstream = %route.upstream_id,
                "Cannot forward TCP connection to UDP raw upstream"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_l4_tcp_conn_guard_lifecycle() {
        let before = active_l4_tcp_conns();
        ACTIVE_L4_TCP_CONNS.fetch_add(1, Ordering::Release);
        let guard = L4TcpConnGuard;
        assert_eq!(active_l4_tcp_conns(), before + 1);
        drop(guard);
        assert_eq!(active_l4_tcp_conns(), before);
    }
}
