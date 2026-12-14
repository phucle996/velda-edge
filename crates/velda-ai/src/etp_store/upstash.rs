use velda_etp::connect::EtpStream;

use super::{QuotaSyncOp, format_kv_key};

pub(super) async fn exec_upstash_ping(
    stream: &mut EtpStream,
    host_header: &str,
    base_path: &str,
    token: &str,
) -> Result<(), &'static str> {
    let body = r#"[["PING"]]"#;
    let base = base_path.trim_end_matches('/');
    let path = format!("{base}/pipeline");
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: {host_header}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(req.as_bytes())
        .await
        .map_err(|_| "upstash ping write error")?;
    stream
        .flush()
        .await
        .map_err(|_| "upstash ping flush error")?;

    let mut resp = Vec::with_capacity(256);
    let mut tmp = [0u8; 256];
    let header_end = loop {
        if let Some(pos) = resp.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if resp.len() > 16 * 1024 {
            return Err("upstash header overflow");
        }
        let n = stream
            .read(&mut tmp)
            .await
            .map_err(|_| "upstash read error")?;
        if n == 0 {
            return Err("upstash eof");
        }
        resp.extend_from_slice(&tmp[..n]);
    };
    let head = std::str::from_utf8(&resp[..header_end]).map_err(|_| "upstash bad utf8")?;
    if !(head.starts_with("HTTP/1.1 200") || head.starts_with("HTTP/1.0 200")) {
        return Err("upstash ping non-200 status");
    }
    let content_len = head
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            if k.eq_ignore_ascii_case("content-length") {
                v.trim().parse::<usize>().ok()
            } else {
                None
            }
        })
        .unwrap_or(0);
    while resp.len() < header_end + content_len {
        let n = stream
            .read(&mut tmp)
            .await
            .map_err(|_| "upstash body read error")?;
        if n == 0 {
            break;
        }
        resp.extend_from_slice(&tmp[..n]);
    }
    Ok(())
}

pub(super) async fn exec_upstash_batch(
    stream: &mut EtpStream,
    host_header: &str,
    base_path: &str,
    token: &str,
    key_prefix: Option<&str>,
    ops: &[QuotaSyncOp<'_>],
    out_used: &mut Vec<i64>,
) -> Result<(), &'static str> {
    let mut body = String::with_capacity(ops.len() * 80 + 2);
    body.push('[');
    let mut first = true;
    for op in ops {
        if !first {
            body.push(',');
        }
        first = false;
        let key = format_kv_key(key_prefix, op.key_id, op.window, op.bucket_id);
        body.push_str(&format!(r#"["INCRBY","{key}",{}]"#, op.delta));
        if op.set_expire {
            let ttl = op.window.ttl_secs();
            body.push_str(&format!(r#",["EXPIRE","{key}",{ttl}]"#));
        }
    }
    body.push(']');

    let base = base_path.trim_end_matches('/');
    let path = format!("{base}/pipeline");
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: {host_header}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(req.as_bytes())
        .await
        .map_err(|_| "upstash write error")?;
    stream.flush().await.map_err(|_| "upstash flush error")?;

    let mut resp = Vec::with_capacity(512 + ops.len() * 32);
    let mut tmp = [0u8; 1024];
    let header_end = loop {
        if let Some(pos) = resp.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if resp.len() > 16 * 1024 {
            return Err("upstash header overflow");
        }
        let n = stream
            .read(&mut tmp)
            .await
            .map_err(|_| "upstash read error")?;
        if n == 0 {
            return Err("upstash eof");
        }
        resp.extend_from_slice(&tmp[..n]);
    };

    let head = std::str::from_utf8(&resp[..header_end]).map_err(|_| "upstash bad utf8")?;
    let status_ok = head.starts_with("HTTP/1.1 200") || head.starts_with("HTTP/1.0 200");
    if !status_ok {
        return Err("upstash non-200 status");
    }
    let content_len = head
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            if k.eq_ignore_ascii_case("content-length") {
                v.trim().parse::<usize>().ok()
            } else {
                None
            }
        })
        .unwrap_or(0);
    while resp.len() < header_end + content_len {
        let n = stream
            .read(&mut tmp)
            .await
            .map_err(|_| "upstash body read error")?;
        if n == 0 {
            break;
        }
        resp.extend_from_slice(&tmp[..n]);
    }
    let payload = &resp[header_end..];
    parse_upstash_batch_results_i64(payload, ops, out_used)
        .ok_or("upstash batch result parse failed")
}

fn parse_upstash_batch_results_i64(
    bytes: &[u8],
    ops: &[QuotaSyncOp<'_>],
    out: &mut Vec<i64>,
) -> Option<()> {
    let needle = b"\"result\":";
    let mut cursor = 0usize;
    for op in ops {
        let rel = bytes[cursor..]
            .windows(needle.len())
            .position(|w| w == needle)?;
        let mut i = cursor + rel + needle.len();
        while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'"') {
            i += 1;
        }
        let neg = if i < bytes.len() && bytes[i] == b'-' {
            i += 1;
            true
        } else {
            false
        };
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == start {
            return None;
        }
        let v = std::str::from_utf8(&bytes[start..i])
            .ok()?
            .parse::<i64>()
            .ok()?;
        out.push(if neg { -v } else { v });
        cursor = i;

        if op.set_expire {
            let skip = bytes[cursor..]
                .windows(needle.len())
                .position(|w| w == needle)?;
            cursor += skip + needle.len();
        }
    }
    Some(())
}
