mod codec;
mod query;
mod simd;

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::RwLock;
use rustc_hash::FxHashMap;

pub use codec::{
    SemanticRecord, build_embedding_request_json, decode_semantic_record, encode_semantic_record,
    parse_embedding_vector,
};
pub use query::{ExtractedCacheQuery, extract_cache_query};
use simd::scan_semantic_slab;
pub use simd::{QuantizedVec, dot_f32, dot_i8, normalize_unit_vec, quantize_unit_vec};

pub const CACHE_NUM_SHARDS: usize = 64;
pub const CACHE_DEFAULT_EXACT_BYTES: usize = 64 * 1024 * 1024;
pub const CACHE_MIN_EXACT_BYTES: usize = 1024 * 1024;
pub const CACHE_MAX_EXACT_BYTES: usize = 1024 * 1024 * 1024;
pub const CACHE_DEFAULT_TTL_SECS: u64 = 300;
pub const CACHE_MAX_TTL_SECS: u64 = 86_400;
pub const CACHE_DEFAULT_THRESHOLD: f32 = 0.92;
pub const CACHE_MIN_THRESHOLD: f32 = 0.80;
pub const CACHE_MAX_THRESHOLD: f32 = 0.9999;
pub const CACHE_DEFAULT_MAX_SEMANTIC_CANDIDATES: usize = 128;
pub const CACHE_MAX_SEMANTIC_CANDIDATES: usize = 1024;
pub const CACHE_MAX_SSE_CAPTURE_BYTES: usize = 512 * 1024;
pub const CACHE_MAX_QUERY_BYTES: usize = 16 * 1024;
const SEMANTIC_HYDRATE_TTL_SECS: u64 = 15;
const SEMANTIC_NTA_THRESHOLD_BYTES: usize = 256 * 1024;
const SEMANTIC_ENTRY_META_OVERHEAD: usize = 96;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum CacheHitTier {
    Exact = 1,
    Semantic = 2,
}

impl CacheHitTier {
    #[inline(always)]
    pub const fn header_value(self) -> &'static str {
        match self {
            Self::Exact => "HIT-EXACT",
            Self::Semantic => "HIT-SEMANTIC",
        }
    }
}

#[derive(Debug, Clone)]
pub struct AiCacheSpec {
    pub enabled: bool,
    pub exact_max_bytes: usize,
    pub ttl_secs: u64,
    pub semantic_enabled: bool,
    pub similarity_threshold: f32,
    pub max_semantic_candidates: usize,
    pub charge_quota_on_hit: bool,
}

