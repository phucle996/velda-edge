use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use velda_etp::connect::EtpStream;
use velda_etp::{EtpBackend, EtpInstance};

use crate::is_allowed_quota_etp_kind;
use crate::quota::WindowKind;

const ETP_OP_TIMEOUT: Duration = Duration::from_secs(3);

pub struct AiQuotaStore {
    etp: Arc<EtpInstance>,
    schema_ready: AtomicBool,
}

impl AiQuotaStore {
    pub fn new(etp: Arc<EtpInstance>) -> Result<Self, String> {
        if !is_allowed_quota_etp_kind(etp.kind) {
            return Err(format!(
                "AI quota_etp_id '{}' has unsupported kind '{}' (requires KV or SQL storage ETP)",
                etp.id, etp.kind
            ));
        }
        Ok(Self {
            etp,
            schema_ready: AtomicBool::new(false),
        })
    }

    #[inline]
    pub fn etp_id(&self) -> &str {
        &self.etp.id
    }

    pub async fn sync_delta(
        &self,
        key_id: &str,
        window: WindowKind,
        bucket_id: u64,
        delta: i64,
    ) -> Result<i64, &'static str> {
        if !is_safe_key_slug(key_id) {
            return Err("invalid ai key slug");
        }
        let ttl = window.ttl_secs();
        match tokio::time::timeout(
            ETP_OP_TIMEOUT,
            self.sync_delta_inner(key_id, window, bucket_id, delta, ttl),
        )
        .await
        {
            Ok(res) => res,
            Err(_) => Err("quota etp timeout"),
        }
    }

    async fn sync_delta_inner(
        &self,
        key_id: &str,
        window: WindowKind,
        bucket_id: u64,
        delta: i64,
        ttl: u64,
    ) -> Result<i64, &'static str> {
        match &self.etp.backend {
            EtpBackend::Valkey(p) => {
                let mut lease = p.acquire().await.map_err(|_| "valkey acquire failed")?;
                let res = exec_resp2_incr(&mut lease, key_id, window, bucket_id, delta, ttl).await;
                if res.is_err() {
                    lease.recreate_in_background();
                }
                res
            }
            EtpBackend::Redis(p) => {
                let mut lease = p.acquire().await.map_err(|_| "redis acquire failed")?;
                let res = exec_resp2_incr(&mut lease, key_id, window, bucket_id, delta, ttl).await;
                if res.is_err() {
                    lease.recreate_in_background();
                }
                res
            }
            EtpBackend::Dragonfly(p) => {
                let mut lease = p.acquire().await.map_err(|_| "dragonfly acquire failed")?;
                let res = exec_resp2_incr(&mut lease, key_id, window, bucket_id, delta, ttl).await;
                if res.is_err() {
                    lease.recreate_in_background();
                }
                res
            }
            EtpBackend::AwsElastiCache(p) => {
                let mut lease = p
                    .acquire()
                    .await
                    .map_err(|_| "elasticache acquire failed")?;
                let res = exec_resp2_incr(&mut lease, key_id, window, bucket_id, delta, ttl).await;
                if res.is_err() {
                    lease.recreate_in_background();
                }
                res
            }
            EtpBackend::GcpMemorystore(p) => {
                let mut lease = p
                    .acquire()
                    .await
                    .map_err(|_| "memorystore acquire failed")?;
                let res = exec_resp2_incr(&mut lease, key_id, window, bucket_id, delta, ttl).await;
                if res.is_err() {
                    lease.recreate_in_background();
                }
                res
            }
            EtpBackend::Upstash(p) => {
                let mut lease = p.acquire().await.map_err(|_| "upstash acquire failed")?;
                let res = exec_upstash_incr(
                    &mut lease,
                    &p.config.host_header,
                    &p.config.base_path,
                    &p.config.token,
                    p.config.key_prefix.as_deref(),
                    key_id,
                    window,
                    bucket_id,
                    delta,
                    ttl,
                )
                .await;
                if res.is_err() {
                    lease.recreate_in_background();
                }
                res
            }
            EtpBackend::Postgres(p) => {
                let mut lease = p.acquire().await.map_err(|_| "postgres acquire failed")?;
                if !self.schema_ready.load(Ordering::Acquire) {
                    if exec_pg_ddl(&mut lease).await.is_ok() {
                        self.schema_ready.store(true, Ordering::Release);
                    } else {
                        lease.recreate_in_background();
                        return Err("postgres ddl failed");
                    }
                }
                let res = exec_pg_upsert(&mut lease, key_id, window, bucket_id, delta).await;
                if res.is_err() {
                    lease.recreate_in_background();
                }
                res
            }
            EtpBackend::MySql(p) => {
                let mut lease = p.acquire().await.map_err(|_| "mysql acquire failed")?;
                if !self.schema_ready.load(Ordering::Acquire) {
                    if exec_mysql_ddl(&mut lease).await.is_ok() {
                        self.schema_ready.store(true, Ordering::Release);
                    } else {
                        lease.recreate_in_background();
                        return Err("mysql ddl failed");
                    }
                }
                let res = exec_mysql_upsert(&mut lease, key_id, window, bucket_id, delta).await;
                if res.is_err() {
                    lease.recreate_in_background();
                }
                res
            }
            _ => Err("unsupported quota etp kind"),
        }
    }
}

