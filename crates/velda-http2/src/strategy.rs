use velda_core::StreamingMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Http2PipeStrategy {
    Buffered,
    ServerStream,
    ClientStream,
    Duplex,
}

impl Http2PipeStrategy {
    #[inline]
    pub fn from_streaming(streaming: StreamingMode) -> Self {
        match (streaming.client, streaming.server) {
            (true, true) => Self::Duplex,
            (false, true) => Self::ServerStream,
            (true, false) => Self::ClientStream,
            (false, false) => Self::Buffered,
        }
    }

    #[inline]
    pub fn effective(self, is_chunked: bool, is_sse: bool) -> Self {
        match (self, is_chunked, is_sse) {
            (Self::Duplex, true, _) | (Self::Buffered, true, true) => Self::Duplex,
            (Self::ServerStream, _, _)
            | (Self::Duplex, false, _)
            | (Self::Buffered, false, true) => Self::ServerStream,
            (Self::ClientStream, true, _) | (Self::Buffered, true, false) => Self::ClientStream,
            _ => Self::Buffered,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipe_strategy() {
        assert_eq!(
            Http2PipeStrategy::from_streaming(StreamingMode::DISABLED),
            Http2PipeStrategy::Buffered
        );
        assert_eq!(
            Http2PipeStrategy::from_streaming(StreamingMode::SERVER),
            Http2PipeStrategy::ServerStream
        );
        assert_eq!(
            Http2PipeStrategy::from_streaming(StreamingMode::CLIENT),
            Http2PipeStrategy::ClientStream
        );
        assert_eq!(
            Http2PipeStrategy::from_streaming(StreamingMode::DUPLEX),
            Http2PipeStrategy::Duplex
        );
        assert_eq!(
            Http2PipeStrategy::Buffered.effective(true, true),
            Http2PipeStrategy::Duplex
        );
        assert_eq!(
            Http2PipeStrategy::Duplex.effective(false, false),
            Http2PipeStrategy::ServerStream
        );
    }
}
