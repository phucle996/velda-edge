use bytes::{BufMut, BytesMut};
use tokio::io::{AsyncWrite, AsyncWriteExt};
use velda_core::Body;

use crate::outcome::Http1Outcome;

#[cold]
#[inline(never)]
pub(crate) fn cold_parse_error(msg: impl Into<String>) -> Http1Outcome {
    Http1Outcome::Parse(msg.into())
}

#[cold]
#[inline(never)]
fn cold_chunked_error(msg: &'static str) -> Http1Outcome {
    Http1Outcome::InvalidChunkedEncoding(msg.into())
}

#[cold]
#[inline(never)]
pub(crate) fn cold_smuggling_error(msg: &'static str) -> Http1Outcome {
    Http1Outcome::SmugglingDetected(msg.into())
}

#[inline]
fn find_strict_crlf(data: &[u8]) -> Result<Option<usize>, Http1Outcome> {
    let Some(pos) = memchr::memchr2(b'\r', b'\n', data) else {
        return Ok(None);
    };
    if data.get(pos) == Some(&b'\n') {
        return Err(cold_chunked_error("Bare LF in chunked framing"));
    }
    let Some(&next) = data.get(pos + 1) else {
        return Ok(None);
    };
    if next != b'\n' {
        return Err(cold_chunked_error("Stray CR without LF in chunked framing"));
    }
    Ok(Some(pos))
}

fn consume_chunk_trailers(trailer_data: &[u8]) -> Result<Option<usize>, Http1Outcome> {
    let mut off = 0usize;
    loop {
        let Some(rem) = trailer_data.get(off..) else {
            return Ok(None);
        };
        let Some(crlf) = find_strict_crlf(rem)? else {
            if off.saturating_add(rem.len()) > 8192 {
                return Err(cold_chunked_error(
                    "Chunk trailer fields exceed 8KB limit without CRLF",
                ));
            }
            return Ok(None);
        };
        if crlf == 0 {
            return Ok(Some(off + 2));
        }
        let Some(line) = rem.get(..crlf) else {
            return Err(cold_chunked_error("Malformed chunk trailer field"));
        };
        if matches!(line.first(), None | Some(b' ' | b'\t')) || memchr::memchr(b':', line).is_none()
        {
            return Err(cold_chunked_error("Malformed chunk trailer field"));
        }
        off = off.saturating_add(crlf + 2);
        if off > 8192 {
            return Err(cold_chunked_error("Chunk trailer fields exceed 8KB limit"));
        }
    }
}

const HEX_TABLE: [u8; 256] = {
    let mut t = [0xFF; 256];
    let mut i = 0u8;
    while i < 10 {
        t[(b'0' + i) as usize] = i;
        i += 1;
    }
    i = 0;
    while i < 6 {
        t[(b'a' + i) as usize] = 10 + i;
        t[(b'A' + i) as usize] = 10 + i;
        i += 1;
    }
    t
};

const DEC_TABLE: [u8; 256] = {
    let mut t = [0xFF; 256];
    let mut i = 0u8;
    while i < 10 {
        t[(b'0' + i) as usize] = i;
        i += 1;
    }
    t
};

#[inline]
fn parse_hex_usize(bytes: &[u8], has_ext: bool) -> Result<usize, Http1Outcome> {
    let mut trimmed = bytes;
    if has_ext {
        while let Some((&b, rest)) = trimmed.split_last() {
            if b == b' ' || b == b'\t' {
                trimmed = rest;
            } else {
                break;
            }
        }
    }
    if trimmed.is_empty() {
        return Err(cold_chunked_error("Empty chunk size line"));
    }

    let mut val: usize = 0;
    for &b in trimmed {
        let digit = HEX_TABLE[b as usize];
        if digit == 0xFF {
            return Err(cold_chunked_error("Invalid hex chunk size character"));
        }
        val = val
            .checked_shl(4)
            .and_then(|v| v.checked_add(digit as usize))
            .ok_or_else(|| cold_chunked_error("Chunk size integer overflow"))?;
    }
    Ok(val)
}