#[inline]
fn is_safe_key_slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
}

fn format_kv_key(prefix: Option<&str>, key_id: &str, window: WindowKind, bucket_id: u64) -> String {
    let mut b_buf = itoa::Buffer::new();
    let b_str = b_buf.format(bucket_id);
    match prefix {
        Some(p) if !p.is_empty() => {
            format!("{p}:velda:ai:q:{key_id}:{}:{b_str}", window.label())
        }
        _ => format!("velda:ai:q:{key_id}:{}:{b_str}", window.label()),
    }
}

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
    let mut tmp = [0u8; 256];
    loop {
        if let Some(pos) = buf.windows(2).position(|w| w == b"\r\n") {
            let line = buf[..pos].to_vec();
            buf.drain(..pos + 2);
            return Ok(line);
        }
        if buf.len() > 16 * 1024 {
            return Err("resp line overflow");
        }
        let n = stream.read(&mut tmp).await.map_err(|_| "resp read error")?;
        if n == 0 {
            return Err("resp eof");
        }
        buf.extend_from_slice(&tmp[..n]);
    }
}

async fn exec_resp2_incr(
    stream: &mut EtpStream,
    key_id: &str,
    window: WindowKind,
    bucket_id: u64,
    delta: i64,
    ttl: u64,
) -> Result<i64, &'static str> {
    let key = format_kv_key(None, key_id, window, bucket_id);
    let mut d_buf = itoa::Buffer::new();
    let d_str = d_buf.format(delta);
    let mut t_buf = itoa::Buffer::new();
    let t_str = t_buf.format(ttl);

    let mut wire = Vec::with_capacity(192);
    push_resp_cmd(&mut wire, &[b"INCRBY", key.as_bytes(), d_str.as_bytes()]);
    push_resp_cmd(&mut wire, &[b"EXPIRE", key.as_bytes(), t_str.as_bytes()]);

    stream
        .write_all(&wire)
        .await
        .map_err(|_| "resp write error")?;
    stream.flush().await.map_err(|_| "resp flush error")?;

    let mut rbuf = Vec::with_capacity(128);
    let l1 = read_resp_line(stream, &mut rbuf).await?;
    let _l2 = read_resp_line(stream, &mut rbuf).await?;

    if l1.first() != Some(&b':') {
        return Err("resp unexpected reply");
    }
    std::str::from_utf8(&l1[1..])
        .ok()
        .and_then(|s| s.parse::<i64>().ok())
        .ok_or("resp parse integer failed")
}

