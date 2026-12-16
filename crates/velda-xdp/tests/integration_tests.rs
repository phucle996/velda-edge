use velda_xdp::config::DEFAULT_XDP_HEADER_WORKSPACE;
use velda_xdp::stack::L3Packet;
use velda_xdp::stack::frame::{
    ETHER_TYPE_IPV4, IP_PROTO_UDP, compute_internet_checksum, parse_ethernet_frame, parse_l3_packet,
};
use velda_xdp::stack::udp::parse_inbound_datagram;
use velda_xdp::{XdpAttachMode, XdpConfig, XdpEngineKind, XdpError, XdpListener, XdpSlabArena};

#[test]
fn listener_bind_skb_loopback() {
    let config = XdpConfig::new("lo", 0)
        .with_attach_mode(XdpAttachMode::Skb)
        .with_engine_kind(XdpEngineKind::AfXdp)
        .with_frame_count(128);

    let listener = XdpListener::bind(config).unwrap();
    assert_eq!(listener.profile().name, "lo");
    let arena = listener.arena().unwrap();
    assert_eq!(arena.frame_count(), 128);
    assert_eq!(arena.available_count(), 128);
}

#[test]
fn listener_reject_unsupported_mode() {
    let drv_cfg = XdpConfig::new("lo", 0)
        .with_attach_mode(XdpAttachMode::Drv)
        .with_engine_kind(XdpEngineKind::AfXdp);
    assert!(matches!(
        XdpListener::bind(drv_cfg),
        Err(XdpError::DriverNotSupported { ref interface, mode: "drv", .. }) if interface == "lo"
    ));

    let hw_cfg = XdpConfig::new("lo", 0)
        .with_attach_mode(XdpAttachMode::Hw)
        .with_engine_kind(XdpEngineKind::AfXdp);
    assert!(matches!(
        XdpListener::bind(hw_cfg),
        Err(XdpError::DriverNotSupported { ref interface, mode: "hw", .. }) if interface == "lo"
    ));
}

#[test]
fn udp_datagram_pipeline() {
    let config = XdpConfig::new("lo", 0).with_frame_count(64);
    let arena = XdpSlabArena::new(&config).unwrap();
    let mut lease = arena.lease().unwrap();

    let payload_bytes = b"QUIC-INITIAL-PACKET-PAYLOAD-01";
    let total_len = 14 + 20 + 8 + payload_bytes.len();
    lease.set_payload_len(total_len);

    let buf = lease.payload_mut();
    buf[0..6].copy_from_slice(&[0x02, 0x00, 0x00, 0x00, 0x00, 0x01]);
    buf[6..12].copy_from_slice(&[0x02, 0x00, 0x00, 0x00, 0x00, 0x02]);
    buf[12..14].copy_from_slice(&ETHER_TYPE_IPV4.to_be_bytes());

    buf[14] = 0x45;
    buf[15] = 0x00;
    let ipv4_total_len = (20 + 8 + payload_bytes.len()) as u16;
    buf[16..18].copy_from_slice(&ipv4_total_len.to_be_bytes());
    buf[23] = IP_PROTO_UDP;
    buf[26..30].copy_from_slice(&[192, 168, 1, 50]);
    buf[30..34].copy_from_slice(&[127, 0, 0, 1]);
    let ip_checksum = compute_internet_checksum(&buf[14..34]);
    buf[24..26].copy_from_slice(&ip_checksum.to_be_bytes());

    buf[34..36].copy_from_slice(&44333u16.to_be_bytes());
    buf[36..38].copy_from_slice(&443u16.to_be_bytes());
    let udp_len = (8 + payload_bytes.len()) as u16;
    buf[38..40].copy_from_slice(&udp_len.to_be_bytes());
    buf[40..42].copy_from_slice(&[0x00, 0x00]);
    buf[42..42 + payload_bytes.len()].copy_from_slice(payload_bytes);

    let (eth, l3_slice) = parse_ethernet_frame(lease.payload()).unwrap();
    assert_eq!(eth.ether_type, ETHER_TYPE_IPV4);

    let (src_ip, dst_ip) = match parse_l3_packet(eth.ether_type, l3_slice).unwrap() {
        L3Packet::Ipv4 { header, .. } => {
            assert_eq!(header.protocol, IP_PROTO_UDP);
            (
                velda_core::lut::ip::v4_to_u128(header.src_ip.to_bits()),
                velda_core::lut::ip::v4_to_u128(header.dst_ip.to_bits()),
            )
        }
        _ => panic!("expected IPv4"),
    };

    let datagram = parse_inbound_datagram(src_ip, dst_ip, 14 + 20, lease).unwrap();
    assert_eq!(
        datagram.src_ip,
        velda_core::lut::ip::v4_to_u128(u32::from_be_bytes([192, 168, 1, 50]))
    );
    assert_eq!(datagram.src_port_be, 44333u16.to_be());
    assert_eq!(
        datagram.dst_ip,
        velda_core::lut::ip::v4_to_u128(u32::from_be_bytes([127, 0, 0, 1]))
    );
    assert_eq!(datagram.dst_port_be, 443u16.to_be());
    assert_eq!(datagram.payload(), payload_bytes);
    assert_eq!(
        datagram.lease.header_workspace().len(),
        DEFAULT_XDP_HEADER_WORKSPACE
    );
}

