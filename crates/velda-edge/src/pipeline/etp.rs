use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use velda_container::{MAX_ETP_REQUEST_BYTES, decode_etp_request, encode_etp_response_into};
use velda_etp::EtpInvokeReq;
use velda_sock::Connection;

use crate::runtime::SharedRuntime;
use crate::runtime::pipeline::L4TcpConfig;

pub const VETP_MAGIC: [u8; 4] = *b"VETP";
pub const VETP_VERSION: u8 = 0x01;
pub const VETP_FLAG_PING: u16 = 0x0001;

pub const VETP_GW_OK: u8 = 0;
pub const VETP_GW_AUTH_FAIL: u8 = 1;
pub const VETP_GW_BAD_FRAME: u8 = 3;

const REQ_HDR_LEN: usize = 52;
const RESP_HDR_LEN: usize = 12;
const MAX_KEY_LEN: usize = 128;
const MAX_CLOCK_SKEW_SECS: i64 = 60;
const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(120);

pub async fn handle_l4_etp(
    connection: Connection,
    listener_id: Arc<str>,
    tls_enabled: bool,
    config: L4TcpConfig,
    shared_runtime: SharedRuntime,
) {
    let listener_hash = velda_core::fnv1a_hash_32(listener_id.as_ref());
    let idle_timeout = config.idle_timeout.unwrap_or(DEFAULT_IDLE_TIMEOUT);

    if tls_enabled {
        let rt = shared_runtime.load();
        let Some(tls_server) = rt.tls_server.as_ref() else {
            tracing::error!(
                listener = %listener_id,
                "TLS enabled on ETP listener, but no TLS server engine is compiled"
            );
            return;
        };
        let accepted = match tls_server.accept(connection).await {
            Ok(a) => a,
            Err(e) => {
                tracing::debug!(listener = %listener_id, error = %e, "ETP listener TLS handshake failed");
                return;
            }
        };
        drop(rt);
        serve_vetp_stream(accepted.stream, listener_hash, idle_timeout, shared_runtime).await;
    } else {
        serve_vetp_stream(
            connection.stream,
            listener_hash,
            idle_timeout,
            shared_runtime,
        )
        .await;
    }
}

