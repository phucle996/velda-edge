use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use velda_rdma::channel::flow_control::CreditFlowControl;
use velda_rdma::{
    MockChannel, RdmaChannel, RdmaConfig, RdmaError, RdmaListener, RdmaSlabArena, RdmaSlabClass,
    RdmaSlabConfig, RdmaStream,
};

#[tokio::test]
async fn stream_io() {
    let (ch1, ch2) = MockChannel::pair(64);
    let mut stream1 = RdmaStream::new(RdmaChannel::from_mock(ch1));
    let mut stream2 = RdmaStream::new(RdmaChannel::from_mock(ch2));

    let messages: &[&[u8]] = &[
        b"Frame-01: Header",
        b"Frame-02: Body-Payload-Chunk",
        b"Frame-03: End-Of-Stream-Trailer",
    ];

    for msg in messages {
        stream1.write_all(msg).await.unwrap();
        stream1.flush().await.unwrap();

        let mut buf = vec![0u8; msg.len()];
        stream2.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf[..], *msg);
    }
}

#[tokio::test]
async fn flow_control_credits() {
    let fc = CreditFlowControl::new(5);
    assert_eq!(fc.available_send_credits(), 5);

    for _ in 0..5 {
        assert!(fc.try_acquire_send_credit().is_ok());
    }

    match fc.try_acquire_send_credit().unwrap_err() {
        RdmaError::InsufficientCredits {
            available,
            required,
        } => {
            assert_eq!(available, 0);
            assert_eq!(required, 1);
        }
        other => panic!("Unexpected error: {other:?}"),
    }

    fc.add_remote_credits(10, 64);
    assert_eq!(fc.available_send_credits(), 10);
    assert!(fc.try_acquire_send_credit().is_ok());
}

#[tokio::test]
async fn mock_channel_timeout() {
    let (_ch1, ch2) = MockChannel::pair(8);
    let res = ch2.receiver.recv(Duration::from_millis(50)).await;
    assert!(matches!(res, Err(RdmaError::Timeout(_))));
}

#[test]
fn rdma_config_presets() {
    use velda_core::StreamingMode;
    use velda_rdma::{
        BASELINE_RDMA_CREDITS, DEFAULT_RDMA_CREDITS, HIGH_THROUGHPUT_RDMA_CREDITS,
        PEAK_RDMA_CREDITS,
    };

    let default_cfg = RdmaConfig::default();
    assert_eq!(default_cfg.port, 1);
    assert_eq!(default_cfg.max_send_wr, 256);
    assert!(!default_cfg.force_mock);
    assert!(RdmaConfig::mock().force_mock);

    let cfg_buffered = RdmaConfig::for_streaming(StreamingMode::DISABLED, Some(512 * 1024));
    assert_eq!(cfg_buffered.initial_credits, 8);
    assert_eq!(cfg_buffered.max_send_wr, 8);
    assert_eq!(cfg_buffered.max_recv_wr, 8);
    assert_eq!(cfg_buffered.cq_size, 16);

    assert_eq!(
        RdmaConfig::for_streaming(StreamingMode::DISABLED, Some(64 * 1024)).initial_credits,
        8
    );
    assert_eq!(
        RdmaConfig::for_streaming(StreamingMode::CLIENT, Some(2 * 1024 * 1024)).initial_credits,
        128
    );
    assert_eq!(
        RdmaConfig::for_streaming(StreamingMode::SERVER, None).initial_credits,
        DEFAULT_RDMA_CREDITS
    );
    assert_eq!(
        RdmaConfig::for_streaming(StreamingMode::new(true, true), None).initial_credits,
        DEFAULT_RDMA_CREDITS
    );
    assert_eq!(
        RdmaConfig::baseline().initial_credits,
        BASELINE_RDMA_CREDITS
    );
    assert_eq!(
        RdmaConfig::high_throughput().initial_credits,
        HIGH_THROUGHPUT_RDMA_CREDITS
    );
    assert_eq!(RdmaConfig::peak().initial_credits, PEAK_RDMA_CREDITS);
}

