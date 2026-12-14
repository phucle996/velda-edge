use velda_etp::connect::EtpStream;

use super::QuotaSyncOp;

pub(super) async fn pg_simple_query_rows(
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

pub(super) async fn exec_pg_ddl(stream: &mut EtpStream) -> Result<(), &'static str> {
    let ddl = "CREATE TABLE IF NOT EXISTS velda_ai_quota (key_id TEXT NOT NULL, window_kind SMALLINT NOT NULL, bucket_id BIGINT NOT NULL, used_tokens BIGINT NOT NULL DEFAULT 0, PRIMARY KEY (key_id, window_kind, bucket_id))";
    let mut sink = Vec::new();
    pg_simple_query_rows(stream, ddl, &mut sink).await
}

pub(super) async fn exec_pg_batch_upsert(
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

pub(super) async fn mysql_com_query(
    stream: &mut EtpStream,
    sql: &str,
) -> Result<Option<i64>, &'static str> {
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

pub(super) async fn exec_mysql_ddl(stream: &mut EtpStream) -> Result<(), &'static str> {
    let ddl = "CREATE TABLE IF NOT EXISTS velda_ai_quota (key_id VARCHAR(128) NOT NULL, window_kind TINYINT NOT NULL, bucket_id BIGINT NOT NULL, used_tokens BIGINT NOT NULL DEFAULT 0, PRIMARY KEY (key_id, window_kind, bucket_id))";
    mysql_com_query(stream, ddl).await.map(|_| ())
}

pub(super) async fn exec_mysql_batch_upsert(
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