#[allow(clippy::too_many_arguments)]
async fn exec_upstash_incr(
    stream: &mut EtpStream,
    host_header: &str,
    base_path: &str,
    token: &str,
    key_prefix: Option<&str>,
    key_id: &str,
    window: WindowKind,
    bucket_id: u64,
    delta: i64,
    ttl: u64,
) -> Result<i64, &'static str> {
    let key = format_kv_key(key_prefix, key_id, window, bucket_id);
    let body = format!(r#"[["INCRBY","{key}",{delta}],["EXPIRE","{key}",{ttl}]]"#);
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

    let mut resp = Vec::with_capacity(512);
    let mut tmp = [0u8; 512];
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
    parse_first_json_result_i64(payload).ok_or("upstash result parse failed")
}

fn parse_first_json_result_i64(bytes: &[u8]) -> Option<i64> {
    let needle = b"\"result\":";
    let pos = bytes.windows(needle.len()).position(|w| w == needle)?;
    let mut i = pos + needle.len();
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
    Some(if neg { -v } else { v })
}

async fn pg_simple_query(stream: &mut EtpStream, sql: &str) -> Result<Option<i64>, &'static str> {
    let sql_bytes = sql.as_bytes();
    let len = (4 + sql_bytes.len() + 1) as u32;
    let mut frame = Vec::with_capacity(5 + sql_bytes.len() + 1);
    frame.push(b'Q');
    frame.extend_from_slice(&len.to_be_bytes());
    frame.extend_from_slice(sql_bytes);
    frame.push(0);

    stream
        .write_all(&frame)
        .await
        .map_err(|_| "pg write error")?;
    stream.flush().await.map_err(|_| "pg flush error")?;

    let mut hdr = [0u8; 5];
    let mut payload = Vec::with_capacity(256);
    let mut first_val: Option<i64> = None;
    let mut had_error = false;

    loop {
        stream
            .read_exact(&mut hdr)
            .await
            .map_err(|_| "pg read header error")?;
        let tag = hdr[0];
        let msg_len = u32::from_be_bytes([hdr[1], hdr[2], hdr[3], hdr[4]]) as usize;
        if !(4..=1024 * 1024).contains(&msg_len) {
            return Err("pg invalid message length");
        }
        payload.resize(msg_len - 4, 0);
        stream
            .read_exact(&mut payload)
            .await
            .map_err(|_| "pg read body error")?;

        match tag {
            b'D' if first_val.is_none() && payload.len() >= 6 => {
                let col_len = i32::from_be_bytes([payload[2], payload[3], payload[4], payload[5]]);
                if col_len > 0 && payload.len() >= 6 + col_len as usize {
                    first_val = std::str::from_utf8(&payload[6..6 + col_len as usize])
                        .ok()
                        .and_then(|s| s.parse::<i64>().ok());
                }
            }
            b'E' => {
                had_error = true;
            }
            b'Z' => {
                if had_error {
                    return Err("pg query error");
                }
                return Ok(first_val);
            }
            _ => {}
        }
    }
}

async fn exec_pg_ddl(stream: &mut EtpStream) -> Result<(), &'static str> {
    let ddl = "CREATE TABLE IF NOT EXISTS velda_ai_quota (key_id TEXT NOT NULL, window_kind SMALLINT NOT NULL, bucket_id BIGINT NOT NULL, used_tokens BIGINT NOT NULL DEFAULT 0, PRIMARY KEY (key_id, window_kind, bucket_id))";
    pg_simple_query(stream, ddl).await.map(|_| ())
}

async fn exec_pg_upsert(
    stream: &mut EtpStream,
    key_id: &str,
    window: WindowKind,
    bucket_id: u64,
    delta: i64,
) -> Result<i64, &'static str> {
    let w = window as u8;
    let sql = format!(
        "INSERT INTO velda_ai_quota (key_id, window_kind, bucket_id, used_tokens) VALUES ('{key_id}', {w}, {bucket_id}, {delta}) ON CONFLICT (key_id, window_kind, bucket_id) DO UPDATE SET used_tokens = velda_ai_quota.used_tokens + EXCLUDED.used_tokens RETURNING used_tokens"
    );
    pg_simple_query(stream, &sql)
        .await?
        .ok_or("pg missing returning row")
}

