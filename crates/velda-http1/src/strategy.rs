use velda_core::StreamingMode;

use crate::outcome::Http1Outcome;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Http1PipeStrategy {
    Buffered,
    ServerStream,
    ClientStream,
    Duplex,
}

impl Http1PipeStrategy {
    #[inline]
    pub fn from_streaming(streaming: StreamingMode) -> Self {
        match (streaming.client, streaming.server) {
            (true, true) => Self::Duplex,
            (false, true) => Self::ServerStream,
            (true, false) => Self::ClientStream,
            (false, false) => Self::Buffered,
        }
    }

    pub fn resolve(
        listener_streaming: StreamingMode,
        upstream_streaming: StreamingMode,
    ) -> Result<Self, Http1Outcome> {
        if upstream_streaming.server && !listener_streaming.server {
            return Err(Http1Outcome::StreamingViolation(
                "Upstream requires server streaming, but listener has streaming.server disabled"
                    .into(),
            ));
        }

        if upstream_streaming.client && !listener_streaming.client {
            return Err(Http1Outcome::StreamingViolation(
                "Upstream requires client streaming, but listener has streaming.client disabled"
                    .into(),
            ));
        }

        Ok(Self::from_streaming(upstream_streaming))
    }

    #[inline]
    pub fn effective(self, is_chunked: bool, is_sse: bool) -> Self {
        match self {
            Self::Buffered => Self::Buffered,
            Self::ServerStream => {
                if is_sse {
                    Self::ServerStream
                } else {
                    Self::Buffered
                }
            }
            Self::ClientStream => {
                if is_chunked {
                    Self::ClientStream
                } else {
                    Self::Buffered
                }
            }
            Self::Duplex => {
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
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_resolve_pipe_strategy() {
        let disabled = StreamingMode::DISABLED;
        let server = StreamingMode::SERVER;
        let client = StreamingMode::CLIENT;
        let bidi = StreamingMode::new(true, true);

        assert_eq!(
            Http1PipeStrategy::resolve(disabled, disabled).unwrap(),
            Http1PipeStrategy::Buffered
        );

        assert_eq!(
            Http1PipeStrategy::resolve(server, server).unwrap(),
            Http1PipeStrategy::ServerStream
        );

        assert_eq!(
            Http1PipeStrategy::resolve(bidi, server).unwrap(),
            Http1PipeStrategy::ServerStream
        );

        assert_eq!(
            Http1PipeStrategy::resolve(bidi, bidi).unwrap(),
            Http1PipeStrategy::Duplex
        );

        assert!(Http1PipeStrategy::resolve(disabled, server).is_err());

        assert!(Http1PipeStrategy::resolve(disabled, client).is_err());
    }
}