#[inline]
pub fn parse_ascii_digits(bytes: &[u8]) -> Result<usize, Http1Outcome> {
    let mut start = 0;
    while start < bytes.len() && (bytes[start] == b' ' || bytes[start] == b'\t') {
        start += 1;
    }
    let mut end = bytes.len();
    while end > start && (bytes[end - 1] == b' ' || bytes[end - 1] == b'\t') {
        end -= 1;
    }
    let trimmed = &bytes[start..end];
    if trimmed.is_empty() {
        return Err(cold_parse_error("Empty Content-Length header"));
    }

    let mut val: usize = 0;
    for &b in trimmed {
        let digit = DEC_TABLE[b as usize];
        if digit == 0xFF {
            return Err(cold_parse_error("Invalid non-digit in Content-Length"));
        }
        val = val
            .checked_mul(10)
            .and_then(|v| v.checked_add(digit as usize))
            .ok_or_else(|| cold_parse_error("Content-Length integer overflow"))?;
    }
    Ok(val)
}

pub fn parse_chunked_body(
    data: &[u8],
    max_body_size: usize,
) -> Result<Option<(usize, Body)>, Http1Outcome> {
    let mut offset = 0usize;
    let mut total_body_len: usize = 0;
    let mut memoized_chunks = [(0usize, 0usize); 16];
    let mut chunk_count = 0usize;
    let mut overflowed_chunks = false;

    loop {
        let Some(remaining) = data.get(offset..) else {
            return Ok(None);
        };
        let Some(crlf_pos) = find_strict_crlf(remaining)? else {
            if remaining.len() > 4096 {
                return Err(cold_chunked_error(
                    "Chunk header line exceeds 4KB limit without CRLF",
                ));
            }
            if total_body_len.saturating_add(remaining.len()) > max_body_size.saturating_add(4096) {
                return Err(Http1Outcome::PayloadTooLarge(
                    total_body_len.saturating_add(remaining.len()),
                ));
            }
            return Ok(None);
        };
        let Some(line) = remaining.get(..crlf_pos) else {
            return Err(cold_chunked_error("Invalid chunk header"));
        };
        let (size_part, has_ext) = match memchr::memchr(b';', line) {
            Some(semi) => (line.get(..semi).unwrap_or(line), true),
            None => (line, false),
        };
        let chunk_size = parse_hex_usize(size_part, has_ext)?;
        offset = offset.saturating_add(crlf_pos + 2);

        if chunk_size == 0 {
            let Some(trailer_rem) = data.get(offset..) else {
                return Ok(None);
            };
            let Some(consumed) = consume_chunk_trailers(trailer_rem)? else {
                return Ok(None);
            };
            offset = offset.saturating_add(consumed);
            break;
        }

        total_body_len = total_body_len
            .checked_add(chunk_size)
            .ok_or(Http1Outcome::PayloadTooLarge(usize::MAX))?;
        if total_body_len > max_body_size {
            return Err(Http1Outcome::PayloadTooLarge(total_body_len));
        }

        let wire_chunk_len = chunk_size
            .checked_add(2)
            .ok_or(Http1Outcome::PayloadTooLarge(usize::MAX))?;
        let Some(after_hdr) = data.get(offset..) else {
            return Ok(None);
        };
        let Some((_, after_payload)) = after_hdr.split_at_checked(chunk_size) else {
            if total_body_len.saturating_add(after_hdr.len()) > max_body_size.saturating_add(4096) {
                return Err(Http1Outcome::PayloadTooLarge(
                    total_body_len.saturating_add(after_hdr.len()),
                ));
            }
            return Ok(None);
        };
        let Some((crlf, _)) = after_payload.split_at_checked(2) else {
            if total_body_len.saturating_add(after_hdr.len()) > max_body_size.saturating_add(4096) {
                return Err(Http1Outcome::PayloadTooLarge(
                    total_body_len.saturating_add(after_hdr.len()),
                ));
            }
            return Ok(None);
        };
        if crlf != b"\r\n" {
            return Err(Http1Outcome::InvalidChunkedEncoding(
                "Missing CRLF after chunk data".into(),
            ));
        }

        if let Some(slot) = memoized_chunks.get_mut(chunk_count) {
            *slot = (offset, chunk_size);
            chunk_count += 1;
        } else {
            overflowed_chunks = true;
        }

        offset = offset.saturating_add(wire_chunk_len);
    }

    if total_body_len == 0 {
        return Ok(Some((offset, Body::Empty)));
    }

    let mut body_bytes = BytesMut::with_capacity(total_body_len);
    if !overflowed_chunks {
        if let Some(chunks) = memoized_chunks.get(..chunk_count) {
            for &(start, len) in chunks {
                if let Some(slice) = start.checked_add(len).and_then(|end| data.get(start..end)) {
                    body_bytes.extend_from_slice(slice);
                }
            }
        }
    } else {
        let mut read_offset = 0usize;
        while let Some(remaining) = data.get(read_offset..) {
            let Some(crlf_pos) = find_strict_crlf(remaining)? else {
                break;
            };
            let Some(line) = remaining.get(..crlf_pos) else {
                break;
            };
            let (size_part, has_ext) = match memchr::memchr(b';', line) {
                Some(semi) => (line.get(..semi).unwrap_or(line), true),
                None => (line, false),
            };
            let chunk_size = parse_hex_usize(size_part, has_ext)?;
            read_offset = read_offset.saturating_add(crlf_pos + 2);
            if chunk_size == 0 {
                break;
            }
            if let Some(slice) = read_offset
                .checked_add(chunk_size)
                .and_then(|end| data.get(read_offset..end))
            {
                body_bytes.extend_from_slice(slice);
            }
            read_offset = read_offset.saturating_add(chunk_size).saturating_add(2);
        }
    }

    Ok(Some((offset, Body::Bytes(body_bytes.freeze()))))
}

