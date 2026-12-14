mod mysql;
mod postgres;
mod resp2;
mod upstash;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use velda_etp::{EtpBackend, EtpInstance};

use crate::cache::SemanticRecord;
use crate::is_allowed_quota_etp_kind;
use crate::quota::WindowKind;

use mysql::{exec_mysql_batch_upsert, exec_mysql_ddl, mysql_com_query};
use postgres::{exec_pg_batch_upsert, exec_pg_ddl, pg_simple_query_rows};
use resp2::{
    exec_resp2_batch, exec_resp2_cache_fetch, exec_resp2_cache_put_batch, exec_resp2_ping,
    format_sc_key,
};
use upstash::{exec_upstash_batch, exec_upstash_ping};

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
pub(super) fn is_safe_key_slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
}

pub(super) fn format_kv_key(
    prefix: Option<&str>,
    key_id: &str,
    window: WindowKind,
    bucket_id: u64,
) -> String {
    let mut b_buf = itoa::Buffer::new();
    let b_str = b_buf.format(bucket_id);
    match prefix {
        Some(p) if !p.is_empty() => {
            format!("{p}:velda:ai:q:{key_id}:{}:{b_str}", window.label())
        }
        _ => format!("velda:ai:q:{key_id}:{}:{b_str}", window.label()),
    }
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
