pub const CONTAINER_LOG_HEADER_BYTES: usize = 24;
pub const CONTAINER_LOG_MAX_PAYLOAD_BYTES: usize = (1 << 19) - 1;
const TS_MASK: u64 = (1u64 << 44) - 1;
const TRUNCATED_BIT: u64 = 1u64 << 19;
const LEN_MASK: u64 = (1u64 << 19) - 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContainerLogFrameHeader {
    pub ts_epoch_ms: u64,
    pub request_id: u128,
    pub payload_len: u32,
    pub truncated: bool,
}

impl ContainerLogFrameHeader {
    #[inline(always)]
    pub const fn encode(self) -> [u8; CONTAINER_LOG_HEADER_BYTES] {
        let len = (self.payload_len as u64) & LEN_MASK;
        let trunc = if self.truncated { TRUNCATED_BIT } else { 0 };
        let word0 = ((self.ts_epoch_ms & TS_MASK) << 20) | trunc | len;
        let b0 = word0.to_le_bytes();
        let b1 = self.request_id.to_le_bytes();
        [
            b0[0], b0[1], b0[2], b0[3], b0[4], b0[5], b0[6], b0[7], b1[0], b1[1], b1[2], b1[3],
            b1[4], b1[5], b1[6], b1[7], b1[8], b1[9], b1[10], b1[11], b1[12], b1[13], b1[14],
            b1[15],
        ]
    }

    #[inline(always)]
    pub const fn decode(bytes: &[u8; CONTAINER_LOG_HEADER_BYTES]) -> Self {
        let word0 = u64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]);
        let request_id = u128::from_le_bytes([
            bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15],
            bytes[16], bytes[17], bytes[18], bytes[19], bytes[20], bytes[21], bytes[22], bytes[23],
        ]);
        Self {
            ts_epoch_ms: word0 >> 20,
            request_id,
            payload_len: (word0 & LEN_MASK) as u32,
            truncated: (word0 & TRUNCATED_BIT) != 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContainerLogEntry<'a> {
    pub ts_epoch_ms: u64,
    pub request_id: u128,
    pub truncated: bool,
    pub payload: &'a [u8],
}

pub struct ContainerLogEntryIter<'a> {
    buf: &'a [u8],
    cursor: usize,
}

impl<'a> ContainerLogEntryIter<'a> {
    #[inline(always)]
    pub const fn new(buf: &'a [u8]) -> Self {
        Self { buf, cursor: 0 }
    }
}

impl<'a> Iterator for ContainerLogEntryIter<'a> {
    type Item = ContainerLogEntry<'a>;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let rem = self.buf.len().checked_sub(self.cursor)?;
        if rem < CONTAINER_LOG_HEADER_BYTES {
            self.cursor = self.buf.len();
            return None;
        }
        let hdr_bytes: &[u8; CONTAINER_LOG_HEADER_BYTES] = self.buf
            [self.cursor..self.cursor + CONTAINER_LOG_HEADER_BYTES]
            .try_into()
            .ok()?;
        let hdr = ContainerLogFrameHeader::decode(hdr_bytes);
        let payload_start = self.cursor + CONTAINER_LOG_HEADER_BYTES;
        let payload_end = payload_start.checked_add(hdr.payload_len as usize)?;
        if payload_end > self.buf.len() {
            self.cursor = self.buf.len();
            return None;
        }
        self.cursor = payload_end;
        Some(ContainerLogEntry {
            ts_epoch_ms: hdr.ts_epoch_ms,
            request_id: hdr.request_id,
            truncated: hdr.truncated,
            payload: &self.buf[payload_start..payload_end],
        })
    }
}

