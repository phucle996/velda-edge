use velda_etp::connect::EtpStream;

use crate::cache::{SemanticRecord, decode_semantic_record, encode_semantic_record};

use super::{QuotaSyncOp, format_kv_key};

fn push_resp_cmd(out: &mut Vec<u8>, parts: &[&[u8]]) {
    let mut ibuf = itoa::Buffer::new();
    out.push(b'*');
    out.extend_from_slice(ibuf.format(parts.len()).as_bytes());
    out.extend_from_slice(b"\r\n");
    for p in parts {
        out.push(b'$');
        out.extend_from_slice(ibuf.format(p.len()).as_bytes());
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(p);
        out.extend_from_slice(b"\r\n");
    }
}

async fn read_resp_line(
    stream: &mut EtpStream,
    buf: &mut Vec<u8>,
) -> Result<Vec<u8>, &'static str> {
    let mut tmp = [0u8; 512];
    loop {
        if let Some(pos) = buf.windows(2).position(|w| w == b"\r\n") {
            let line = buf[..pos].to_vec();
            buf.drain(..pos + 2);
            return Ok(line);
        }
        if buf.len() > 64 * 1024 {
            return Err("resp line overflow");
        }
        let n = stream.read(&mut tmp).await.map_err(|_| "resp read error")?;
        if n == 0 {
            return Err("resp eof");
        }
        buf.extend_from_slice(&tmp[..n]);
    }
}

pub(super) async fn exec_resp2_ping(stream: &mut EtpStream) -> Result<(), &'static str> {
    stream
        .write_all(b"*1\r\n$4\r\nPING\r\n")
        .await
        .map_err(|_| "resp ping write error")?;
    stream.flush().await.map_err(|_| "resp ping flush error")?;
    let mut rbuf = Vec::with_capacity(32);
    let line = read_resp_line(stream, &mut rbuf).await?;
    if line.first() == Some(&b'+') || line.first() == Some(&b'$') {
        Ok(())
    } else {
        Err("resp ping unexpected reply")
    }
}

pub(super) async fn exec_resp2_batch(
    stream: &mut EtpStream,
    ops: &[QuotaSyncOp<'_>],
    out_used: &mut Vec<i64>,
) -> Result<(), &'static str> {
    let mut wire = Vec::with_capacity(ops.len() * 128);
    let mut d_buf = itoa::Buffer::new();
    let mut t_buf = itoa::Buffer::new();

    for op in ops {
        let key = format_kv_key(None, op.key_id, op.window, op.bucket_id);
        let d_str = d_buf.format(op.delta);
        push_resp_cmd(&mut wire, &[b"INCRBY", key.as_bytes(), d_str.as_bytes()]);
        if op.set_expire {
            let t_str = t_buf.format(op.window.ttl_secs());
            push_resp_cmd(&mut wire, &[b"EXPIRE", key.as_bytes(), t_str.as_bytes()]);
        }
    }

    stream
        .write_all(&wire)
        .await
        .map_err(|_| "resp write error")?;
    stream.flush().await.map_err(|_| "resp flush error")?;

    let mut rbuf = Vec::with_capacity(ops.len() * 24 + 64);
    for op in ops {
        let l1 = read_resp_line(stream, &mut rbuf).await?;
        if op.set_expire {
            let _l2 = read_resp_line(stream, &mut rbuf).await?;
        }
        if l1.first() != Some(&b':') {
            return Err("resp unexpected reply");
        }
        let used = std::str::from_utf8(&l1[1..])
            .ok()
            .and_then(|s| s.parse::<i64>().ok())
            .ok_or("resp parse integer failed")?;
        out_used.push(used);
    }
    Ok(())
}

#[inline]
pub(super) fn format_sc_key(ns: u128) -> [u8; 44] {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = [0u8; 44];
    out[..12].copy_from_slice(b"velda:ai:sc:");
    let bytes = ns.to_be_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        out[12 + i * 2] = HEX[(b >> 4) as usize];
        out[12 + i * 2 + 1] = HEX[(b & 0x0f) as usize];
    }
    out
}

