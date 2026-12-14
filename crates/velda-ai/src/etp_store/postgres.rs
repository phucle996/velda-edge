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
