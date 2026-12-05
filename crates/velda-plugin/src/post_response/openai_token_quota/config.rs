use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum QuotaMode {
    #[default]
    Local,
    Distributed,
}

#[inline(always)]
const fn default_ledger_slots() -> usize {
    4096
}

#[inline(always)]
const fn default_local_quota() -> i64 {
    0
}

#[inline(always)]
const fn default_micro_quota_batch() -> u64 {
    5_000
}

#[inline(always)]
const fn default_refill_watermark() -> i64 {
    1_000
}

#[inline(always)]
const fn default_sync_interval_ms() -> u64 {
    500
}

#[inline(always)]
const fn default_shadow_weight() -> u32 {
    25
}

#[inline(always)]
const fn default_batch_users() -> usize {
    64
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenAiTokenQuotaConfig {
    #[serde(default)]
    pub mode: QuotaMode,

    pub consumer_id_headers: Vec<String>,

    #[serde(default = "default_ledger_slots")]
    pub ledger_slots: usize,

    #[serde(default = "default_local_quota")]
    pub local_default_quota: i64,

    #[serde(default)]
    pub etp_id: Option<String>,

    #[serde(default = "default_micro_quota_batch")]
    pub micro_quota_batch: u64,

    #[serde(default = "default_batch_users")]
    pub batch_users: usize,

    #[serde(default = "default_refill_watermark")]
    pub refill_watermark: i64,

    #[serde(default = "default_sync_interval_ms")]
    pub sync_interval_ms: u64,

    #[serde(default = "default_shadow_weight")]
    pub shadow_weight: u32,
}
