use velda_core::StreamingMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Http3PipeStrategy {
    Buffered,
    ServerStream,
    ClientStream,
    Duplex,
}

impl Http3PipeStrategy {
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
            (Self::Buffered, true, true) | (Self::Duplex, true, _) => Self::Duplex,
            (Self::Buffered, true, false) | (Self::ClientStream, true, _) => Self::ClientStream,
            (Self::Buffered, false, true)
            | (Self::ServerStream, _, _)
            | (Self::Duplex, false, _) => Self::ServerStream,
            (Self::Buffered, false, false) | (Self::ClientStream, false, _) => Self::Buffered,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_streaming() {
        assert_eq!(
            Http3PipeStrategy::from_streaming(StreamingMode::new(false, false)),
            Http3PipeStrategy::Buffered
        );
        assert_eq!(
            Http3PipeStrategy::from_streaming(StreamingMode::new(false, true)),
            Http3PipeStrategy::ServerStream
        );
        assert_eq!(
            Http3PipeStrategy::from_streaming(StreamingMode::new(true, false)),
            Http3PipeStrategy::ClientStream
        );
        assert_eq!(
            Http3PipeStrategy::from_streaming(StreamingMode::new(true, true)),
            Http3PipeStrategy::Duplex
        );
    }
}