async fn serve_vetp_stream<S>(
    mut stream: S,
    listener_hash: u32,
    idle_timeout: Duration,
    shared_runtime: SharedRuntime,
) where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut hdr = [0u8; REQ_HDR_LEN];
    let mut key_buf = [0u8; MAX_KEY_LEN];
    let mut payload = Vec::with_capacity(1024);
    let mut resp_buf = Vec::with_capacity(1024);

    loop {
        match tokio::time::timeout(idle_timeout, stream.read_exact(&mut hdr)).await {
            Ok(Ok(_)) => {}
            Ok(Err(_)) | Err(_) => return,
        }

        if hdr[0..4] != VETP_MAGIC || hdr[4] != VETP_VERSION {
            let _ = write_vetp_resp(&mut stream, VETP_GW_BAD_FRAME, b"invalid magic/version").await;
            return;
        }
        let key_len = hdr[5] as usize;
        if key_len == 0 || key_len > MAX_KEY_LEN {
            let _ = write_vetp_resp(&mut stream, VETP_GW_BAD_FRAME, b"invalid key length").await;
            return;
        }
        let flags_le = [hdr[6], hdr[7]];
        let flags = u16::from_le_bytes(flags_le);
        let ts_le: [u8; 8] = [
            hdr[8], hdr[9], hdr[10], hdr[11], hdr[12], hdr[13], hdr[14], hdr[15],
        ];
        let ts_secs = i64::from_le_bytes(ts_le);
        let mut sig = [0u8; 32];
        sig.copy_from_slice(&hdr[16..48]);
        let payload_len = u32::from_le_bytes([hdr[48], hdr[49], hdr[50], hdr[51]]) as usize;
        if payload_len > MAX_ETP_REQUEST_BYTES {
            let _ = write_vetp_resp(&mut stream, VETP_GW_BAD_FRAME, b"payload too large").await;
            return;
        }

        match tokio::time::timeout(idle_timeout, stream.read_exact(&mut key_buf[..key_len])).await {
            Ok(Ok(_)) => {}
            Ok(Err(_)) | Err(_) => return,
        }
        payload.resize(payload_len, 0);
        if payload_len > 0 {
            match tokio::time::timeout(idle_timeout, stream.read_exact(&mut payload)).await {
                Ok(Ok(_)) => {}
                Ok(Err(_)) | Err(_) => return,
            }
        }

        let Ok(conn_key) = std::str::from_utf8(&key_buf[..key_len]) else {
            let _ = write_vetp_resp(&mut stream, VETP_GW_BAD_FRAME, b"invalid utf8 key").await;
            return;
        };

        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        if now_secs.abs_diff(ts_secs) > MAX_CLOCK_SKEW_SECS as u64 {
            let _ = write_vetp_resp(&mut stream, VETP_GW_AUTH_FAIL, b"expired timestamp").await;
            return;
        }

        let rt = shared_runtime.load();
        let auth_frame = crate::runtime::etp_router::VetpAuthFrame {
            version: hdr[4],
            flags_le: &flags_le,
            conn_key,
            ts_le: &ts_le,
            payload: &payload,
            sig: &sig,
        };
        let Some(target) = rt
            .etp_router
            .authenticate(listener_hash, &auth_frame, now_secs)
        else {
            let _ = write_vetp_resp(&mut stream, VETP_GW_AUTH_FAIL, b"unauthorized").await;
            return;
        };

        if (flags & VETP_FLAG_PING) != 0 {
            let etp_id_len = target.etp_id.len();
            resp_buf.clear();
            resp_buf.reserve(RESP_HDR_LEN + etp_id_len);
            resp_buf.extend_from_slice(&VETP_MAGIC);
            resp_buf.push(VETP_VERSION);
            resp_buf.push(VETP_GW_OK);
            resp_buf.extend_from_slice(&0u16.to_le_bytes());
            resp_buf.extend_from_slice(&(etp_id_len as u32).to_le_bytes());
            resp_buf.extend_from_slice(target.etp_id.as_bytes());
            drop(rt);
            if payload.capacity() > 65_536 {
                payload.clear();
                payload.shrink_to(4096);
            }
            if stream.write_all(&resp_buf).await.is_err() || stream.flush().await.is_err() {
                return;
            }
            continue;
        }

        let inst = Arc::clone(&target.instance);
        drop(rt);

        let Ok(decoded) = decode_etp_request(&payload) else {
            let _ = write_vetp_resp(&mut stream, VETP_GW_BAD_FRAME, b"malformed etp request").await;
            return;
        };
        let invoke_req = EtpInvokeReq {
            verb: decoded.verb,
            flags: decoded.flags,
            target: decoded.target,
            meta: &decoded.meta,
            body: decoded.body,
        };
        let resp = inst.invoke(&invoke_req).await;
        if payload.capacity() > 65_536 {
            payload.clear();
            payload.shrink_to(4096);
        }
        resp_buf.clear();
        resp_buf.resize(RESP_HDR_LEN, 0);
        encode_etp_response_into(
            resp.status,
            resp.flags,
            &resp.meta,
            &resp.body,
            &mut resp_buf,
        );
        let body_len = (resp_buf.len() - RESP_HDR_LEN) as u32;
        resp_buf[0..4].copy_from_slice(&VETP_MAGIC);
        resp_buf[4] = VETP_VERSION;
        resp_buf[5] = VETP_GW_OK;
        resp_buf[6..8].copy_from_slice(&0u16.to_le_bytes());
        resp_buf[8..12].copy_from_slice(&body_len.to_le_bytes());
        if stream.write_all(&resp_buf).await.is_err() || stream.flush().await.is_err() {
            return;
        }
        if resp_buf.capacity() > 65_536 {
            resp_buf.clear();
            resp_buf.shrink_to(4096);
        }
    }
}

async fn write_vetp_resp<S>(
    stream: &mut S,
    gw_status: u8,
    payload: &[u8],
) -> Result<(), std::io::Error>
where
    S: AsyncWrite + Unpin,
{
    let mut hdr = [0u8; RESP_HDR_LEN];
    hdr[0..4].copy_from_slice(&VETP_MAGIC);
    hdr[4] = VETP_VERSION;
    hdr[5] = gw_status;
    hdr[6..8].copy_from_slice(&0u16.to_le_bytes());
    hdr[8..12].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    stream.write_all(&hdr).await?;
    if !payload.is_empty() {
        stream.write_all(payload).await?;
    }
    stream.flush().await
}
