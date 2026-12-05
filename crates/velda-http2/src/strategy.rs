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
