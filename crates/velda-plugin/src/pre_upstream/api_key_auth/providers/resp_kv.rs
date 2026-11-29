//! Unified RESP2 Single-Key Reader & Cluster Redirect Engine (`api_key_auth::providers::resp_kv`).
//!
//! ```text
//!   RESP Backends (Redis, Valkey, Dragonfly, AWS ElastiCache, GCP Memorystore)
//!        │
//!        ├─► Effective KV Key = `[etp_prefix:]<key_prefix>:<sha256_hex64>`
//!        ├─► Cluster Mode: `crc16_slot(key)` -> `acquire_for_slot(slot)`
//!        ├─► Wire Frame:   `*2\r\n$3\r\nGET\r\n$<len>\r\n<key>\r\n`
//!        └─► RESP2 Reply:
//!              ├─► `$-1\r\n`           ──► ColdOutcome::Unauthorized
//!              ├─► `$<n>\r\n<json>\r\n`──► eval_record_bytes(json)
//!              ├─► `-MOVED slot addr`  ──► report_moved + retry (max 2 redirects)
//!              └─► `-ASK slot addr`    ──► acquire_for_addr + ASKING + GET
//! ```

use std::io::{Error, ErrorKind};
use std::ops::{Deref, DerefMut};
use std::time::Duration;

use velda_etp::EtpError;
use velda_etp::aws_elasticache::{AwsElastiCacheEtp, AwsElastiCacheLease};
use velda_etp::connect::EtpStream;
use velda_etp::dragonfly::{DragonflyEtp, DragonflyLease};
use velda_etp::gcp_memorystore::{GcpMemorystoreEtp, GcpMemorystoreLease};
use velda_etp::redis::{RedisEtp, RedisLease, crc16_slot};
use velda_etp::valkey::{ValkeyEtp, ValkeyLease};

use super::http::build_kv_full_key;
use super::record::eval_record_bytes;
use crate::pre_upstream::api_key_auth::cache::ColdOutcome;

const MAX_CLUSTER_REDIRECTS: usize = 2;
const MAX_RESP_BULK_BYTES: usize = 512 * 1024;