#[test]
fn stream_split_reclaim() {
    use velda_xdp::channel::{XdpReceiver, XdpSender, XdpStream};
    use velda_xdp::ffi::xdp_desc;
    use velda_xdp::rings::{CompletionRing, FillRing, RxRing, TxRing};

    let config = XdpConfig::new("lo", 0).with_frame_count(64);
    let arena = XdpSlabArena::new(&config).unwrap();

    let ring_size = 16u32;
    let mut fill_prod = 0u32;
    let fill_cons = 0u32;
    let mut fill_storage = vec![0u64; ring_size as usize];
    // SAFETY: Local ring storage outlives `fill_ring`.
    let fill_ring = unsafe {
        FillRing::from_raw(
            &mut fill_prod,
            &fill_cons,
            fill_storage.as_mut_ptr(),
            std::ptr::null(),
            ring_size,
        )
    };

    let rx_prod = 0u32;
    let mut rx_cons = 0u32;
    let rx_storage = vec![xdp_desc::default(); ring_size as usize];
    // SAFETY: Local ring storage outlives `rx_ring`.
    let rx_ring = unsafe {
        RxRing::from_raw(
            &rx_prod,
            &mut rx_cons,
            rx_storage.as_ptr(),
            std::ptr::null(),
            ring_size,
        )
    };

    let mut tx_prod = 0u32;
    let tx_cons = 0u32;
    let mut tx_storage = vec![xdp_desc::default(); ring_size as usize];
    // SAFETY: Local ring storage outlives `tx_ring`.
    let tx_ring = unsafe {
        TxRing::from_raw(
            &mut tx_prod,
            &tx_cons,
            tx_storage.as_mut_ptr(),
            std::ptr::null(),
            ring_size,
        )
    };

    let comp_prod = 0u32;
    let mut comp_cons = 0u32;
    let comp_storage = vec![0u64; ring_size as usize];
    // SAFETY: Local ring storage outlives `comp_ring`.
    let comp_ring = unsafe {
        CompletionRing::from_raw(
            &comp_prod,
            &mut comp_cons,
            comp_storage.as_ptr(),
            std::ptr::null(),
            ring_size,
        )
    };

    let stream = XdpStream::new(
        XdpReceiver::new(rx_ring, arena.clone()),
        XdpSender::new(tx_ring, comp_ring, fill_ring),
    );
    let (read_half, write_half) = stream.into_split();

    let mut recv_batch = Vec::new();
    assert_eq!(read_half.recv_batch(&mut recv_batch).unwrap(), 0);

    let lease1 = arena.lease().unwrap();
    let lease2 = arena.lease().unwrap();
    assert_eq!(write_half.send_batch(&[lease1, lease2]), 2);
    assert_eq!(tx_prod, 2);
    assert_eq!(write_half.reclaim_and_refill(), 0);
}