impl Default for AiCacheSpec {
    fn default() -> Self {
        Self {
            enabled: false,
            exact_max_bytes: CACHE_DEFAULT_EXACT_BYTES,
            ttl_secs: CACHE_DEFAULT_TTL_SECS,
            semantic_enabled: false,
            similarity_threshold: CACHE_DEFAULT_THRESHOLD,
            max_semantic_candidates: CACHE_DEFAULT_MAX_SEMANTIC_CANDIDATES,
            charge_quota_on_hit: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct CacheHit {
    pub tier: CacheHitTier,
    pub payload: Arc<[u8]>,
    pub total_tokens: u64,
    pub similarity: f32,
}

struct ExactEntry {
    payload: Arc<[u8]>,
    total_tokens: u64,
    expires_at_sec: u64,
    referenced: AtomicBool,
}

struct ExactShardInner {
    map: FxHashMap<u128, ExactEntry>,
    order: VecDeque<u128>,
    bytes_used: usize,
}

#[repr(C, align(64))]
struct ExactShard {
    inner: RwLock<ExactShardInner>,
}

pub(super) struct SemanticHotMeta {
    pub(super) scale: f32,
    pub(super) expires_at_sec: u64,
    referenced: AtomicBool,
}

struct SemanticColdMeta {
    exact_hash: u128,
    total_tokens: u64,
    payload: Arc<[u8]>,
}

const _: () = {
    assert!(std::mem::size_of::<SemanticHotMeta>() <= 24);
};

struct SemanticBucket {
    dim: usize,
    vecs: Vec<i8>,
    hot: Vec<SemanticHotMeta>,
    cold: Vec<SemanticColdMeta>,
    clock_hand: usize,
    hydrated_at_sec: u64,
    bytes_used: usize,
    referenced: AtomicBool,
}

impl SemanticBucket {
    fn new(now_sec: u64) -> Self {
        Self {
            dim: 0,
            vecs: Vec::new(),
            hot: Vec::new(),
            cold: Vec::new(),
            clock_hand: 0,
            hydrated_at_sec: now_sec,
            bytes_used: 0,
            referenced: AtomicBool::new(true),
        }
    }

    #[inline(always)]
    fn entry_bytes(dim: usize, payload_len: usize) -> usize {
        dim.saturating_add(payload_len)
            .saturating_add(SEMANTIC_ENTRY_META_OVERHEAD)
    }

    fn reset(&mut self) -> usize {
        let freed = self.bytes_used;
        self.dim = 0;
        self.vecs.clear();
        self.hot.clear();
        self.cold.clear();
        self.clock_hand = 0;
        self.bytes_used = 0;
        freed
    }

    fn prune_expired(&mut self, now_sec: u64) -> usize {
        if self.hot.is_empty() {
            return 0;
        }
        let dim = self.dim;
        let mut freed = 0usize;
        let mut i = 0usize;
        while i < self.hot.len() {
            if self.hot[i].expires_at_sec <= now_sec {
                let last = self.hot.len() - 1;
                let removed_bytes = Self::entry_bytes(dim, self.cold[i].payload.len());
                freed = freed.saturating_add(removed_bytes);
                self.bytes_used = self.bytes_used.saturating_sub(removed_bytes);
                self.hot.swap_remove(i);
                self.cold.swap_remove(i);
                if i < last {
                    let src_start = last * dim;
                    let dst_start = i * dim;
                    self.vecs.copy_within(src_start..src_start + dim, dst_start);
                }
                self.vecs.truncate(last * dim);
            } else {
                i += 1;
            }
        }
        if self.hot.is_empty() || self.clock_hand >= self.hot.len() {
            self.clock_hand = 0;
        }
        freed
    }

    fn evict_one_clock(&mut self, now_sec: u64) -> usize {
        let len = self.hot.len();
        if len == 0 {
            return 0;
        }
        let dim = self.dim;
        let mut hand = if self.clock_hand < len {
            self.clock_hand
        } else {
            0
        };
        let max_spins = len.saturating_mul(2).saturating_add(1);
        let mut victim = hand;
        for _ in 0..max_spins {
            if self.hot[hand].expires_at_sec <= now_sec
                || !self.hot[hand].referenced.swap(false, Ordering::Relaxed)
            {
                victim = hand;
                break;
            }
            hand += 1;
            if hand >= len {
                hand = 0;
            }
        }
        let last = len - 1;
        let removed_bytes = Self::entry_bytes(dim, self.cold[victim].payload.len());
        self.bytes_used = self.bytes_used.saturating_sub(removed_bytes);
        self.hot.swap_remove(victim);
        self.cold.swap_remove(victim);
        if victim < last {
            let src_start = last * dim;
            let dst_start = victim * dim;
            self.vecs.copy_within(src_start..src_start + dim, dst_start);
        }
        self.vecs.truncate(last * dim);
        self.clock_hand = if victim < last { victim } else { 0 };
        removed_bytes
    }

    fn insert_or_evict(
        &mut self,
        record: SemanticRecord,
        max_candidates: usize,
        now_sec: u64,
        initial_ref: bool,
    ) -> isize {
        let dim = record.qvec.len();
        if dim == 0 {
            return 0;
        }
        let mut delta: isize = 0;
        if self.dim != 0 && self.dim != dim {
            delta -= self.reset() as isize;
        }
        if self.dim == 0 {
            self.dim = dim;
        }

        let new_bytes = Self::entry_bytes(dim, record.payload.len());

        for i in 0..self.cold.len() {
            if self.cold[i].exact_hash == record.exact_hash {
                let old_bytes = Self::entry_bytes(dim, self.cold[i].payload.len());
                self.bytes_used = self
                    .bytes_used
                    .saturating_sub(old_bytes)
                    .saturating_add(new_bytes);
                let off = i * dim;
                self.vecs[off..off + dim].copy_from_slice(&record.qvec);
                self.hot[i].scale = record.scale;
                self.hot[i].expires_at_sec = record.expires_at_sec;
                if initial_ref {
                    self.hot[i].referenced.store(true, Ordering::Relaxed);
                }
                self.cold[i].total_tokens = record.total_tokens;
                self.cold[i].payload = record.payload;
                return delta + (new_bytes as isize - old_bytes as isize);
            }
        }

        if self.hot.len() < max_candidates {
            self.vecs.extend_from_slice(&record.qvec);
            self.hot.push(SemanticHotMeta {
                scale: record.scale,
                expires_at_sec: record.expires_at_sec,
                referenced: AtomicBool::new(initial_ref),
            });
            self.cold.push(SemanticColdMeta {
                exact_hash: record.exact_hash,
                total_tokens: record.total_tokens,
                payload: record.payload,
            });
            self.bytes_used = self.bytes_used.saturating_add(new_bytes);
            return delta + new_bytes as isize;
        }

        let len = self.hot.len();
        if len == 0 {
            return delta;
        }
        let mut hand = if self.clock_hand < len {
            self.clock_hand
        } else {
            0
        };
        let max_spins = len.saturating_mul(2).saturating_add(1);
        let mut victim = hand;
        for _ in 0..max_spins {
            if self.hot[hand].expires_at_sec <= now_sec
                || !self.hot[hand].referenced.swap(false, Ordering::Relaxed)
            {
                victim = hand;
                break;
            }
            hand += 1;
            if hand >= len {
                hand = 0;
            }
        }

        let old_bytes = Self::entry_bytes(dim, self.cold[victim].payload.len());
        self.bytes_used = self
            .bytes_used
            .saturating_sub(old_bytes)
            .saturating_add(new_bytes);
        let off = victim * dim;
        self.vecs[off..off + dim].copy_from_slice(&record.qvec);
        self.hot[victim] = SemanticHotMeta {
            scale: record.scale,
            expires_at_sec: record.expires_at_sec,
            referenced: AtomicBool::new(initial_ref),
        };
        self.cold[victim] = SemanticColdMeta {
            exact_hash: record.exact_hash,
            total_tokens: record.total_tokens,
            payload: record.payload,
        };
        let next = victim + 1;
        self.clock_hand = if next < len { next } else { 0 };
        delta + (new_bytes as isize - old_bytes as isize)
    }
}

const CACHE_WRITE_LANE_CAP: usize = 64;

#[repr(C, align(64))]
struct CacheWriteLane {
    items: parking_lot::Mutex<Vec<(u128, SemanticRecord)>>,
}

#[repr(C, align(64))]
pub struct AiCacheWriteQueue {
    lanes: Box<[CacheWriteLane]>,
    mask: usize,
}

const _: () = {
    assert!(std::mem::align_of::<CacheWriteLane>() == 64);
    assert!(std::mem::align_of::<AiCacheWriteQueue>() == 64);
};

impl AiCacheWriteQueue {
    pub fn new(num_cores: usize) -> Self {
        let count = num_cores.clamp(1, CACHE_NUM_SHARDS).next_power_of_two();
        let mut lanes = Vec::with_capacity(count);
        for _ in 0..count {
            lanes.push(CacheWriteLane {
                items: parking_lot::Mutex::new(Vec::with_capacity(16)),
            });
        }
        Self {
            lanes: lanes.into_boxed_slice(),
            mask: count - 1,
        }
    }

    #[inline]
    pub fn enqueue(&self, core_lane: usize, namespace_hash: u128, record: SemanticRecord) {
        let mut guard = self.lanes[core_lane & self.mask].items.lock();
        if guard.len() < CACHE_WRITE_LANE_CAP {
            guard.push((namespace_hash, record));
        }
    }

    pub fn drain_all(&self, out: &mut Vec<(u128, SemanticRecord)>) {
        out.clear();
        for lane in &self.lanes {
            let mut guard = lane.items.lock();
            if !guard.is_empty() {
                out.append(&mut *guard);
            }
        }
    }
}

struct SemanticShardInner {
    buckets: FxHashMap<u128, SemanticBucket>,
    order: VecDeque<u128>,
    bytes_used: usize,
}

impl SemanticShardInner {
    fn enforce_budget(&mut self, keep_ns: u128, max_bytes: usize, now_sec: u64) {
        let mut spins = self.order.len().saturating_mul(2).max(1);
        while self.bytes_used > max_bytes && spins > 0 {
            spins -= 1;
            let Some(cand_ns) = self.order.pop_front() else {
                break;
            };
            if cand_ns == keep_ns {
                self.order.push_back(cand_ns);
                continue;
            }
            let evict = match self.buckets.get(&cand_ns) {
                None => false,
                Some(b) if b.hot.is_empty() => true,
                Some(b) => {
                    if b.referenced.swap(false, Ordering::Relaxed) {
                        self.order.push_back(cand_ns);
                        false
                    } else {
                        true
                    }
                }
            };
            if evict && let Some(removed) = self.buckets.remove(&cand_ns) {
                self.bytes_used = self.bytes_used.saturating_sub(removed.bytes_used);
            }
        }
        if self.bytes_used > max_bytes
            && let Some(bucket) = self.buckets.get_mut(&keep_ns)
        {
            while self.bytes_used > max_bytes && !bucket.hot.is_empty() {
                let freed = bucket.evict_one_clock(now_sec);
                if freed == 0 {
                    break;
                }
                self.bytes_used = self.bytes_used.saturating_sub(freed);
            }
        }
    }
}

#[repr(C, align(64))]
struct SemanticShard {
    inner: RwLock<SemanticShardInner>,
}

#[repr(C, align(64))]
pub struct AiPromptCache {
    pub ttl_secs: u64,
    pub similarity_threshold: f32,
    pub semantic_enabled: bool,
    pub charge_quota_on_hit: bool,
    max_bytes_per_shard: usize,
    pub max_semantic_candidates: usize,
    exact_shards: Box<[ExactShard]>,
    semantic_shards: Box<[SemanticShard]>,
}

const _: () = {
    assert!(std::mem::align_of::<ExactShard>() == 64);
    assert!(std::mem::align_of::<SemanticShard>() == 64);
    assert!(std::mem::align_of::<AiPromptCache>() == 64);
    assert!(std::mem::offset_of!(AiPromptCache, charge_quota_on_hit) < 64);
};

impl std::fmt::Debug for AiPromptCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiPromptCache")
            .field("ttl_secs", &self.ttl_secs)
            .field("semantic_enabled", &self.semantic_enabled)
            .field("similarity_threshold", &self.similarity_threshold)
            .field("max_semantic_candidates", &self.max_semantic_candidates)
            .finish()
    }
}

impl AiPromptCache {
    pub fn new(spec: &AiCacheSpec) -> Self {
        let total_exact = spec
            .exact_max_bytes
            .clamp(CACHE_MIN_EXACT_BYTES, CACHE_MAX_EXACT_BYTES);
        let max_bytes_per_shard = (total_exact / CACHE_NUM_SHARDS).max(16 * 1024);
        let ttl_secs = spec.ttl_secs.clamp(1, CACHE_MAX_TTL_SECS);
        let threshold = spec
            .similarity_threshold
            .clamp(CACHE_MIN_THRESHOLD, CACHE_MAX_THRESHOLD);
        let max_semantic_candidates = spec
            .max_semantic_candidates
            .clamp(8, CACHE_MAX_SEMANTIC_CANDIDATES);

        let mut exact_shards = Vec::with_capacity(CACHE_NUM_SHARDS);
        let mut semantic_shards = Vec::with_capacity(CACHE_NUM_SHARDS);
        for _ in 0..CACHE_NUM_SHARDS {
            exact_shards.push(ExactShard {
                inner: RwLock::new(ExactShardInner {
                    map: FxHashMap::default(),
                    order: VecDeque::new(),
                    bytes_used: 0,
                }),
            });
            semantic_shards.push(SemanticShard {
                inner: RwLock::new(SemanticShardInner {
                    buckets: FxHashMap::default(),
                    order: VecDeque::new(),
                    bytes_used: 0,
                }),
            });
        }

        Self {
            ttl_secs,
            similarity_threshold: threshold,
            semantic_enabled: spec.semantic_enabled,
            charge_quota_on_hit: spec.charge_quota_on_hit,
            max_bytes_per_shard,
            max_semantic_candidates,
            exact_shards: exact_shards.into_boxed_slice(),
            semantic_shards: semantic_shards.into_boxed_slice(),
        }
    }

