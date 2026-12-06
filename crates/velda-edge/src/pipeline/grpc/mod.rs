mod tcp;
pub(crate) mod udp;

pub(crate) use tcp::handle_grpc_tcp;
pub(crate) use udp::handle_grpc_udp;