#[derive(Clone, Copy)]
pub(crate) enum RespBackendRef<'a> {
    Redis(&'a RedisEtp),
    Valkey(&'a ValkeyEtp),
    Dragonfly(&'a std::sync::Arc<DragonflyEtp>),
    AwsElastiCache(&'a AwsElastiCacheEtp),
    GcpMemorystore(&'a GcpMemorystoreEtp),
}

enum RespLease {
    Redis(RedisLease),
    Valkey(ValkeyLease),
    Dragonfly(DragonflyLease),
    AwsElastiCache(AwsElastiCacheLease),
    GcpMemorystore(GcpMemorystoreLease),
}

impl Deref for RespLease {
    type Target = EtpStream;
    fn deref(&self) -> &Self::Target {
        match self {
            Self::Redis(l) => l,
            Self::Valkey(l) => l,
            Self::Dragonfly(l) => l,
            Self::AwsElastiCache(l) => l,
            Self::GcpMemorystore(l) => l,
        }
    }
}

impl DerefMut for RespLease {
    fn deref_mut(&mut self) -> &mut Self::Target {
        match self {
            Self::Redis(l) => l,
            Self::Valkey(l) => l,
            Self::Dragonfly(l) => l,
            Self::AwsElastiCache(l) => l,
            Self::GcpMemorystore(l) => l,
        }
    }
}

impl RespLease {
    async fn reconnect(&mut self) -> Result<(), EtpError> {
        match self {
            Self::Redis(l) => l.reconnect().await,
            Self::Valkey(l) => l.reconnect().await,
            Self::Dragonfly(l) => l.reconnect().await,
            Self::AwsElastiCache(l) => l.reconnect().await,
            Self::GcpMemorystore(l) => l.reconnect().await,
        }
    }

    fn recreate_in_background(&mut self) {
        match self {
            Self::Redis(l) => l.recreate_in_background(),
            Self::Valkey(l) => l.recreate_in_background(),
            Self::Dragonfly(l) => l.recreate_in_background(),
            Self::AwsElastiCache(l) => l.recreate_in_background(),
            Self::GcpMemorystore(l) => l.recreate_in_background(),
        }
    }
}

impl<'a> RespBackendRef<'a> {
    fn label(self) -> &'static str {
        match self {
            Self::Redis(_) => "redis",
            Self::Valkey(_) => "valkey",
            Self::Dragonfly(_) => "dragonfly",
            Self::AwsElastiCache(_) => "aws_elasticache",
            Self::GcpMemorystore(_) => "gcp_memorystore",
        }
    }

    fn id(self) -> &'a str {
        match self {
            Self::Redis(e) => &e.config.id,
            Self::Valkey(e) => &e.config.id,
            Self::Dragonfly(e) => &e.config.id,
            Self::AwsElastiCache(e) => &e.config.id,
            Self::GcpMemorystore(e) => &e.config.id,
        }
    }

    fn etp_prefix(self) -> Option<&'a str> {
        match self {
            Self::Redis(e) => e.config.key_prefix.as_deref(),
            Self::Valkey(e) => e.config.key_prefix.as_deref(),
            Self::Dragonfly(e) => e.config.key_prefix.as_deref(),
            Self::AwsElastiCache(e) => e.config.key_prefix.as_deref(),
            Self::GcpMemorystore(e) => e.config.key_prefix.as_deref(),
        }
    }

    async fn acquire_for_slot(self, slot: u16) -> Result<RespLease, EtpError> {
        match self {
            Self::Redis(e) => e.acquire_for_slot(slot).await.map(RespLease::Redis),
            Self::Valkey(e) => e.acquire_for_slot(slot).await.map(RespLease::Valkey),
            Self::Dragonfly(e) => e.acquire().await.map(RespLease::Dragonfly),
            Self::AwsElastiCache(e) => e
                .acquire_for_slot(slot)
                .await
                .map(RespLease::AwsElastiCache),
            Self::GcpMemorystore(e) => e
                .acquire_for_slot(slot)
                .await
                .map(RespLease::GcpMemorystore),
        }
    }

    async fn acquire_for_addr(self, addr: &str) -> Result<RespLease, EtpError> {
        match self {
            Self::Redis(e) => e.acquire_for_addr(addr).await.map(RespLease::Redis),
            Self::Valkey(e) => e.acquire_for_addr(addr).await.map(RespLease::Valkey),
            Self::Dragonfly(e) => e.acquire().await.map(RespLease::Dragonfly),
            Self::AwsElastiCache(e) => e
                .acquire_for_addr(addr)
                .await
                .map(RespLease::AwsElastiCache),
            Self::GcpMemorystore(e) => e
                .acquire_for_addr(addr)
                .await
                .map(RespLease::GcpMemorystore),
        }
    }

    fn report_moved(self, slot: u16, addr: &str) -> Result<usize, EtpError> {
        match self {
            Self::Redis(e) => e.report_moved(slot, addr),
            Self::Valkey(e) => e.report_moved(slot, addr),
            Self::Dragonfly(e) => Err(EtpError::Config(format!(
                "Dragonfly ETP '{}' received unexpected -MOVED",
                e.config.id
            ))),
            Self::AwsElastiCache(e) => e.report_moved(slot, addr),
            Self::GcpMemorystore(e) => e.report_moved(slot, addr),
        }
    }
}

enum RespReply {
    Nil,
    Bulk(Vec<u8>),
    Moved { slot: u16, addr: String },
    Ask { addr: String },
}

fn encode_resp_get(full_key: &[u8], asking: bool) -> Vec<u8> {
    let len_str = full_key.len().to_string();
    let mut wire = Vec::with_capacity(32 + full_key.len() + len_str.len());
    if asking {
        wire.extend_from_slice(b"*1\r\n$6\r\nASKING\r\n");
    }
    wire.extend_from_slice(b"*2\r\n$3\r\nGET\r\n$");
    wire.extend_from_slice(len_str.as_bytes());
    wire.extend_from_slice(b"\r\n");
    wire.extend_from_slice(full_key);
    wire.extend_from_slice(b"\r\n");
    wire
}

async fn read_crlf_line(stream: &mut EtpStream) -> Result<String, EtpError> {
    let mut line = Vec::with_capacity(128);
    let mut byte = [0u8; 1];
    loop {
        let n = stream.read(&mut byte).await?;
        if n == 0 {
            return Err(EtpError::Io(Error::new(
                ErrorKind::UnexpectedEof,
                "RESP EOF reading reply line",
            )));
        }
        line.push(byte[0]);
        if line.len() >= 2 && line[line.len() - 2] == b'\r' && line[line.len() - 1] == b'\n' {
            line.truncate(line.len() - 2);
            return Ok(String::from_utf8_lossy(&line).into_owned());
        }
        if line.len() > 8192 {
            return Err(EtpError::Io(Error::new(
                ErrorKind::InvalidData,
                "RESP reply header line exceeded 8 KiB",
            )));
        }
    }
}

async fn read_resp_get_reply(
    stream: &mut EtpStream,
    expecting_asking: bool,
) -> Result<RespReply, EtpError> {
    if expecting_asking {
        let ask_ack = read_crlf_line(stream).await?;
        if ask_ack.starts_with('-') {
            return Err(EtpError::Io(Error::other(format!(
                "RESP ASKING failed: {ask_ack}"
            ))));
        }
    }

    let line = read_crlf_line(stream).await?;
    if let Some(err) = line.strip_prefix('-') {
        let mut parts = err.split_ascii_whitespace();
        let kind = parts.next().unwrap_or("");
        if kind.eq_ignore_ascii_case("MOVED")
            && let (Some(slot_s), Some(addr)) = (parts.next(), parts.next())
            && let Ok(slot) = slot_s.parse::<u16>()
        {
            return Ok(RespReply::Moved {
                slot,
                addr: addr.to_string(),
            });
        }
        if kind.eq_ignore_ascii_case("ASK")
            && let (Some(slot_s), Some(addr)) = (parts.next(), parts.next())
            && slot_s.parse::<u16>().is_ok()
        {
            return Ok(RespReply::Ask {
                addr: addr.to_string(),
            });
        }
        return Err(EtpError::Io(Error::other(format!(
            "RESP error reply: -{err}"
        ))));
    }

    if let Some(len_str) = line.strip_prefix('$') {
        let len: isize = len_str.trim().parse().map_err(|_| {
            EtpError::Io(Error::new(
                ErrorKind::InvalidData,
                format!("Invalid RESP bulk length: {line}"),
            ))
        })?;
        if len < 0 {
            return Ok(RespReply::Nil);
        }
        let ulen = len as usize;
        if ulen > MAX_RESP_BULK_BYTES {
            return Err(EtpError::Io(Error::new(
                ErrorKind::InvalidData,
                "RESP bulk payload exceeded 512 KiB limit",
            )));
        }
        let mut payload = vec![0u8; ulen];
        if ulen > 0 {
            stream.read_exact(&mut payload).await?;
        }
        let mut crlf = [0u8; 2];
        stream.read_exact(&mut crlf).await?;
        return Ok(RespReply::Bulk(payload));
    }

    Err(EtpError::Io(Error::new(
        ErrorKind::InvalidData,
        format!("Unexpected RESP2 reply type for GET: {line}"),
    )))
}

/// Executes a RESP2 `GET` over cluster/standalone pools with redirect resolution & retry.
pub(crate) async fn lookup_resp(
    backend: RespBackendRef<'_>,
    key_prefix: &str,
    key_hex: &[u8; 64],
    timeout: Duration,
) -> (Option<u64>, ColdOutcome) {
    let full_key = build_kv_full_key(backend.etp_prefix(), key_prefix, key_hex, ':');
    let slot = crc16_slot(full_key.as_bytes());
    let plain_wire = encode_resp_get(full_key.as_bytes(), false);

    let mut target_ask_addr: Option<String> = None;

    for hop in 0..=MAX_CLUSTER_REDIRECTS {
        let (wire, asking) = if target_ask_addr.is_some() {
            (encode_resp_get(full_key.as_bytes(), true), true)
        } else {
            (plain_wire.clone(), false)
        };

        let lease_res = if let Some(ref addr) = target_ask_addr {
            tokio::time::timeout(timeout, backend.acquire_for_addr(addr)).await
        } else {
            tokio::time::timeout(timeout, backend.acquire_for_slot(slot)).await
        };

        let mut lease = match lease_res {
            Ok(Ok(l)) => l,
            Ok(Err(e)) => {
                tracing::warn!(
                    target: "velda_plugin::api_key_auth",
                    provider = backend.label(),
                    etp_id = backend.id(),
                    error = %e,
                    "RESP acquire failed"
                );
                return (None, ColdOutcome::Unavailable);
            }
            Err(_) => {
                tracing::warn!(
                    target: "velda_plugin::api_key_auth",
                    provider = backend.label(),
                    etp_id = backend.id(),
                    "RESP acquire timed out"
                );
                return (None, ColdOutcome::Unavailable);
            }
        };

        for attempt in 0..2 {
            let io_res: Result<Result<RespReply, EtpError>, _> =
                tokio::time::timeout(timeout, async {
                    lease.write_all(&wire).await?;
                    lease.flush().await?;
                    read_resp_get_reply(&mut lease, asking).await
                })
                .await;

            match io_res {
                Ok(Ok(RespReply::Nil)) => {
                    return (None, ColdOutcome::Unauthorized);
                }
                Ok(Ok(RespReply::Bulk(payload))) => {
                    let now = velda_core::clock::coarse_sec();
                    return eval_record_bytes(&payload, now, backend.label());
                }
                Ok(Ok(RespReply::Moved { slot: mslot, addr })) => {
                    if let Err(e) = backend.report_moved(mslot, &addr) {
                        tracing::warn!(
                            target: "velda_plugin::api_key_auth",
                            provider = backend.label(),
                            error = %e,
                            "RESP -MOVED handling error"
                        );
                        return (None, ColdOutcome::Unavailable);
                    }
                    target_ask_addr = None;
                    break;
                }
                Ok(Ok(RespReply::Ask { addr })) => {
                    target_ask_addr = Some(addr);
                    break;
                }
                Ok(Err(e)) => {
                    if attempt == 0 && lease.reconnect().await.is_ok() {
                        continue;
                    }
                    lease.recreate_in_background();
                    tracing::warn!(
                        target: "velda_plugin::api_key_auth",
                        provider = backend.label(),
                        etp_id = backend.id(),
                        error = %e,
                        "RESP lookup I/O failure"
                    );
                    return (None, ColdOutcome::Unavailable);
                }
                Err(_) => {
                    lease.recreate_in_background();
                    tracing::warn!(
                        target: "velda_plugin::api_key_auth",
                        provider = backend.label(),
                        etp_id = backend.id(),
                        hop,
                        "RESP GET request timed out"
                    );
                    return (None, ColdOutcome::Unavailable);
                }
            }
        }
    }

    (None, ColdOutcome::Unavailable)
}