    #[inline(always)]
    fn shard_idx(hash: u128) -> usize {
        (hash as usize) & (CACHE_NUM_SHARDS - 1)
    }

    #[inline]
    pub fn get_exact(&self, exact_hash: u128, now_sec: u64) -> Option<CacheHit> {
        let shard = &self.exact_shards[Self::shard_idx(exact_hash)];
        let guard = shard.inner.read();
        let entry = guard.map.get(&exact_hash)?;
        if entry.expires_at_sec <= now_sec {
            return None;
        }
        entry.referenced.store(true, Ordering::Relaxed);
        Some(CacheHit {
            tier: CacheHitTier::Exact,
            payload: Arc::clone(&entry.payload),
            total_tokens: entry.total_tokens,
            similarity: 1.0,
        })
    }

    pub fn put_exact(&self, exact_hash: u128, payload: Arc<[u8]>, total_tokens: u64, now_sec: u64) {
        let entry_bytes = payload.len().saturating_add(64);
        if entry_bytes > self.max_bytes_per_shard {
            return;
        }
        let shard = &self.exact_shards[Self::shard_idx(exact_hash)];
        let mut guard = shard.inner.write();

        if let Some(prev) = guard.map.remove(&exact_hash) {
            guard.bytes_used = guard
                .bytes_used
                .saturating_sub(prev.payload.len().saturating_add(64));
        }

        let mut spins = guard.order.len().saturating_mul(2).max(1);
        while guard.bytes_used.saturating_add(entry_bytes) > self.max_bytes_per_shard && spins > 0 {
            spins -= 1;
            let Some(cand) = guard.order.pop_front() else {
                break;
            };
            let evict = match guard.map.get(&cand) {
                None => false,
                Some(e) if e.expires_at_sec <= now_sec => true,
                Some(e) => {
                    if e.referenced.swap(false, Ordering::Relaxed) {
                        guard.order.push_back(cand);
                        false
                    } else {
                        true
                    }
                }
            };
            if evict && let Some(removed) = guard.map.remove(&cand) {
                guard.bytes_used = guard
                    .bytes_used
                    .saturating_sub(removed.payload.len().saturating_add(64));
            }
        }

        guard.bytes_used = guard.bytes_used.saturating_add(entry_bytes);
        guard.map.insert(
            exact_hash,
            ExactEntry {
                payload,
                total_tokens,
                expires_at_sec: now_sec.saturating_add(self.ttl_secs),
                referenced: AtomicBool::new(true),
            },
        );
        guard.order.push_back(exact_hash);
    }