pub type ParsedChunk<'a> = (usize, &'a [u8], bool);

pub(crate) fn decode_chunk(
    buf: &mut BytesMut,
) -> Result<Option<Option<bytes::Bytes>>, Http1Outcome> {
    use bytes::Buf;
    if buf.is_empty() {
        return Ok(None);
    }
    let Some(crlf_pos) = find_strict_crlf(buf)? else {
        if buf.len() > 4096 {
            return Err(cold_chunked_error(
                "Chunk header line exceeds 4KB limit without CRLF",
            ));
        }
        return Ok(None);
    };
    let line = &buf[..crlf_pos];
    let (size_part, has_ext) = match memchr::memchr(b';', line) {
        Some(semi) => (&line[..semi], true),
        None => (line, false),
    };
    let chunk_size = parse_hex_usize(size_part, has_ext)?;
    let header_len = crlf_pos + 2;

    if chunk_size == 0 {
        let Some(consumed) = consume_chunk_trailers(&buf[header_len..])? else {
            return Ok(None);
        };
        buf.advance(header_len + consumed);
        return Ok(Some(None));
    }

    let data_end = header_len
        .checked_add(chunk_size)
        .ok_or_else(|| cold_chunked_error("Chunk size integer overflow"))?;
    let needed = data_end
        .checked_add(2)
        .ok_or_else(|| cold_chunked_error("Chunk size integer overflow"))?;
    if buf.len() < needed {
        return Ok(None);
    }

    if &buf[data_end..needed] != b"\r\n" {
        return Err(Http1Outcome::InvalidChunkedEncoding(
            "Missing CRLF after chunk data".into(),
        ));
    }

    buf.advance(header_len);
    let chunk = if chunk_size <= 4096 && buf.capacity() >= 16384 {
        let b = bytes::Bytes::copy_from_slice(&buf[..chunk_size]);
        buf.advance(chunk_size);
        b
    } else {
        buf.split_to(chunk_size).freeze()
    };
    buf.advance(2);
    Ok(Some(Some(chunk)))
}

