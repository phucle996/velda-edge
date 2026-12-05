use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use velda_rdma::channel::flow_control::CreditFlowControl;
use velda_rdma::connector::{RdmaListener, exchange_oob};
use velda_rdma::verbs::QpAddress;
use velda_rdma::{
    MockChannel, RdmaChannel, RdmaConfig, RdmaSlabArena, RdmaSlabClass, RdmaSlabConfig,
};

#[test]
fn credit_replenishment_persistence() {
    let fc = CreditFlowControl::new(64);
    for _ in 0..100 {
        let _ = fc.on_recv_consumed();
    }

    assert_eq!(fc.take_pending_replenishment(), 100);
    assert_eq!(fc.take_pending_replenishment(), 0);

    fc.add_pending_credits(100);
    assert_eq!(fc.take_pending_replenishment(), 100);
}

#[tokio::test]
async fn channel_health() {
    let (ch1, ch2) = MockChannel::pair(16);
    let channel1 = RdmaChannel::from_mock(ch1);
    let channel2 = RdmaChannel::from_mock(ch2);

    assert!(channel1.is_healthy());
    assert!(channel2.is_healthy());

    channel1.mark_broken();
    assert!(!channel1.is_healthy());
}

#[tokio::test]
async fn oob_server_rejects_invalid() {
    let cases: [([u8; 32], &str); 3] = [
        (
            {
                let mut f = [0u8; 32];
                f[0..4].copy_from_slice(b"HACK");
                f
            },
            "Invalid OOB handshake magic header",
        ),
        (
            {
                let mut f = [0u8; 32];
                f[0..4].copy_from_slice(b"VRDM");
                f[16..32].copy_from_slice(&[0x12u8; 16]);
                f
            },
            "Invalid remote QPN (0)",
        ),
        (
            {
                let mut f = [0u8; 32];
                f[0..4].copy_from_slice(b"VRDM");
                f[4..8].copy_from_slice(&1234u32.to_be_bytes());
                f[8..12].copy_from_slice(&100u32.to_be_bytes());
                f
            },
            "Invalid empty remote GID and LID",
        ),
    ];

    for (frame, expected_err) in cases {
        let listener = RdmaListener::bind(
            velda_core::lut::ip::v4_to_u128(0x7F00_0001),
            0,
            RdmaConfig::mock(),
        )
        .await
        .unwrap();
        let addr = listener.local_addr().unwrap();
        let accept_task = tokio::spawn(async move { listener.accept().await });

        let mut stream = TcpStream::connect(velda_core::lut::ip::v4itoaddr(addr.0, addr.1))
            .await
            .unwrap();
        stream.write_all(&frame).await.unwrap();
        stream.flush().await.unwrap();

        let err = accept_task.await.unwrap().err().unwrap().to_string();
        assert!(err.contains(expected_err), "Unexpected error: {err}");
    }
}

#[tokio::test]
async fn oob_client_rejects_invalid() {
    let cases: [([u8; 32], &str); 2] = [
        (
            {
                let mut tx = [0u8; 32];
                tx[0..4].copy_from_slice(b"VRDM");
                tx[8..12].copy_from_slice(&100u32.to_be_bytes());
                tx[12..14].copy_from_slice(&1u16.to_be_bytes());
                tx[16..32].copy_from_slice(&[0x11u8; 16]);
                tx
            },
            "Invalid remote QPN (0)",
        ),
        (
            {
                let mut tx = [0u8; 32];
                tx[0..4].copy_from_slice(b"VRDM");
                tx[4..8].copy_from_slice(&42u32.to_be_bytes());
                tx[8..12].copy_from_slice(&100u32.to_be_bytes());
                tx
            },
            "Invalid empty remote GID and LID",
        ),
    ];

    let local_addr = QpAddress {
        qpn: 42,
        psn: 1000,
        lid: 1,
        gid: velda_rdma::ffi::ibv_gid { raw: [1; 16] },
    };

    for (tx, expected_err) in cases {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server_task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut rx = [0u8; 32];
            socket.read_exact(&mut rx).await.unwrap();
            socket.write_all(&tx).await.unwrap();
            socket.flush().await.unwrap();
        });

        let ip = match addr {
            std::net::SocketAddr::V4(v4) => velda_core::lut::ip::v4_to_u128(v4.ip().to_bits()),
            std::net::SocketAddr::V6(v6) => v6.ip().to_bits(),
        };
        let res = exchange_oob(ip, addr.port().to_be(), &local_addr, Duration::from_secs(1)).await;
        server_task.await.unwrap();

        let err = res.err().unwrap().to_string();
        assert!(err.contains(expected_err), "Unexpected error: {err}");
    }
}

#[test]
fn slab_zeroed_on_drop() {
    let arena = RdmaSlabArena::new_mock(RdmaSlabConfig::default()).unwrap();
    assert!(arena.pd().is_none());

    let raw_ptr: *const u8;
    let len: usize;

    {
        let mut lease = arena.acquire(RdmaSlabClass::Standard2K).unwrap();
        raw_ptr = lease.as_slice().as_ptr();
        len = lease.len;
        lease.as_mut_slice().fill(0xAA);
        assert_eq!(lease.as_slice()[0], 0xAA);
        assert_eq!(lease.as_slice()[len - 1], 0xAA);
    }

    // SAFETY: `arena` is still alive and no other thread holds this slot during this single-threaded test.
    unsafe {
        let slice = std::slice::from_raw_parts(raw_ptr, len);
        assert!(slice.iter().all(|&b| b == 0));
    }

    let reacquired = arena.acquire(RdmaSlabClass::Standard2K).unwrap();
    assert!(reacquired.as_slice().iter().all(|&b| b == 0));
}