    #[inline]
    pub fn semantic_bytes_used(&self) -> usize {
        self.semantic_shards
            .iter()
            .map(|s| s.inner.read().bytes_used)
            .sum()
    }

    #[inline]
    pub fn semantic_needs_hydrate(&self, namespace_hash: u128, now_sec: u64) -> bool {
        let shard = &self.semantic_shards[Self::shard_idx(namespace_hash)];
        let guard = shard.inner.read();
        match guard.buckets.get(&namespace_hash) {
            None => true,
            Some(b) => now_sec.saturating_sub(b.hydrated_at_sec) >= SEMANTIC_HYDRATE_TTL_SECS,
        }
    }

    pub fn hydrate_semantic_namespace(
        &self,
        namespace_hash: u128,
        records: Vec<SemanticRecord>,
        now_sec: u64,
    ) {
        let shard = &self.semantic_shards[Self::shard_idx(namespace_hash)];
        let mut guard = shard.inner.write();
        let is_new = !guard.buckets.contains_key(&namespace_hash);
        let bucket = guard
            .buckets
            .entry(namespace_hash)
            .or_insert_with(|| SemanticBucket::new(now_sec));
        bucket.hydrated_at_sec = now_sec;
        bucket.referenced.store(true, Ordering::Relaxed);
        let freed = bucket.prune_expired(now_sec);
        let mut total_delta: isize = -(freed as isize);
        for rec in records {
            if rec.expires_at_sec <= now_sec || rec.qvec.is_empty() {
                continue;
            }
            if SemanticBucket::entry_bytes(rec.qvec.len(), rec.payload.len())
                > self.max_bytes_per_shard
            {
                continue;
            }
            total_delta += bucket.insert_or_evict(rec, self.max_semantic_candidates, now_sec, true);
        }
        if is_new {
            guard.order.push_back(namespace_hash);
        }
        guard.bytes_used = guard.bytes_used.saturating_add_signed(total_delta);
        guard.enforce_budget(namespace_hash, self.max_bytes_per_shard, now_sec);
    }