#[tokio::test]
async fn arena_send_lease() {
    let arena = RdmaSlabArena::new_mock(RdmaSlabConfig::default()).unwrap();
    let (ch1, ch2) = MockChannel::pair(16);
    let unified_ch1 = RdmaChannel::from_mock(ch1);

    let mut lease = arena.acquire(RdmaSlabClass::Standard2K).unwrap();
    let test_payload = b"GET /v1/telemetry HTTP/1.1\r\nHost: edge.velda.internal\r\n\r\n";
    lease[..test_payload.len()].copy_from_slice(test_payload);

    unified_ch1
        .sender
        .send_lease(&lease, test_payload.len())
        .await
        .unwrap();

    let msg = ch2.receiver.recv(Duration::from_millis(500)).await.unwrap();
    assert_eq!(&msg.payload[..], test_payload);

    drop(lease);
    assert_eq!(
        arena.available_slots(RdmaSlabClass::Standard2K),
        arena.total_slots(RdmaSlabClass::Standard2K)
    );

    let mut large_lease = arena.acquire(RdmaSlabClass::Large64K).unwrap();
    let payload_len = 32768;
    for (i, byte) in large_lease[..payload_len].iter_mut().enumerate() {
        *byte = (i % 251) as u8;
    }

    unified_ch1
        .sender
        .send_lease(&large_lease, payload_len)
        .await
        .unwrap();

    let msg = ch2.receiver.recv(Duration::from_millis(500)).await.unwrap();
    assert_eq!(msg.payload.len(), payload_len);
    assert_eq!(&msg.payload[..], &large_lease[..payload_len]);
}

#[tokio::test]
async fn stream_chunking_large() {
    let (ch1, ch2) = MockChannel::pair(64);
    let mut stream1 = RdmaStream::new(RdmaChannel::from_mock(ch1));
    let mut stream2 = RdmaStream::new(RdmaChannel::from_mock(ch2));

    let payload_len = 150_000;
    let write_data: Vec<u8> = (0..payload_len).map(|i| (i % 255) as u8).collect();

    let write_task = tokio::spawn(async move {
        stream1.write_all(&write_data).await.unwrap();
        stream1.flush().await.unwrap();
    });

    let read_task = tokio::spawn(async move {
        let mut read_buf = vec![0u8; payload_len];
        stream2.read_exact(&mut read_buf).await.unwrap();
        read_buf
    });

    let (_, received_data) = tokio::join!(write_task, read_task);
    let received = received_data.unwrap();
    assert_eq!(received.len(), payload_len);
    for (i, &byte) in received.iter().enumerate() {
        assert_eq!(byte, (i % 255) as u8);
    }
}

#[tokio::test]
async fn channel_split_duplex() {
    let (ch1, ch2) = MockChannel::pair(32);
    let (s1, r1) = RdmaChannel::from_mock(ch1).split();
    let (s2, r2) = RdmaChannel::from_mock(ch2).split();

    let task_a = tokio::spawn(async move {
        s1.send(b"PING-FROM-A").await.unwrap();
        let pong = r1.recv(Duration::from_secs(2)).await.unwrap();
        assert_eq!(&pong[..], b"PONG-FROM-B");
    });

    let task_b = tokio::spawn(async move {
        let ping = r2.recv(Duration::from_secs(2)).await.unwrap();
        assert_eq!(&ping[..], b"PING-FROM-A");
        s2.send(b"PONG-FROM-B").await.unwrap();
    });

    let (res_a, res_b) = tokio::join!(task_a, task_b);
    res_a.unwrap();
    res_b.unwrap();
}

#[tokio::test]
async fn listener_bind_local_addr() {
    let listener = RdmaListener::bind(
        velda_core::lut::ip::v4_to_u128(0x7F00_0001),
        0,
        RdmaConfig::mock(),
    )
    .await
    .unwrap();
    let addr = listener.local_addr().unwrap();
    assert_eq!(addr.0, velda_core::lut::ip::v4_to_u128(0x7F00_0001));
    assert!(u16::from_be(addr.1) > 0);
}

#[tokio::test]
async fn mock_channel_ops() {
    use bytes::Bytes;
    let (ch1, ch2) = MockChannel::pair(16);

    ch1.sender
        .send(Bytes::from_static(b"hello-rdma"), Some(42))
        .await
        .unwrap();
    let msg = ch2.receiver.recv(Duration::from_millis(500)).await.unwrap();
    assert_eq!(&msg.payload[..], b"hello-rdma");
    assert_eq!(msg.imm_data, Some(42));

    ch1.sender
        .rdma_write(0x1000, 0xABC, Bytes::from_static(b"tensor-payload"), None)
        .await
        .unwrap();
    let msg = ch2.receiver.recv(Duration::from_millis(500)).await.unwrap();
    assert_eq!(&msg.payload[..], b"tensor-payload");
    assert_eq!(msg.remote_addr, Some(0x1000));
    assert_eq!(msg.rkey, Some(0xABC));
}

