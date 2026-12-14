use velda_etp::connect::EtpStream;

use super::QuotaSyncOp;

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