pub(super) async fn exec_resp2_cache_put_batch(
    stream: &mut EtpStream,
    items: &[(u128, SemanticRecord)],
    max_candidates: usize,
    ttl_secs: u64,
) -> Result<(), &'static str> {
    let mut cmd = Vec::with_capacity(items.len() * 2048);
    let mut rec_wire = Vec::with_capacity(2048);
    let mut seen_ns: Vec<u128> = Vec::with_capacity(items.len().min(32));

    for (ns, rec) in items {
        let key = format_sc_key(*ns);
        encode_semantic_record(rec, &mut rec_wire);
        push_resp_cmd(&mut cmd, &[b"LPUSH", &key, &rec_wire]);
        if !seen_ns.contains(ns) {
            seen_ns.push(*ns);
        }
    }

    let mut ibuf1 = itoa::Buffer::new();
    let mut ibuf2 = itoa::Buffer::new();
    let stop_str = ibuf1.format(max_candidates.saturating_sub(1));
    let ttl_str = ibuf2.format(ttl_secs);
    for &ns in &seen_ns {
        let key = format_sc_key(ns);
        push_resp_cmd(&mut cmd, &[b"LTRIM", &key, b"0", stop_str.as_bytes()]);
        push_resp_cmd(&mut cmd, &[b"EXPIRE", &key, ttl_str.as_bytes()]);
    }

    stream
        .write_all(&cmd)
        .await
        .map_err(|_| "resp cache put write error")?;
    stream
        .flush()
        .await
        .map_err(|_| "resp cache put flush error")?;

    let mut rbuf = Vec::with_capacity(items.len() * 16 + seen_ns.len() * 32 + 64);
    for _ in 0..items.len() {
        let l = read_resp_line(stream, &mut rbuf).await?;
        if l.first() != Some(&b':') {
            return Err("resp cache put unexpected lpush reply");
        }
    }
    for _ in 0..seen_ns.len() {
        let l_trim = read_resp_line(stream, &mut rbuf).await?;
        let l_exp = read_resp_line(stream, &mut rbuf).await?;
        if l_trim.first() != Some(&b'+') || l_exp.first() != Some(&b':') {
            return Err("resp cache put unexpected trim/expire reply");
        }
    }
    Ok(())
}

async fn read_resp_exact(
    stream: &mut EtpStream,
    buf: &mut Vec<u8>,
    n: usize,
) -> Result<Vec<u8>, &'static str> {
    let mut tmp = [0u8; 4096];
    while buf.len() < n {
        let got = stream
            .read(&mut tmp)
            .await
            .map_err(|_| "resp bulk read error")?;
        if got == 0 {
            return Err("resp bulk eof");
        }
        buf.extend_from_slice(&tmp[..got]);
    }
    let out = buf[..n].to_vec();
    buf.drain(..n);
    Ok(out)
}

pub(super) async fn exec_resp2_cache_fetch(
    stream: &mut EtpStream,
    key: &str,
    max_candidates: usize,
    now_sec: u64,
) -> Result<Vec<SemanticRecord>, &'static str> {
    let mut cmd = Vec::with_capacity(128);
    let mut ibuf = itoa::Buffer::new();
    let stop_idx = max_candidates.saturating_sub(1);
    push_resp_cmd(
        &mut cmd,
        &[
            b"LRANGE",
            key.as_bytes(),
            b"0",
            ibuf.format(stop_idx).as_bytes(),
        ],
    );
    stream
        .write_all(&cmd)
        .await
        .map_err(|_| "resp cache fetch write error")?;
    stream
        .flush()
        .await
        .map_err(|_| "resp cache fetch flush error")?;

    let mut rbuf = Vec::with_capacity(8192);
    let head = read_resp_line(stream, &mut rbuf).await?;
    if head.first() != Some(&b'*') {
        return Err("resp cache fetch expected array");
    }
    let count: isize = std::str::from_utf8(&head[1..])
        .ok()
        .and_then(|s| s.parse().ok())
        .ok_or("resp cache fetch bad count")?;
    if count <= 0 {
        return Ok(Vec::new());
    }
    let mut out = Vec::with_capacity((count as usize).min(max_candidates));
    for _ in 0..count {
        let bline = read_resp_line(stream, &mut rbuf).await?;
        if bline.first() != Some(&b'$') {
            return Err("resp cache fetch expected bulk string");
        }
        let blen: isize = std::str::from_utf8(&bline[1..])
            .ok()
            .and_then(|s| s.parse().ok())
            .ok_or("resp cache fetch bad bulk len")?;
        if blen < 0 {
            continue;
        }
        let raw = read_resp_exact(stream, &mut rbuf, (blen as usize) + 2).await?;
        let body = &raw[..blen as usize];
        if let Some(rec) = decode_semantic_record(body)
            && rec.expires_at_sec > now_sec
        {
            out.push(rec);
        }
    }
    Ok(out)
}