async fn mysql_read_packet(stream: &mut EtpStream) -> Result<Vec<u8>, &'static str> {
    let mut hdr = [0u8; 4];
    stream
        .read_exact(&mut hdr)
        .await
        .map_err(|_| "mysql read hdr error")?;
    let len = (hdr[0] as usize) | ((hdr[1] as usize) << 8) | ((hdr[2] as usize) << 16);
    if len > 1024 * 1024 {
        return Err("mysql packet too large");
    }
    let mut body = vec![0u8; len];
    stream
        .read_exact(&mut body)
        .await
        .map_err(|_| "mysql read body error")?;
    Ok(body)
}

async fn mysql_com_query(stream: &mut EtpStream, sql: &str) -> Result<Option<i64>, &'static str> {
    let payload_len = 1 + sql.len();
    let mut pkt = Vec::with_capacity(4 + payload_len);
    pkt.push((payload_len & 0xff) as u8);
    pkt.push(((payload_len >> 8) & 0xff) as u8);
    pkt.push(((payload_len >> 16) & 0xff) as u8);
    pkt.push(0);
    pkt.push(0x03);
    pkt.extend_from_slice(sql.as_bytes());

    stream
        .write_all(&pkt)
        .await
        .map_err(|_| "mysql write error")?;
    stream.flush().await.map_err(|_| "mysql flush error")?;

    let first = mysql_read_packet(stream).await?;
    if first.is_empty() {
        return Err("mysql empty packet");
    }
    match first[0] {
        0x00 => Ok(None),
        0xff => Err("mysql error packet"),
        col_count => {
            for _ in 0..col_count {
                let _ = mysql_read_packet(stream).await?;
            }
            let maybe_eof = mysql_read_packet(stream).await?;
            let mut val = None;
            let mut cur = if maybe_eof.first() == Some(&0xfe) && maybe_eof.len() < 9 {
                mysql_read_packet(stream).await?
            } else {
                maybe_eof
            };
            loop {
                if cur.first() == Some(&0xfe) && cur.len() < 9 {
                    break;
                }
                if cur.first() == Some(&0xff) {
                    return Err("mysql row error");
                }
                if val.is_none() && cur.len() >= 2 {
                    let slen = cur[0] as usize;
                    if slen < 0xfb && cur.len() > slen {
                        val = std::str::from_utf8(&cur[1..1 + slen])
                            .ok()
                            .and_then(|s| s.parse::<i64>().ok());
                    }
                }
                cur = mysql_read_packet(stream).await?;
            }
            Ok(val)
        }
    }
}

async fn exec_mysql_ddl(stream: &mut EtpStream) -> Result<(), &'static str> {
    let ddl = "CREATE TABLE IF NOT EXISTS velda_ai_quota (key_id VARCHAR(128) NOT NULL, window_kind TINYINT NOT NULL, bucket_id BIGINT NOT NULL, used_tokens BIGINT NOT NULL DEFAULT 0, PRIMARY KEY (key_id, window_kind, bucket_id))";
    mysql_com_query(stream, ddl).await.map(|_| ())
}

async fn exec_mysql_upsert(
    stream: &mut EtpStream,
    key_id: &str,
    window: WindowKind,
    bucket_id: u64,
    delta: i64,
) -> Result<i64, &'static str> {
    let w = window as u8;
    let ins = format!(
        "INSERT INTO velda_ai_quota (key_id, window_kind, bucket_id, used_tokens) VALUES ('{key_id}', {w}, {bucket_id}, {delta}) ON DUPLICATE KEY UPDATE used_tokens = used_tokens + VALUES(used_tokens)"
    );
    mysql_com_query(stream, &ins).await?;
    let sel = format!(
        "SELECT used_tokens FROM velda_ai_quota WHERE key_id = '{key_id}' AND window_kind = {w} AND bucket_id = {bucket_id}"
    );
    mysql_com_query(stream, &sel)
        .await?
        .ok_or("mysql missing select row")
}