pub fn parse_single_chunk(data: &[u8]) -> Result<Option<ParsedChunk<'_>>, Http1Outcome> {
    if data.is_empty() {
        return Ok(None);
    }
    let Some(crlf_pos) = find_strict_crlf(data)? else {
        if data.len() > 4096 {
            return Err(cold_chunked_error(
                "Chunk header line exceeds 4KB limit without CRLF",
            ));
        }
        return Ok(None);
    };
    let Some(line) = data.get(..crlf_pos) else {
        return Err(cold_chunked_error("Invalid chunk header"));
    };
    let (size_part, has_ext) = match memchr::memchr(b';', line) {
        Some(semi) => (line.get(..semi).unwrap_or(line), true),
        None => (line, false),
    };
    let chunk_size = parse_hex_usize(size_part, has_ext)?;
    let header_len = crlf_pos + 2;
    let Some(after_hdr) = data.get(header_len..) else {
        return Ok(None);
    };

    if chunk_size == 0 {
        let Some(consumed) = consume_chunk_trailers(after_hdr)? else {
            return Ok(None);
        };
        return Ok(Some((header_len.saturating_add(consumed), &[], true)));
    }

    let data_end = header_len
        .checked_add(chunk_size)
        .ok_or_else(|| cold_chunked_error("Chunk size integer overflow"))?;
    let needed = data_end
        .checked_add(2)
        .ok_or_else(|| cold_chunked_error("Chunk size integer overflow"))?;
    let Some((payload, rest)) = after_hdr.split_at_checked(chunk_size) else {
        return Ok(None);
    };
    let Some((crlf, _)) = rest.split_at_checked(2) else {
        return Ok(None);
    };
    if crlf != b"\r\n" {
        return Err(Http1Outcome::InvalidChunkedEncoding(
            "Missing CRLF after chunk data".into(),
        ));
    }

    Ok(Some((needed, payload, false)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProgressiveChunkState {
    Header,
    Payload { remaining: usize },
    TrailingCrlf,
    Done,
}

#[derive(Debug, Clone)]
pub struct ProgressiveChunkDecoder {
    state: ProgressiveChunkState,
}

impl Default for ProgressiveChunkDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl ProgressiveChunkDecoder {
    #[inline]
    pub const fn new() -> Self {
        Self {
            state: ProgressiveChunkState::Header,
        }
    }

    #[inline]
    pub fn is_done(&self) -> bool {
        self.state == ProgressiveChunkState::Done
    }

    pub fn decode_step(
        &mut self,
        buf: &mut BytesMut,
    ) -> Result<Option<bytes::Bytes>, Http1Outcome> {
        use bytes::Buf;
        loop {
            match self.state {
                ProgressiveChunkState::Header => {
                    if buf.is_empty() {
                        return Ok(None);
                    }
                    let Some(crlf_pos) = find_strict_crlf(buf)? else {
                        if buf.len() > 4096 {
                            return Err(cold_chunked_error(
                                "Chunk header line exceeds 4KB limit without CRLF",
                            ));
                        }
                        return Ok(None);
                    };
                    let Some(line) = buf.get(..crlf_pos) else {
                        return Err(cold_chunked_error("Invalid chunk header"));
                    };
                    let (size_part, has_ext) = match memchr::memchr(b';', line) {
                        Some(semi) => (line.get(..semi).unwrap_or(line), true),
                        None => (line, false),
                    };
                    let chunk_size = parse_hex_usize(size_part, has_ext)?;
                    let header_len = crlf_pos + 2;

                    if chunk_size == 0 {
                        let Some(trailer_rem) = buf.get(header_len..) else {
                            return Ok(None);
                        };
                        let Some(consumed) = consume_chunk_trailers(trailer_rem)? else {
                            return Ok(None);
                        };
                        buf.advance(header_len + consumed);
                        self.state = ProgressiveChunkState::Done;
                        return Ok(None);
                    }

                    buf.advance(header_len);
                    self.state = ProgressiveChunkState::Payload {
                        remaining: chunk_size,
                    };
                }
                ProgressiveChunkState::Payload { ref mut remaining } => {
                    if buf.is_empty() {
                        return Ok(None);
                    }
                    let available = buf.len().min(*remaining);
                    let payload = if available <= 4096 && buf.capacity() >= 16384 {
                        let b = bytes::Bytes::copy_from_slice(buf.get(..available).unwrap_or(&[]));
                        buf.advance(available);
                        b
                    } else {
                        buf.split_to(available).freeze()
                    };
                    *remaining -= available;
                    if *remaining == 0 {
                        self.state = ProgressiveChunkState::TrailingCrlf;
                    }
                    return Ok(Some(payload));
                }
                ProgressiveChunkState::TrailingCrlf => {
                    let Some(crlf) = buf.get(..2) else {
                        return Ok(None);
                    };
                    if crlf != b"\r\n" {
                        return Err(Http1Outcome::InvalidChunkedEncoding(
                            "Missing CRLF after chunk data".into(),
                        ));
                    }
                    buf.advance(2);
                    self.state = ProgressiveChunkState::Header;
                }
                ProgressiveChunkState::Done => {
                    return Ok(None);
                }
            }
        }
    }
}

#[inline]
pub(crate) fn format_hex_crlf(mut val: usize, buf: &mut [u8; 32]) -> usize {
    const HEX_CHARS: &[u8; 16] = b"0123456789ABCDEF";
    if val == 0 {
        buf[0] = b'0';
        buf[1] = b'\r';
        buf[2] = b'\n';
        return 3;
    }
    let mut temp = [0u8; 16];
    let mut i = 0;
    while val > 0 {
        temp[i] = HEX_CHARS[val & 0xF];
        val >>= 4;
        i += 1;
    }
    let mut out_idx = 0;
    while i > 0 {
        i -= 1;
        buf[out_idx] = temp[i];
        out_idx += 1;
    }
    buf[out_idx] = b'\r';
    buf[out_idx + 1] = b'\n';
    out_idx + 2
}

#[inline]
pub fn encode_chunk(chunk: &[u8], dst: &mut BytesMut) {
    if chunk.is_empty() {
        return;
    }
    let mut hex_buf = [0u8; 32];
    let len = format_hex_crlf(chunk.len(), &mut hex_buf);
    dst.reserve(len + chunk.len() + 2);
    dst.put_slice(&hex_buf[..len]);
    dst.extend_from_slice(chunk);
    dst.put_slice(b"\r\n");
}

#[inline]
pub fn encode_chunked_end(dst: &mut BytesMut) {
    dst.put_slice(b"0\r\n\r\n");
}

pub async fn send_chunk<W>(stream: &mut W, chunk: &[u8]) -> Result<(), Http1Outcome>
where
    W: AsyncWrite + Unpin,
{
    if chunk.is_empty() {
        return Ok(());
    }
    use std::io::IoSlice;
    let mut header = [0u8; 32];
    let header_len = format_hex_crlf(chunk.len(), &mut header);

    let total_len = header_len + chunk.len() + 2;
    let mut written = 0;

    while written < total_len {
        let n = if written < header_len {
            let active = [
                IoSlice::new(&header[written..header_len]),
                IoSlice::new(chunk),
                IoSlice::new(b"\r\n"),
            ];
            stream
                .write_vectored(&active)
                .await
                .map_err(Http1Outcome::Io)?
        } else if written < header_len + chunk.len() {
            let chunk_offset = written - header_len;
            let active = [IoSlice::new(&chunk[chunk_offset..]), IoSlice::new(b"\r\n")];
            stream
                .write_vectored(&active)
                .await
                .map_err(Http1Outcome::Io)?
        } else {
            let crlf_offset = written - (header_len + chunk.len());
            stream
                .write(&b"\r\n"[crlf_offset..])
                .await
                .map_err(Http1Outcome::Io)?
        };

        if n == 0 {
            return Err(Http1Outcome::Io(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "failed to write whole buffer",
            )));
        }
        written += n;
    }
    Ok(())
}

pub async fn send_chunked_end<W>(stream: &mut W) -> Result<(), Http1Outcome>
where
    W: AsyncWrite + Unpin,
{
    stream
        .write_all(b"0\r\n\r\n")
        .await
        .map_err(Http1Outcome::Io)?;
    Ok(())
}

pub async fn send_coalesced_chunks<W>(
    stream: &mut W,
    chunks: &[bytes::Bytes],
) -> Result<(), Http1Outcome>
where
    W: AsyncWrite + Unpin,
{
    if chunks.is_empty() {
        return Ok(());
    }
    if chunks.len() == 1 {
        return send_chunk(stream, &chunks[0]).await;
    }

    use std::io::IoSlice;

    for batch in chunks.chunks(32) {
        let total_payload_len: usize = batch.iter().map(|c| c.len()).sum();
        if total_payload_len == 0 {
            continue;
        }

        let mut header = [0u8; 32];
        let header_len = format_hex_crlf(total_payload_len, &mut header);

        let total_wire_len = header_len + total_payload_len + 2;
        let mut written = 0;

        let mut slices = [IoSlice::new(&[]); 34];

        while written < total_wire_len {
            let mut slice_count = 0;
            let mut cursor_offset = 0;

            if written < header_len {
                slices[slice_count] = IoSlice::new(&header[written..header_len]);
                slice_count += 1;
            }
            cursor_offset += header_len;

            for chunk in batch {
                let chunk_end = cursor_offset + chunk.len();
                if written < chunk_end {
                    let start = written.saturating_sub(cursor_offset);
                    slices[slice_count] = IoSlice::new(&chunk[start..]);
                    slice_count += 1;
                }
                cursor_offset = chunk_end;
            }

            if written < total_wire_len {
                let start = written.saturating_sub(cursor_offset);
                if start < 2 {
                    slices[slice_count] = IoSlice::new(&b"\r\n"[start..]);
                    slice_count += 1;
                }
            }

            if slice_count == 0 {
                break;
            }

            let n = stream
                .write_vectored(&slices[..slice_count])
                .await
                .map_err(Http1Outcome::Io)?;
            if n == 0 {
                return Err(Http1Outcome::Io(std::io::Error::new(
                    std::io::ErrorKind::WriteZero,
                    "failed to write whole buffer",
                )));
            }
            written += n;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progressive_chunk_decoder() {
        let mut decoder = ProgressiveChunkDecoder::new();
        let mut buf = BytesMut::from(&b"A\r\n12345"[..]);

        assert_eq!(
            decoder.decode_step(&mut buf).unwrap().as_deref(),
            Some(&b"12345"[..])
        );
        assert!(!decoder.is_done());
        assert!(decoder.decode_step(&mut buf).unwrap().is_none());

        buf.extend_from_slice(b"67890\r\n4\r\nabcd\r\n0\r\nX-Checksum: 1234\r\n\r\n");
        assert_eq!(
            decoder.decode_step(&mut buf).unwrap().as_deref(),
            Some(&b"67890"[..])
        );
        assert_eq!(
            decoder.decode_step(&mut buf).unwrap().as_deref(),
            Some(&b"abcd"[..])
        );
        assert!(decoder.decode_step(&mut buf).unwrap().is_none());
        assert!(decoder.is_done());
    }
}
