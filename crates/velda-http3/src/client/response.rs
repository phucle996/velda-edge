use http::{StatusCode, Version};
use velda_core::HeaderWorkspace;

pub struct Http3StreamResponse {
    pub status: StatusCode,
    pub version: Version,
    pub headers: HeaderWorkspace,
    pub chunk_rx: tokio::sync::mpsc::Receiver<Result<bytes::Bytes, crate::outcome::Http3Outcome>>,
}

impl Http3StreamResponse {
    #[inline]
    pub fn new(
        status: StatusCode,
        headers: HeaderWorkspace,
        chunk_rx: tokio::sync::mpsc::Receiver<Result<bytes::Bytes, crate::outcome::Http3Outcome>>,
    ) -> Self {
        Self {
            status,
            version: Version::HTTP_3,
            headers,
            chunk_rx,
        }
    }

    #[inline]
    pub async fn next_chunk(
        &mut self,
    ) -> Option<Result<bytes::Bytes, crate::outcome::Http3Outcome>> {
        self.chunk_rx.recv().await
    }
}
