use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use velda_etp::connect::EtpStream;
use velda_etp::{EtpBackend, EtpInstance};

use crate::cache::{SemanticRecord, decode_semantic_record, encode_semantic_record};
use crate::is_allowed_quota_etp_kind;
use crate::quota::WindowKind;

const ETP_OP_TIMEOUT: Duration = Duration::from_secs(3);
const ETP_PING_TIMEOUT: Duration = Duration::from_millis(800);

#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct QuotaSyncOp<'a> {
    pub key_id: &'a str,
    pub bucket_id: u64,
    pub delta: i64,
    pub window: WindowKind,
    pub set_expire: bool,
}

const _: () = {
    assert!(std::mem::size_of::<QuotaSyncOp<'static>>() == 40);
};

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
        let mut out = Vec::with_capacity(1);
        self.sync_batch(
            &[QuotaSyncOp {
                key_id,
                window,
                bucket_id,
                delta,
                set_expire: true,
            }],
            &mut out,
        )
        .await?;
        out.first().copied().ok_or("missing batch sync result")
    }

    pub async fn ping(&self) -> Result<(), &'static str> {
        match tokio::time::timeout(ETP_PING_TIMEOUT, self.ping_inner()).await {
            Ok(res) => res,
            Err(_) => Err("quota etp ping timeout"),
        }
    }

    async fn ping_inner(&self) -> Result<(), &'static str> {
        match &self.etp.backend {
            EtpBackend::Valkey(p) => {
                let mut lease = p.acquire().await.map_err(|_| "valkey acquire failed")?;
                let res = exec_resp2_ping(&mut lease).await;
                if res.is_err() {
                    lease.recreate_in_background();
                }
                res
            }
            EtpBackend::Redis(p) => {
                let mut lease = p.acquire().await.map_err(|_| "redis acquire failed")?;
                let res = exec_resp2_ping(&mut lease).await;
                if res.is_err() {
                    lease.recreate_in_background();
                }
                res
            }
            EtpBackend::Dragonfly(p) => {
                let mut lease = p.acquire().await.map_err(|_| "dragonfly acquire failed")?;
                let res = exec_resp2_ping(&mut lease).await;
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
                let res = exec_resp2_ping(&mut lease).await;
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
                let res = exec_resp2_ping(&mut lease).await;
                if res.is_err() {
                    lease.recreate_in_background();
                }
                res
            }
            EtpBackend::Upstash(p) => {
                let mut lease = p.acquire().await.map_err(|_| "upstash acquire failed")?;
                let res = exec_upstash_ping(
                    &mut lease,
                    &p.config.host_header,
                    &p.config.base_path,
                    &p.config.token,
                )
                .await;
                if res.is_err() {
                    lease.recreate_in_background();
                }
                res
            }
            EtpBackend::Postgres(p) => {
                let mut lease = p.acquire().await.map_err(|_| "postgres acquire failed")?;
                let mut sink = Vec::new();
                let res = pg_simple_query_rows(&mut lease, "SELECT 1", &mut sink).await;
                if res.is_err() {
                    lease.recreate_in_background();
                }
                res
            }
            EtpBackend::MySql(p) => {
                let mut lease = p.acquire().await.map_err(|_| "mysql acquire failed")?;
                let res = mysql_com_query(&mut lease, "SELECT 1").await.map(|_| ());
                if res.is_err() {
                    lease.recreate_in_background();
                }
                res
            }
            _ => Err("unsupported quota etp kind"),
        }
    }

    /// Pipelined asynchronous batch sync against Tier-1 ETP storage.
    /// Executes all `ops` in a single connection lease (and a single network RTT
    /// on RESP2 KV, Upstash, and PostgreSQL).
    pub async fn sync_batch(
        &self,
        ops: &[QuotaSyncOp<'_>],
        out_used: &mut Vec<i64>,
    ) -> Result<(), &'static str> {
        out_used.clear();
        if ops.is_empty() {
            return Ok(());
        }
        for op in ops {
            if !is_safe_key_slug(op.key_id) {
                return Err("invalid ai key slug");
            }
        }
        out_used.reserve(ops.len());
        match tokio::time::timeout(ETP_OP_TIMEOUT, self.sync_batch_inner(ops, out_used)).await {
            Ok(res) => res,
            Err(_) => Err("quota etp timeout"),
        }
    }

    async fn sync_batch_inner(
        &self,
        ops: &[QuotaSyncOp<'_>],
        out_used: &mut Vec<i64>,
    ) -> Result<(), &'static str> {
        match &self.etp.backend {
            EtpBackend::Valkey(p) => {
                let mut lease = p.acquire().await.map_err(|_| "valkey acquire failed")?;
                let res = exec_resp2_batch(&mut lease, ops, out_used).await;
                if res.is_err() {
                    lease.recreate_in_background();
                }
                res
            }
            EtpBackend::Redis(p) => {
                let mut lease = p.acquire().await.map_err(|_| "redis acquire failed")?;
                let res = exec_resp2_batch(&mut lease, ops, out_used).await;
                if res.is_err() {
                    lease.recreate_in_background();
                }
                res
            }
            EtpBackend::Dragonfly(p) => {
                let mut lease = p.acquire().await.map_err(|_| "dragonfly acquire failed")?;
                let res = exec_resp2_batch(&mut lease, ops, out_used).await;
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
                let res = exec_resp2_batch(&mut lease, ops, out_used).await;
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
                let res = exec_resp2_batch(&mut lease, ops, out_used).await;
                if res.is_err() {
                    lease.recreate_in_background();
                }
                res
            }
            EtpBackend::Upstash(p) => {
                let mut lease = p.acquire().await.map_err(|_| "upstash acquire failed")?;
                let res = exec_upstash_batch(
                    &mut lease,
                    &p.config.host_header,
                    &p.config.base_path,
                    &p.config.token,
                    p.config.key_prefix.as_deref(),
                    ops,
                    out_used,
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
                let res = exec_pg_batch_upsert(&mut lease, ops, out_used).await;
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
                let res = exec_mysql_batch_upsert(&mut lease, ops, out_used).await;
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

async fn exec_resp2_ping(stream: &mut EtpStream) -> Result<(), &'static str> {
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

async fn exec_resp2_batch(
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
async fn exec_upstash_ping(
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

async fn exec_upstash_batch(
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

async fn pg_simple_query_rows(
    stream: &mut EtpStream,
    sql: &str,
    out_rows: &mut Vec<i64>,
) -> Result<(), &'static str> {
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
            b'D' if payload.len() >= 6 => {
                let col_len = i32::from_be_bytes([payload[2], payload[3], payload[4], payload[5]]);
                if col_len > 0
                    && payload.len() >= 6 + col_len as usize
                    && let Some(val) = std::str::from_utf8(&payload[6..6 + col_len as usize])
                        .ok()
                        .and_then(|s| s.parse::<i64>().ok())
                {
                    out_rows.push(val);
                }
            }
            b'E' => {
                had_error = true;
            }
            b'Z' => {
                if had_error {
                    return Err("pg query error");
                }
                return Ok(());
            }
            _ => {}
        }
    }
}

async fn exec_pg_ddl(stream: &mut EtpStream) -> Result<(), &'static str> {
    let ddl = "CREATE TABLE IF NOT EXISTS velda_ai_quota (key_id TEXT NOT NULL, window_kind SMALLINT NOT NULL, bucket_id BIGINT NOT NULL, used_tokens BIGINT NOT NULL DEFAULT 0, PRIMARY KEY (key_id, window_kind, bucket_id))";
    let mut sink = Vec::new();
    pg_simple_query_rows(stream, ddl, &mut sink).await
}

async fn exec_pg_batch_upsert(
    stream: &mut EtpStream,
    ops: &[QuotaSyncOp<'_>],
    out_used: &mut Vec<i64>,
) -> Result<(), &'static str> {
    let mut sql = String::with_capacity(192 + ops.len() * 48);
    sql.push_str(
        "INSERT INTO velda_ai_quota (key_id, window_kind, bucket_id, used_tokens) VALUES ",
    );
    for (idx, op) in ops.iter().enumerate() {
        if idx > 0 {
            sql.push(',');
        }
        let w = op.window as u8;
        sql.push_str(&format!(
            "('{}',{w},{},{})",
            op.key_id, op.bucket_id, op.delta
        ));
    }
    sql.push_str(
        " ON CONFLICT (key_id, window_kind, bucket_id) DO UPDATE SET used_tokens = velda_ai_quota.used_tokens + EXCLUDED.used_tokens RETURNING used_tokens",
    );
    pg_simple_query_rows(stream, &sql, out_used).await?;
    if out_used.len() != ops.len() {
        return Err("pg batch returning row count mismatch");
    }
    Ok(())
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

async fn exec_mysql_batch_upsert(
    stream: &mut EtpStream,
    ops: &[QuotaSyncOp<'_>],
    out_used: &mut Vec<i64>,
) -> Result<(), &'static str> {
    for op in ops {
        let w = op.window as u8;
        let ins = format!(
            "INSERT INTO velda_ai_quota (key_id, window_kind, bucket_id, used_tokens) VALUES ('{}', {w}, {}, {}) ON DUPLICATE KEY UPDATE used_tokens = used_tokens + VALUES(used_tokens)",
            op.key_id, op.bucket_id, op.delta
        );
        mysql_com_query(stream, &ins).await?;
        let sel = format!(
            "SELECT used_tokens FROM velda_ai_quota WHERE key_id = '{}' AND window_kind = {w} AND bucket_id = {}",
            op.key_id, op.bucket_id
        );
        let used = mysql_com_query(stream, &sel)
            .await?
            .ok_or("mysql missing select row")?;
        out_used.push(used);
    }
    Ok(())
}

pub struct AiCacheStore {
    etp: Arc<EtpInstance>,
}

impl AiCacheStore {
    pub fn new(etp: Arc<EtpInstance>) -> Result<Self, String> {
        if !is_allowed_quota_etp_kind(etp.kind) {
            return Err(format!(
                "AI cache vector_etp_id '{}' has unsupported kind '{}' (requires KV or SQL storage ETP)",
                etp.id, etp.kind
            ));
        }
        Ok(Self { etp })
    }

    pub async fn put_semantic_batch(
        &self,
        items: &[(u128, SemanticRecord)],
        max_candidates: usize,
        ttl_secs: u64,
    ) -> Result<(), &'static str> {
        if items.is_empty() {
            return Ok(());
        }
        match tokio::time::timeout(
            ETP_OP_TIMEOUT,
            self.put_batch_inner(items, max_candidates.max(1), ttl_secs.max(1)),
        )
        .await
        {
            Ok(res) => res,
            Err(_) => Err("cache etp put timeout"),
        }
    }

    pub async fn fetch_namespace(
        &self,
        namespace_hash: u128,
        max_candidates: usize,
        now_sec: u64,
    ) -> Result<Vec<SemanticRecord>, &'static str> {
        let key = format_sc_key(namespace_hash);
        let key_str = std::str::from_utf8(&key).unwrap_or("");
        match tokio::time::timeout(
            ETP_OP_TIMEOUT,
            self.fetch_inner(key_str, max_candidates.max(1), now_sec),
        )
        .await
        {
            Ok(res) => res,
            Err(_) => Err("cache etp fetch timeout"),
        }
    }

    async fn put_batch_inner(
        &self,
        items: &[(u128, SemanticRecord)],
        max_candidates: usize,
        ttl_secs: u64,
    ) -> Result<(), &'static str> {
        match &self.etp.backend {
            EtpBackend::Valkey(p) => {
                let mut lease = p.acquire().await.map_err(|_| "valkey acquire failed")?;
                let res =
                    exec_resp2_cache_put_batch(&mut lease, items, max_candidates, ttl_secs).await;
                if res.is_err() {
                    lease.recreate_in_background();
                }
                res
            }
            EtpBackend::Redis(p) => {
                let mut lease = p.acquire().await.map_err(|_| "redis acquire failed")?;
                let res =
                    exec_resp2_cache_put_batch(&mut lease, items, max_candidates, ttl_secs).await;
                if res.is_err() {
                    lease.recreate_in_background();
                }
                res
            }
            EtpBackend::Dragonfly(p) => {
                let mut lease = p.acquire().await.map_err(|_| "dragonfly acquire failed")?;
                let res =
                    exec_resp2_cache_put_batch(&mut lease, items, max_candidates, ttl_secs).await;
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
                let res =
                    exec_resp2_cache_put_batch(&mut lease, items, max_candidates, ttl_secs).await;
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
                let res =
                    exec_resp2_cache_put_batch(&mut lease, items, max_candidates, ttl_secs).await;
                if res.is_err() {
                    lease.recreate_in_background();
                }
                res
            }
            _ => Ok(()),
        }
    }

    async fn fetch_inner(
        &self,
        key: &str,
        max_candidates: usize,
        now_sec: u64,
    ) -> Result<Vec<SemanticRecord>, &'static str> {
        match &self.etp.backend {
            EtpBackend::Valkey(p) => {
                let mut lease = p.acquire().await.map_err(|_| "valkey acquire failed")?;
                let res = exec_resp2_cache_fetch(&mut lease, key, max_candidates, now_sec).await;
                if res.is_err() {
                    lease.recreate_in_background();
                }
                res
            }
            EtpBackend::Redis(p) => {
                let mut lease = p.acquire().await.map_err(|_| "redis acquire failed")?;
                let res = exec_resp2_cache_fetch(&mut lease, key, max_candidates, now_sec).await;
                if res.is_err() {
                    lease.recreate_in_background();
                }
                res
            }
            EtpBackend::Dragonfly(p) => {
                let mut lease = p.acquire().await.map_err(|_| "dragonfly acquire failed")?;
                let res = exec_resp2_cache_fetch(&mut lease, key, max_candidates, now_sec).await;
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
                let res = exec_resp2_cache_fetch(&mut lease, key, max_candidates, now_sec).await;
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
                let res = exec_resp2_cache_fetch(&mut lease, key, max_candidates, now_sec).await;
                if res.is_err() {
                    lease.recreate_in_background();
                }
                res
            }
            _ => Ok(Vec::new()),
        }
    }
}

#[inline]
fn format_sc_key(ns: u128) -> [u8; 44] {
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

async fn exec_resp2_cache_put_batch(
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

async fn exec_resp2_cache_fetch(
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