#[inline]
pub fn format_iso8601_ms(ts_epoch_ms: u64, out: &mut [u8; 24]) -> &str {
    let total_secs = ts_epoch_ms / 1_000;
    let millis = (ts_epoch_ms % 1_000) as u32;
    let days = (total_secs / 86_400) as i64;
    let sod = (total_secs % 86_400) as u32;
    let hour = sod / 3_600;
    let min = (sod % 3_600) / 60;
    let sec = sod % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let year = (y + if m <= 2 { 1 } else { 0 }).clamp(0, 9999) as u32;

    out[0] = b'0' + (year / 1000) as u8;
    out[1] = b'0' + ((year / 100) % 10) as u8;
    out[2] = b'0' + ((year / 10) % 10) as u8;
    out[3] = b'0' + (year % 10) as u8;
    out[4] = b'-';
    out[5] = b'0' + (m / 10) as u8;
    out[6] = b'0' + (m % 10) as u8;
    out[7] = b'-';
    out[8] = b'0' + (d / 10) as u8;
    out[9] = b'0' + (d % 10) as u8;
    out[10] = b'T';
    out[11] = b'0' + (hour / 10) as u8;
    out[12] = b'0' + (hour % 10) as u8;
    out[13] = b':';
    out[14] = b'0' + (min / 10) as u8;
    out[15] = b'0' + (min % 10) as u8;
    out[16] = b':';
    out[17] = b'0' + (sec / 10) as u8;
    out[18] = b'0' + (sec % 10) as u8;
    out[19] = b'.';
    out[20] = b'0' + (millis / 100) as u8;
    out[21] = b'0' + ((millis / 10) % 10) as u8;
    out[22] = b'0' + (millis % 10) as u8;
    out[23] = b'Z';

    // SAFETY: Every byte written into `out` is ASCII digits or `-`, `T`, `:`, `.`, `Z`.
    unsafe { std::str::from_utf8_unchecked(out) }
}

pub fn format_container_log_entry_iso8601(
    ts_epoch_ms: u64,
    request_id: u128,
    payload: &[u8],
    out: &mut Vec<u8>,
) -> usize {
    if payload.is_empty() {
        return 0;
    }
    let mut ts_buf = [0u8; 24];
    format_iso8601_ms(ts_epoch_ms, &mut ts_buf);
    let req_buf = velda_core::request_id::to_hex_bytes(request_id);

    let mut lines = 0usize;
    let mut start = 0usize;
    while start < payload.len() {
        let end = match payload[start..].iter().position(|&b| b == b'\n') {
            Some(rel) => start + rel,
            None => payload.len(),
        };
        let mut line = &payload[start..end];
        if line.ends_with(b"\r") {
            line = &line[..line.len() - 1];
        }
        out.extend_from_slice(&ts_buf);
        out.push(b' ');
        out.extend_from_slice(&req_buf);
        out.push(b' ');
        out.extend_from_slice(line);
        out.push(b'\n');
        lines += 1;
        start = end.saturating_add(1);
    }
    lines
}

pub fn format_container_log_lines(
    ts_epoch_ms: u64,
    request_id: u128,
    payload: &[u8],
) -> Vec<String> {
    if payload.is_empty() {
        return Vec::new();
    }
    let mut buf = Vec::with_capacity(payload.len() + 64);
    format_container_log_entry_iso8601(ts_epoch_ms, request_id, payload, &mut buf);
    String::from_utf8_lossy(&buf)
        .lines()
        .map(ToOwned::to_owned)
        .collect()
}

pub fn format_container_log_batch_iso8601(batch_bytes: &[u8], out: &mut Vec<u8>) -> usize {
    let mut lines = 0usize;
    for entry in ContainerLogEntryIter::new(batch_bytes) {
        lines += format_container_log_entry_iso8601(
            entry.ts_epoch_ms,
            entry.request_id,
            entry.payload,
            out,
        );
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_roundtrip() {
        let hdr = ContainerLogFrameHeader {
            ts_epoch_ms: 1_796_878_749_123,
            request_id: 0x0194_a8f3_b2c1_d4e5_1122_3344_5566_7788,
            payload_len: 4096,
            truncated: true,
        };
        let raw = hdr.encode();
        assert_eq!(ContainerLogFrameHeader::decode(&raw), hdr);
    }

    #[test]
    fn iso8601_format() {
        let mut ts = [0u8; 24];
        assert_eq!(format_iso8601_ms(0, &mut ts), "1970-01-01T00:00:00.000Z");
        assert_eq!(
            format_iso8601_ms(1_735_689_599_987, &mut ts),
            "2024-12-31T23:59:59.987Z"
        );

        let mut out = Vec::new();
        let count = format_container_log_entry_iso8601(
            1_735_689_599_987,
            0x0102_0304_0506_0708_090a_0b0c_0d0e_0f10,
            b"line one\nline two\n",
            &mut out,
        );
        assert_eq!(count, 2);
        assert_eq!(
            std::str::from_utf8(&out).unwrap(),
            "2024-12-31T23:59:59.987Z 0102030405060708090a0b0c0d0e0f10 line one\n2024-12-31T23:59:59.987Z 0102030405060708090a0b0c0d0e0f10 line two\n"
        );
    }
}
