pub mod auth;
pub mod cache;
pub mod error;
pub mod etp_store;
pub mod guardrail;
pub mod metrics;
pub mod quota;
pub mod router;
pub mod scanner;

use velda_etp::EtpKind;

pub const WINDOW_5H_SECS: u64 = 18_000;
pub const WINDOW_7D_SECS: u64 = 604_800;
pub const OVERDRAFT_DENOM: u64 = 20;
pub const DEFAULT_MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_BODY_BYTES_CAP: usize = 16 * 1024 * 1024;

pub const AI_ALLOWED_QUOTA_ETP_KINDS: &[EtpKind] = &[
    EtpKind::Valkey,
    EtpKind::Redis,
    EtpKind::Dragonfly,
    EtpKind::AwsElastiCache,
    EtpKind::GcpMemorystore,
    EtpKind::Upstash,
    EtpKind::Postgres,
    EtpKind::MySql,
];

#[inline]
pub const fn is_allowed_quota_etp_kind(kind: EtpKind) -> bool {
    matches!(
        kind,
        EtpKind::Valkey
            | EtpKind::Redis
            | EtpKind::Dragonfly
            | EtpKind::AwsElastiCache
            | EtpKind::GcpMemorystore
            | EtpKind::Upstash
            | EtpKind::Postgres
            | EtpKind::MySql
    )
}

#[inline]
pub fn is_allowed_quota_etp_kind_str(kind: &str) -> bool {
    matches!(
        kind,
        "valkey"
            | "redis"
            | "dragonfly"
            | "aws_elasticache"
            | "gcp_memorystore"
            | "upstash"
            | "postgres"
            | "mysql"
    )
}

const _: () = {
    assert!(auth::TokenLimit::from_raw(0).is_unlimited());
    assert!(!auth::TokenLimit::from_raw(1).is_unlimited());
    assert!(auth::TokenLimit::from_raw(100_000).overdraft_cap() == 5_000);
    assert!(auth::TokenLimit::from_raw(19).overdraft_cap() == 0);
    assert!(auth::TokenLimit::from_raw(u64::MAX).overdraft_cap() <= i64::MAX / 80);
    assert!(std::mem::align_of::<auth::AiKeyEntry>() == 64);
    assert!(std::mem::size_of::<auth::AiKeyEntry>() == 64);
    assert!(std::mem::align_of::<quota::CoreKeySlot>() == 32);
    assert!(std::mem::size_of::<quota::CoreKeySlot>() == 32);
    assert!(std::mem::size_of::<quota::NodeWindowBatch>() == 32);
    assert!(std::mem::align_of::<quota::KeyQuotaState>() == 64);
    assert!(std::mem::size_of::<quota::KeyQuotaState>() == 128);
    assert!(std::mem::align_of::<router::LlmEndpointSlot>() == 64);
    assert!(router::AI_MAGLEV_M * std::mem::size_of::<u16>() <= 8192);
};
