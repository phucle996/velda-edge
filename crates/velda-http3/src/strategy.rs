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
        match self {
            Self::Buffered => {
                if is_chunked && is_sse {
                    Self::Duplex
                } else if is_chunked {
                    Self::ClientStream
                } else if is_sse {
                    Self::ServerStream
                } else {
                    Self::Buffered
                }
            }
            Self::ServerStream => Self::ServerStream,
            Self::ClientStream => {
                if is_chunked {
                    Self::ClientStream
                } else {
                    Self::Buffered
                }
            }
            Self::Duplex => {
                if is_chunked {
                    Self::Duplex
                } else {
                    Self::ServerStream
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pipe_strategy_derivation() {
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
