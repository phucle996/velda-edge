use bytes::{Bytes, BytesMut};
use http::{Uri, Version};
use tokio::sync::mpsc;
use velda_core::memory::header::HeaderWorkspace;
use velda_core::{Body, HttpMethod, L7Request};

use super::connection::{ServerBodyEvent, ServerCmd};
use crate::outcome::Http2Outcome;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct Http2Priority {
    pub urgency: u8,
    pub incremental: bool,
}

impl Default for Http2Priority {
    #[inline]
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl Http2Priority {
    pub const DEFAULT: Self = Self {
        urgency: 3,
        incremental: false,
    };

    #[inline]
    pub fn from_header_bytes(bytes: &[u8]) -> Self {
        let mut urgency = 3u8;
        let mut incremental = false;

        let mut i = 0;
        let len = bytes.len();

        while i < len {
            while i < len && (bytes[i] == b' ' || bytes[i] == b'\t' || bytes[i] == b',') {
                i += 1;
            }
            if i >= len {
                break;
            }

            let key_start = i;
            while i < len
                && bytes[i] != b'='
                && bytes[i] != b','
                && bytes[i] != b' '
                && bytes[i] != b'\t'
            {
                i += 1;
            }
            let key = &bytes[key_start..i];

            while i < len && (bytes[i] == b' ' || bytes[i] == b'\t') {
                i += 1;
            }

            let mut has_val = false;
            if i < len && bytes[i] == b'=' {
                i += 1;
                while i < len && (bytes[i] == b' ' || bytes[i] == b'\t') {
                    i += 1;
                }
                has_val = true;
            }

            if key == b"u" {
                if has_val && i < len {
                    let c = bytes[i];
                    if c.is_ascii_digit() {
                        let val = c - b'0';
                        if val <= 7 {
                            urgency = val;
                        }
                    }
                }
            } else if key == b"i" {
                if !has_val {
                    incremental = true;
                } else if i < len {
                    if bytes[i] == b'?' && i + 1 < len {
                        incremental = bytes[i + 1] == b'1';
                    } else if bytes[i] == b'1' {
                        incremental = true;
                    } else if bytes[i] == b'0' {
                        incremental = false;
                    }
                }
            }

            while i < len && bytes[i] != b',' {
                i += 1;
            }
            if i < len && bytes[i] == b',' {
                i += 1;
            }
        }

        Self {
            urgency,
            incremental,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Http2ServerRequestHead {
    pub uri: Uri,
    pub headers: HeaderWorkspace,
    pub request_id: u128,
    pub ingress_time_nanos: u64,
    pub wire_traits: u64,
    pub stream_id: Option<u32>,
    pub priority: Http2Priority,
    pub method: HttpMethod,
    pub version: Version,
}

const _: () = assert!(std::mem::size_of::<Http2ServerRequestHead>() == 192);

impl Http2ServerRequestHead {
    pub fn new(
        method: impl Into<HttpMethod>,
        uri: Uri,
        headers: HeaderWorkspace,
        stream_id: Option<u32>,
    ) -> Self {
        let priority = headers
            .get("priority")
            .map(|val| Http2Priority::from_header_bytes(val.as_bytes()))
            .unwrap_or(Http2Priority::DEFAULT);

        Self {
            uri,
            headers,
            request_id: 0,
            ingress_time_nanos: 0,
            wire_traits: 0,
            stream_id,
            priority,
            method: method.into(),
            version: Version::HTTP_2,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Http2ServerRequest {
    pub head: Http2ServerRequestHead,
    pub body: Body,
}

impl Http2ServerRequest {
    #[inline]
    pub fn new(head: Http2ServerRequestHead, body: Body) -> Self {
        Self { head, body }
    }

    pub fn into_l7_request(self) -> L7Request {
        L7Request::new(
            self.head.method,
            self.head.uri,
            Version::HTTP_2,
            self.head.headers,
            self.body,
        )
    }
}

#[derive(Debug)]
pub enum StreamTeeEvent {
    Data(Bytes),
    Trailers(HeaderWorkspace),
    End,
}

#[derive(Debug)]
pub struct Http2StreamReceiver {
    pub(crate) stream_id: u32,
    pub(crate) body_rx: Option<mpsc::UnboundedReceiver<Result<ServerBodyEvent, Http2Outcome>>>,
    pub(crate) cmd_tx: mpsc::UnboundedSender<ServerCmd>,
    pub(crate) max_body_size: usize,
    pub bytes_received: usize,
    pub(crate) eof: bool,
    pub(crate) trailers: Option<Box<HeaderWorkspace>>,
    pub(crate) tee_tx: Option<mpsc::Sender<StreamTeeEvent>>,
    pub(crate) inline_body: Option<Bytes>,
    pub(crate) prebuffered_body: Option<Box<Body>>,
}

impl Http2StreamReceiver {
    #[inline]
    pub fn set_prebuffered_body(&mut self, body: Body) {
        self.prebuffered_body = Some(Box::new(body));
    }

    #[inline]
    pub fn attach_tee(&mut self, tx: mpsc::Sender<StreamTeeEvent>) {
        self.tee_tx = Some(tx);
    }

    #[inline(always)]
    fn push_tee_data(&mut self, payload: &Bytes) {
        if let Some(tx) = self.tee_tx.as_ref()
            && (tx.capacity() <= 1 || tx.try_send(StreamTeeEvent::Data(payload.clone())).is_err())
        {
            self.tee_tx = None;
        }
    }

    #[inline(always)]
    fn push_tee_end(&mut self) {
        if let Some(tx) = self.tee_tx.take() {
            let _ = tx.try_send(StreamTeeEvent::End);
        }
    }

    #[inline(always)]
    fn push_tee_trailers(&mut self, trailers: &HeaderWorkspace) {
        if let Some(tx) = self.tee_tx.take() {
            let _ = tx.try_send(StreamTeeEvent::Trailers(trailers.clone()));
        }
    }

    #[inline(always)]
    fn record_chunk(&mut self, len: usize) -> Result<(), Http2Outcome> {
        self.bytes_received = self.bytes_received.saturating_add(len);
        let _ = self.cmd_tx.send(ServerCmd::ReleaseRecvCapacity {
            stream_id: self.stream_id,
            bytes: len as u32,
        });
        if self.bytes_received > self.max_body_size {
            return Err(Http2Outcome::PayloadTooLarge(self.bytes_received));
        }
        Ok(())
    }

    pub async fn recv_chunk(&mut self) -> Result<Option<Bytes>, Http2Outcome> {
        if let Some(bytes) = self.inline_body.take()
            && !bytes.is_empty()
        {
            self.push_tee_data(&bytes);
            return Ok(Some(bytes));
        }
        if let Some(body) = self.prebuffered_body.take() {
            let bytes = body.to_bytes();
            if !bytes.is_empty() {
                self.push_tee_data(&bytes);
                return Ok(Some(bytes));
            }
        }
        if self.eof {
            self.push_tee_end();
            return Ok(None);
        }
        let Some(body_rx) = self.body_rx.as_mut() else {
            self.eof = true;
            self.push_tee_end();
            return Ok(None);
        };
        loop {
            match body_rx.recv().await {
                Some(Ok(ServerBodyEvent::Data {
                    payload,
                    end_stream,
                })) => {
                    if end_stream {
                        self.eof = true;
                    }
                    if !payload.is_empty() {
                        self.record_chunk(payload.len())?;
                        self.push_tee_data(&payload);
                        if end_stream {
                            self.push_tee_end();
                        }
                        return Ok(Some(payload));
                    }
                    if self.eof {
                        self.push_tee_end();
                        return Ok(None);
                    }
                }
                Some(Ok(ServerBodyEvent::Trailers(tr))) => {
                    self.push_tee_trailers(&tr);
                    self.trailers = Some(Box::new(tr));
                    self.eof = true;
                    return Ok(None);
                }
                Some(Err(e)) => {
                    self.tee_tx = None;
                    self.eof = true;
                    return Err(e);
                }
                None => {
                    self.tee_tx = None;
                    self.eof = true;
                    return Ok(None);
                }
            }
        }
    }

    pub async fn recv_coalesced_chunk(
        &mut self,
        max_coalesce_bytes: usize,
    ) -> Result<Option<Bytes>, Http2Outcome> {
        let Some(first) = self.recv_chunk().await? else {
            return Ok(None);
        };
        if first.len() >= max_coalesce_bytes || self.eof {
            return Ok(Some(first));
        }

        let mut buf: Option<BytesMut> = None;
        while buf.as_ref().map_or(first.len(), BytesMut::len) < max_coalesce_bytes && !self.eof {
            let Some(body_rx) = self.body_rx.as_mut() else {
                self.eof = true;
                break;
            };
            match body_rx.try_recv() {
                Ok(Ok(ServerBodyEvent::Data {
                    payload,
                    end_stream,
                })) => {
                    if end_stream {
                        self.eof = true;
                    }
                    if !payload.is_empty() {
                        self.record_chunk(payload.len())?;
                        self.push_tee_data(&payload);
                        let b = buf.get_or_insert_with(|| {
                            let mut bm = BytesMut::with_capacity(
                                (first.len() + payload.len() + 16_384).min(max_coalesce_bytes),
                            );
                            bm.extend_from_slice(&first);
                            bm
                        });
                        b.extend_from_slice(&payload);
                    }
                    if end_stream {
                        self.push_tee_end();
                    }
                }
                Ok(Ok(ServerBodyEvent::Trailers(tr))) => {
                    self.push_tee_trailers(&tr);
                    self.trailers = Some(Box::new(tr));
                    self.eof = true;
                    break;
                }
                Ok(Err(e)) => {
                    self.tee_tx = None;
                    self.eof = true;
                    return Err(e);
                }
                Err(mpsc::error::TryRecvError::Disconnected) => {
                    self.tee_tx = None;
                    self.eof = true;
                    break;
                }
                Err(mpsc::error::TryRecvError::Empty) => break,
            }
        }

        match buf {
            Some(bm) => Ok(Some(bm.freeze())),
            None => Ok(Some(first)),
        }
    }

    #[inline]
    pub fn is_end_stream(&self) -> bool {
        self.eof && self.inline_body.is_none() && self.prebuffered_body.is_none()
    }

    #[inline]
    pub fn take_trailers(&mut self) -> Option<HeaderWorkspace> {
        self.trailers.take().map(|b| *b)
    }

    pub async fn consume_all(&mut self) -> Result<Body, Http2Outcome> {
        self.consume_all_into_slab(None).await
    }

    pub async fn consume_all_into_slab(
        &mut self,
        arena: Option<(
            &std::sync::Arc<velda_core::memory::MemoryArena>,
            velda_core::memory::OwnerId,
        )>,
    ) -> Result<Body, Http2Outcome> {
        if let Some(body) = self.prebuffered_body.take() {
            return Ok(*body);
        }
        let Some(first_chunk) = self.recv_chunk().await? else {
            return Ok(Body::Empty);
        };
        if self.eof {
            if let Some(body) = copy_chunks_into_arena(arena, &[&first_chunk]) {
                return Ok(body);
            }
            return Ok(Body::Bytes(first_chunk));
        }

        let Some(second_chunk) = self.recv_chunk().await? else {
            if let Some(body) = copy_chunks_into_arena(arena, &[&first_chunk]) {
                return Ok(body);
            }
            return Ok(Body::Bytes(first_chunk));
        };

        let two_len = first_chunk.len() + second_chunk.len();
        if self.eof
            && let Some(body) = copy_chunks_into_arena(arena, &[&first_chunk, &second_chunk])
        {
            return Ok(body);
        }

        const MAX_REGION_BODY: usize = 64 * 1024;
        if !self.eof
            && two_len <= MAX_REGION_BODY
            && let Some((arena, owner)) = arena
            && let Some(mut region) = arena.acquire(
                owner,
                MAX_REGION_BODY / velda_core::memory::PAGE_SIZE,
                velda_core::memory::FLAG_LOCAL,
            )
        {
            let buf = region.as_mut_slice();
            buf[..first_chunk.len()].copy_from_slice(&first_chunk);
            buf[first_chunk.len()..two_len].copy_from_slice(&second_chunk);
            drop(first_chunk);
            drop(second_chunk);
            let mut offset = two_len;

            while let Some(chunk) = self.recv_chunk().await? {
                if offset + chunk.len() <= region.len_bytes() {
                    region.as_mut_slice()[offset..offset + chunk.len()].copy_from_slice(&chunk);
                    offset += chunk.len();
                } else {
                    let mut body_buf = BytesMut::with_capacity((offset + chunk.len()) * 2);
                    body_buf.extend_from_slice(&region.as_slice()[..offset]);
                    body_buf.extend_from_slice(&chunk);
                    drop(region);
                    while let Some(rem) = self.recv_chunk().await? {
                        body_buf.extend_from_slice(&rem);
                    }
                    return Ok(Body::Bytes(body_buf.freeze()));
                }
            }
            return Ok(Body::from_region(region, offset));
        }

        let mut body_buf = BytesMut::with_capacity(two_len * 2);
        body_buf.extend_from_slice(&first_chunk);
        body_buf.extend_from_slice(&second_chunk);
        while let Some(chunk) = self.recv_chunk().await? {
            body_buf.extend_from_slice(&chunk);
        }
        Ok(Body::Bytes(body_buf.freeze()))
    }
}

fn copy_chunks_into_arena(
    arena: Option<(
        &std::sync::Arc<velda_core::memory::MemoryArena>,
        velda_core::memory::OwnerId,
    )>,
    chunks: &[&[u8]],
) -> Option<Body> {
    let (arena, owner) = arena?;
    let total_len: usize = chunks.iter().map(|c| c.len()).sum();
    if total_len == 0 {
        return Some(Body::Empty);
    }
    if total_len <= 64 * 1024 {
        let mut region = arena.acquire(
            owner,
            total_len.div_ceil(velda_core::memory::PAGE_SIZE),
            velda_core::memory::FLAG_LOCAL,
        )?;
        let buf = region.as_mut_slice();
        let mut offset = 0;
        for chunk in chunks {
            buf[offset..offset + chunk.len()].copy_from_slice(chunk);
            offset += chunk.len();
        }
        return Some(Body::from_region(region, total_len));
    }
    None
}

#[inline]
pub fn extract_host<'a>(headers: &'a HeaderWorkspace, uri: &'a Uri) -> Option<&'a str> {
    if crate::headers::h2_has_bit(headers.proto_mask(), crate::headers::H2_BIT_HOST)
        && let Some(h) = headers
            .get_prehashed(&crate::headers::H2_KEY_HOST)
            .and_then(|v| v.to_str().ok())
    {
        return Some(h);
    }
    uri.authority().map(|a| a.as_str()).or_else(|| uri.host())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_priority() {
        assert_eq!(std::mem::size_of::<Http2Priority>(), 2);
        assert_eq!(
            Http2Priority::from_header_bytes(b""),
            Http2Priority::DEFAULT
        );
        assert_eq!(
            Http2Priority::from_header_bytes(b"u=9"),
            Http2Priority::DEFAULT
        );
        assert_eq!(
            Http2Priority::from_header_bytes(b"u=1, i"),
            Http2Priority {
                urgency: 1,
                incremental: true,
            }
        );
        assert_eq!(
            Http2Priority::from_header_bytes(b"i=?1, u=2"),
            Http2Priority {
                urgency: 2,
                incremental: true,
            }
        );
        assert_eq!(
            Http2Priority::from_header_bytes(b"u=5, i=?0"),
            Http2Priority {
                urgency: 5,
                incremental: false,
            }
        );
    }

    #[test]
    fn extract_host_precedence() {
        let mut ws = HeaderWorkspace::empty(4);
        let uri: Uri = "https://authority.example.com:8443/path".parse().unwrap();
        assert_eq!(
            super::extract_host(&ws, &uri),
            Some("authority.example.com:8443")
        );

        ws.insert(
            http::header::HOST,
            http::HeaderValue::from_static("header.example.com"),
        );
        assert_eq!(super::extract_host(&ws, &uri), Some("header.example.com"));
    }
}