    pub fn search_semantic(
        &self,
        namespace_hash: u128,
        query: &QuantizedVec,
        now_sec: u64,
    ) -> Option<CacheHit> {
        if !self.semantic_enabled || query.data.is_empty() {
            return None;
        }
        let shard = &self.semantic_shards[Self::shard_idx(namespace_hash)];
        let guard = shard.inner.read();
        let bucket = guard.buckets.get(&namespace_hash)?;
        let dim = bucket.dim;
        if dim == 0 || dim != query.data.len() {
            return None;
        }
        let best = if bucket.vecs.len() > SEMANTIC_NTA_THRESHOLD_BYTES {
            #[cfg(target_arch = "x86_64")]
            {
                scan_semantic_slab::<{ std::arch::x86_64::_MM_HINT_NTA }>(
                    &bucket.vecs,
                    &bucket.hot,
                    dim,
                    query,
                    self.similarity_threshold,
                    now_sec,
                )
            }
            #[cfg(not(target_arch = "x86_64"))]
            {
                scan_semantic_slab::<0>(
                    &bucket.vecs,
                    &bucket.hot,
                    dim,
                    query,
                    self.similarity_threshold,
                    now_sec,
                )
            }
        } else {
            #[cfg(target_arch = "x86_64")]
            {
                scan_semantic_slab::<{ std::arch::x86_64::_MM_HINT_T1 }>(
                    &bucket.vecs,
                    &bucket.hot,
                    dim,
                    query,
                    self.similarity_threshold,
                    now_sec,
                )
            }
            #[cfg(not(target_arch = "x86_64"))]
            {
                scan_semantic_slab::<0>(
                    &bucket.vecs,
                    &bucket.hot,
                    dim,
                    query,
                    self.similarity_threshold,
                    now_sec,
                )
            }
        };

        let (idx, best_sim) = best?;
        bucket.hot[idx].referenced.store(true, Ordering::Relaxed);
        bucket.referenced.store(true, Ordering::Relaxed);
        let cold = &bucket.cold[idx];
        Some(CacheHit {
            tier: CacheHitTier::Semantic,
            payload: Arc::clone(&cold.payload),
            total_tokens: cold.total_tokens,
            similarity: best_sim,
        })
    }

