use velda_core::StreamingMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GrpcPipeStrategy {
    Buffered,
    ServerStream,
    ClientStream,
    Duplex,
}

impl GrpcPipeStrategy {
    #[inline]
    pub fn from_streaming(streaming: StreamingMode) -> Self {
        match (streaming.client, streaming.server) {
            (true, true) => Self::Duplex,
            (false, true) => Self::ServerStream,
            (true, false) => Self::ClientStream,
            (false, false) => Self::Buffered,
        }
    }
}