#[test]
fn wr_builder() {
    use velda_rdma::channel::wr::SendWrBuilder;
    use velda_rdma::ffi::ibv_sge;
    let sge = [ibv_sge {
        addr: 0x4000,
        length: 128,
        lkey: 99,
    }];

    let mut builder = SendWrBuilder::send(1, &sge, 0, true);
    let raw = builder.as_raw_mut();
    // SAFETY: `raw` points to the live `ibv_send_wr` inside `builder`.
    unsafe {
        assert_eq!((*raw).wr_id, 1);
        assert_eq!((*raw).num_sge, 1);
        assert_eq!((*raw).opcode, velda_rdma::ffi::IBV_WR_SEND);
    }

    let mut builder_imm = SendWrBuilder::send(2, &sge, 42, true);
    let raw_imm = builder_imm.as_raw_mut();
    // SAFETY: `raw_imm` points to the live `ibv_send_wr` inside `builder_imm`.
    unsafe {
        assert_eq!((*raw_imm).wr_id, 2);
        assert_eq!((*raw_imm).opcode, velda_rdma::ffi::IBV_WR_SEND_WITH_IMM);
        assert_eq!((*raw_imm).imm_data, 42);
    }
}

#[test]
fn ffi_dynamic_loading() {
    if let Some(lib) = velda_rdma::ffi::get_ibv_lib() {
        let mut num_devices = 0;
        // SAFETY: `num_devices` is a valid out-parameter for `ibv_get_device_list`.
        let list = unsafe { (lib.get_device_list)(&mut num_devices) };
        if !list.is_null() {
            // SAFETY: `list` was returned by `ibv_get_device_list`.
            unsafe { (lib.free_device_list)(list) };
        }
    }
}

#[tokio::test]
async fn flow_control_waiter() {
    let fc = Arc::new(CreditFlowControl::new(1));

    assert!(
        fc.acquire_send_credit(Duration::from_millis(100))
            .await
            .is_ok()
    );
    assert_eq!(fc.available_send_credits(), 0);

    let fc_clone = Arc::clone(&fc);
    let wait_handle = tokio::spawn(async move {
        fc_clone
            .acquire_send_credit(Duration::from_millis(500))
            .await
    });

    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(!wait_handle.is_finished());

    fc.add_remote_credits(5, 256);

    assert!(wait_handle.await.unwrap().is_ok());
    assert_eq!(fc.available_send_credits(), 4);
}

#[tokio::test]
async fn mock_sender_concurrent_cas() {
    use bytes::Bytes;

    let (ch1, _ch2) = MockChannel::pair(10);
    let sender = Arc::new(ch1.sender);

    let mut handles = Vec::new();
    for _ in 0..20 {
        let s = Arc::clone(&sender);
        handles.push(tokio::spawn(async move {
            s.send(Bytes::from_static(b"burst"), None).await
        }));
    }

    let mut succeeded = 0;
    let mut rejected = 0;
    for h in handles {
        match h.await.unwrap() {
            Ok(()) => succeeded += 1,
            Err(_) => rejected += 1,
        }
    }

    assert_eq!(succeeded, 10);
    assert_eq!(rejected, 10);
    assert_eq!(
        sender
            .send_credits
            .load(std::sync::atomic::Ordering::Acquire),
        0
    );
}

#[tokio::test]
async fn stream_eof_shutdown() {
    let (ch1, ch2) = MockChannel::pair(64);
    let mut stream1 = RdmaStream::new(RdmaChannel::from_mock(ch1));
    let mut stream2 = RdmaStream::new(RdmaChannel::from_mock(ch2));

    stream1.write_all(b"Hello EOF").await.unwrap();
    stream1.flush().await.unwrap();

    let mut buf = vec![0u8; 9];
    stream2.read_exact(&mut buf).await.unwrap();
    assert_eq!(&buf, b"Hello EOF");

    stream1.shutdown().await.unwrap();

    let mut eof_buf = [0u8; 10];
    let n = tokio::time::timeout(Duration::from_millis(500), stream2.read(&mut eof_buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(n, 0);
}