    pub fn put_semantic(&self, namespace_hash: u128, record: SemanticRecord, now_sec: u64) {
        if !self.semantic_enabled || record.qvec.is_empty() {
            return;
        }
        let entry_bytes = SemanticBucket::entry_bytes(record.qvec.len(), record.payload.len());
        if entry_bytes > self.max_bytes_per_shard {
            return;
        }
        let shard = &self.semantic_shards[Self::shard_idx(namespace_hash)];
        let mut guard = shard.inner.write();
        let is_new = !guard.buckets.contains_key(&namespace_hash);
        let bucket = guard
            .buckets
            .entry(namespace_hash)
            .or_insert_with(|| SemanticBucket::new(now_sec));
        let delta = bucket.insert_or_evict(record, self.max_semantic_candidates, now_sec, false);
        if is_new {
            guard.order.push_back(namespace_hash);
        }
        guard.bytes_used = guard.bytes_used.saturating_add_signed(delta);
        guard.enforce_budget(namespace_hash, self.max_bytes_per_shard, now_sec);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn cache_exact_semantic_isolation_and_codec() {
        use std::sync::Arc;

        use super::{
            AiCacheSpec, AiCacheWriteQueue, AiPromptCache, CACHE_MIN_EXACT_BYTES, CacheHitTier,
            SemanticRecord, decode_semantic_record, dot_i8, encode_semantic_record,
            extract_cache_query, normalize_unit_vec, parse_embedding_vector, quantize_unit_vec,
        };

        let body_a = br#"{"model":"smollm2","stream":true,"messages":[{"role":"system","content":"be brief"},{"role":"user","content":"  What is Rust?!  "}]}"#;
        let body_a_norm = br#"{"model":"smollm2","stream":true,"messages":[{"role":"system","content":"be brief"},{"role":"user","content":"what   is rust"}]}"#;
        let body_diff_sys = br#"{"model":"smollm2","stream":true,"messages":[{"role":"system","content":"be verbose"},{"role":"user","content":"what is rust"}]}"#;
        let body_tools = br#"{"model":"smollm2","stream":true,"tools":[{"type":"function"}],"messages":[{"role":"user","content":"what is rust"}]}"#;

        let q1 = extract_cache_query(1, b"smollm2", body_a).unwrap();
        let q1_norm = extract_cache_query(1, b"smollm2", body_a_norm).unwrap();
        let q_tenant2 = extract_cache_query(2, b"smollm2", body_a).unwrap();
        let q_sys2 = extract_cache_query(1, b"smollm2", body_diff_sys).unwrap();
        assert_eq!(q1.namespace_hash, q1_norm.namespace_hash);
        assert_eq!(q1.exact_hash, q1_norm.exact_hash);
        assert_ne!(q1.namespace_hash, q_tenant2.namespace_hash);
        assert_ne!(q1.namespace_hash, q_sys2.namespace_hash);
        assert!(extract_cache_query(1, b"smollm2", body_tools).is_none());

        let emb_resp = br#"{"data":[{"embedding":[0.6,0.8,0.0]}]}"#;
        let qv1 = parse_embedding_vector(emb_resp).unwrap();
        let mut v2 = vec![0.61f32, 0.79, 0.0];
        assert!(normalize_unit_vec(&mut v2));
        let qv2 = quantize_unit_vec(&v2).unwrap();

        let cache = AiPromptCache::new(&AiCacheSpec {
            enabled: true,
            semantic_enabled: true,
            similarity_threshold: 0.95,
            ..AiCacheSpec::default()
        });
        let payload: Arc<[u8]> = Arc::from(&b"data: {\"id\":\"1\"}\n\ndata: [DONE]\n\n"[..]);
        cache.put_exact(q1.exact_hash, Arc::clone(&payload), 42, 1000);
        let hit_exact = cache.get_exact(q1_norm.exact_hash, 1005).unwrap();
        assert_eq!(hit_exact.tier, CacheHitTier::Exact);
        assert_eq!(hit_exact.total_tokens, 42);

        let rec = SemanticRecord {
            exact_hash: q1.exact_hash,
            expires_at_sec: 1300,
            total_tokens: 42,
            scale: qv1.scale,
            qvec: qv1.data,
            payload: Arc::clone(&payload),
        };
        let mut wire = Vec::new();
        encode_semantic_record(&rec, &mut wire);
        let decoded = decode_semantic_record(&wire).unwrap();
        assert_eq!(decoded.exact_hash, rec.exact_hash);
        assert_eq!(decoded.total_tokens, 42);
        assert_eq!(decoded.qvec.len(), 3);

        cache.put_semantic(q1.namespace_hash, decoded, 1000);
        let hit_semantic = cache
            .search_semantic(q1.namespace_hash, &qv2, 1005)
            .unwrap();
        assert_eq!(hit_semantic.tier, CacheHitTier::Semantic);
        assert!(hit_semantic.similarity > 0.99);
        assert!(
            cache
                .search_semantic(q_tenant2.namespace_hash, &qv2, 1005)
                .is_none()
        );

        let mut a1536 = vec![0.0f32; 1536];
        let mut b1536 = vec![0.0f32; 1536];
        for i in 0..1536 {
            let v = (((i * 31 + 7) % 97) as f32) - 48.0;
            a1536[i] = v;
            b1536[i] = v + if i % 11 == 0 { 4.0 } else { 0.0 };
        }
        assert!(normalize_unit_vec(&mut a1536));
        assert!(normalize_unit_vec(&mut b1536));
        let exact_cos: f32 = a1536.iter().zip(b1536.iter()).map(|(x, y)| x * y).sum();
        let qa = quantize_unit_vec(&a1536).unwrap();
        let qb = quantize_unit_vec(&b1536).unwrap();
        let sq8_cos = (dot_i8(&qa.data, &qb.data) as f32) * (qa.scale * qb.scale);
        assert!(
            (sq8_cos - exact_cos).abs() < 0.002,
            "sq8={sq8_cos} exact={exact_cos}"
        );

        let clock_cache = AiPromptCache::new(&AiCacheSpec {
            enabled: true,
            exact_max_bytes: CACHE_MIN_EXACT_BYTES,
            semantic_enabled: true,
            max_semantic_candidates: 8,
            similarity_threshold: 0.95,
            ..AiCacheSpec::default()
        });
        let hot_qv = quantize_unit_vec(&[1.0, 0.0, 0.0]).unwrap();
        let cold_qv = quantize_unit_vec(&[0.0, 1.0, 0.0]).unwrap();
        clock_cache.put_semantic(
            77,
            SemanticRecord {
                exact_hash: 1,
                expires_at_sec: 2000,
                total_tokens: 10,
                scale: hot_qv.scale,
                qvec: hot_qv.data.clone(),
                payload: Arc::clone(&payload),
            },
            1000,
        );
        for cold_id in 2u128..30 {
            assert!(clock_cache.search_semantic(77, &hot_qv, 1005).is_some());
            clock_cache.put_semantic(
                77,
                SemanticRecord {
                    exact_hash: cold_id,
                    expires_at_sec: 2000,
                    total_tokens: 5,
                    scale: cold_qv.scale,
                    qvec: cold_qv.data.clone(),
                    payload: Arc::clone(&payload),
                },
                1005,
            );
        }
        assert!(clock_cache.search_semantic(77, &hot_qv, 1010).is_some());

        let big_payload: Arc<[u8]> = Arc::from(vec![b'x'; 4096]);
        for ns in 1_000u128..3_000u128 {
            clock_cache.put_semantic(
                ns,
                SemanticRecord {
                    exact_hash: ns,
                    expires_at_sec: 2000,
                    total_tokens: 10,
                    scale: qa.scale,
                    qvec: qa.data.clone(),
                    payload: Arc::clone(&big_payload),
                },
                1005,
            );
        }
        assert!(
            clock_cache.semantic_bytes_used() <= CACHE_MIN_EXACT_BYTES,
            "semantic cache bytes {} exceeded cap {}",
            clock_cache.semantic_bytes_used(),
            CACHE_MIN_EXACT_BYTES
        );

        let wq = AiCacheWriteQueue::new(4);
        wq.enqueue(0, 77, rec.clone());
        wq.enqueue(2, 78, rec);
        let mut drained = Vec::new();
        wq.drain_all(&mut drained);
        assert_eq!(drained.len(), 2);
    }
}
