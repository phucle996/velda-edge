use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use memchr::{memchr, memchr2};
use parking_lot::RwLock;
use rustc_hash::FxHashMap;

pub const CACHE_NUM_SHARDS: usize = 64;
pub const CACHE_DEFAULT_L1_BYTES: usize = 64 * 1024 * 1024;
pub const CACHE_MIN_L1_BYTES: usize = 1024 * 1024;
pub const CACHE_MAX_L1_BYTES: usize = 1024 * 1024 * 1024;
pub const CACHE_DEFAULT_TTL_SECS: u64 = 300;
pub const CACHE_MAX_TTL_SECS: u64 = 86_400;
pub const CACHE_DEFAULT_THRESHOLD: f32 = 0.92;
pub const CACHE_MIN_THRESHOLD: f32 = 0.80;
pub const CACHE_MAX_THRESHOLD: f32 = 0.9999;
pub const CACHE_DEFAULT_MAX_L2_CANDIDATES: usize = 128;
pub const CACHE_MAX_L2_CANDIDATES: usize = 1024;
pub const CACHE_MAX_SSE_CAPTURE_BYTES: usize = 512 * 1024;
pub const CACHE_MAX_QUERY_BYTES: usize = 16 * 1024;
const L2_HYDRATE_TTL_SECS: u64 = 15;
const L2_NTA_THRESHOLD_BYTES: usize = 256 * 1024;
const L2_ENTRY_META_OVERHEAD: usize = 96;
const RECORD_MAGIC: [u8; 4] = *b"VSC2";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum CacheHitTier {
    L1Exact = 1,
    L2Semantic = 2,
}

impl CacheHitTier {
    #[inline(always)]
    pub const fn header_value(self) -> &'static str {
        match self {
            Self::L1Exact => "HIT-L1",
            Self::L2Semantic => "HIT-L2",
        }
    }
}

#[derive(Debug, Clone)]
pub struct AiCacheSpec {
    pub enabled: bool,
    pub l1_max_bytes: usize,
    pub ttl_secs: u64,
    pub semantic_enabled: bool,
    pub similarity_threshold: f32,
    pub max_l2_candidates: usize,
    pub charge_quota_on_hit: bool,
}

impl Default for AiCacheSpec {
    fn default() -> Self {
        Self {
            enabled: false,
            l1_max_bytes: CACHE_DEFAULT_L1_BYTES,
            ttl_secs: CACHE_DEFAULT_TTL_SECS,
            semantic_enabled: false,
            similarity_threshold: CACHE_DEFAULT_THRESHOLD,
            max_l2_candidates: CACHE_DEFAULT_MAX_L2_CANDIDATES,
            charge_quota_on_hit: false,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ExtractedCacheQuery<'a> {
    pub namespace_hash: u128,
    pub exact_hash: u128,
    pub query_text: &'a str,
}

#[derive(Debug, Clone)]
pub struct CacheHit {
    pub tier: CacheHitTier,
    pub payload: Arc<[u8]>,
    pub total_tokens: u64,
    pub similarity: f32,
}

struct L1Entry {
    payload: Arc<[u8]>,
    total_tokens: u64,
    expires_at_sec: u64,
    referenced: AtomicBool,
}

struct L1ShardInner {
    map: FxHashMap<u128, L1Entry>,
    order: VecDeque<u128>,
    bytes_used: usize,
}

#[repr(C, align(64))]
struct L1Shard {
    inner: RwLock<L1ShardInner>,
}

#[derive(Debug, Clone)]
pub struct QuantizedVec {
    pub scale: f32,
    pub data: Box<[i8]>,
}

#[derive(Clone)]
pub struct SemanticRecord {
    pub exact_hash: u128,
    pub expires_at_sec: u64,
    pub total_tokens: u64,
    pub scale: f32,
    pub qvec: Box<[i8]>,
    pub payload: Arc<[u8]>,
}

struct L2HotMeta {
    scale: f32,
    expires_at_sec: u64,
    referenced: AtomicBool,
}

struct L2ColdMeta {
    exact_hash: u128,
    total_tokens: u64,
    payload: Arc<[u8]>,
}

const _: () = {
    assert!(std::mem::size_of::<L2HotMeta>() <= 24);
};

struct L2Bucket {
    dim: usize,
    vecs: Vec<i8>,
    hot: Vec<L2HotMeta>,
    cold: Vec<L2ColdMeta>,
    clock_hand: usize,
    hydrated_at_sec: u64,
    bytes_used: usize,
    referenced: AtomicBool,
}

impl L2Bucket {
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
            .saturating_add(L2_ENTRY_META_OVERHEAD)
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
        if self.hot.is_empty() {
            self.clock_hand = 0;
        } else {
            self.clock_hand %= self.hot.len();
        }
        freed
    }

    fn evict_one_clock(&mut self, now_sec: u64) -> usize {
        let len = self.hot.len();
        if len == 0 {
            return 0;
        }
        let dim = self.dim;
        let mut hand = self.clock_hand % len;
        let max_spins = len.saturating_mul(2).saturating_add(1);
        let mut victim = hand;
        for _ in 0..max_spins {
            if self.hot[hand].expires_at_sec <= now_sec
                || !self.hot[hand].referenced.swap(false, Ordering::Relaxed)
            {
                victim = hand;
                break;
            }
            hand = (hand + 1) % len;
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
        if self.hot.is_empty() {
            self.clock_hand = 0;
        } else {
            self.clock_hand = victim % self.hot.len();
        }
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
            self.hot.push(L2HotMeta {
                scale: record.scale,
                expires_at_sec: record.expires_at_sec,
                referenced: AtomicBool::new(initial_ref),
            });
            self.cold.push(L2ColdMeta {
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
        let mut hand = self.clock_hand % len;
        let max_spins = len.saturating_mul(2).saturating_add(1);
        let mut victim = hand;
        for _ in 0..max_spins {
            if self.hot[hand].expires_at_sec <= now_sec
                || !self.hot[hand].referenced.swap(false, Ordering::Relaxed)
            {
                victim = hand;
                break;
            }
            hand = (hand + 1) % len;
        }

        let old_bytes = Self::entry_bytes(dim, self.cold[victim].payload.len());
        self.bytes_used = self
            .bytes_used
            .saturating_sub(old_bytes)
            .saturating_add(new_bytes);
        let off = victim * dim;
        self.vecs[off..off + dim].copy_from_slice(&record.qvec);
        self.hot[victim] = L2HotMeta {
            scale: record.scale,
            expires_at_sec: record.expires_at_sec,
            referenced: AtomicBool::new(initial_ref),
        };
        self.cold[victim] = L2ColdMeta {
            exact_hash: record.exact_hash,
            total_tokens: record.total_tokens,
            payload: record.payload,
        };
        self.clock_hand = (victim + 1) % len;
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

struct L2ShardInner {
    buckets: FxHashMap<u128, L2Bucket>,
    order: VecDeque<u128>,
    bytes_used: usize,
}

impl L2ShardInner {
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
struct L2Shard {
    inner: RwLock<L2ShardInner>,
}

#[repr(C, align(64))]
pub struct AiPromptCache {
    pub ttl_secs: u64,
    pub similarity_threshold: f32,
    pub semantic_enabled: bool,
    pub charge_quota_on_hit: bool,
    max_bytes_per_shard: usize,
    max_l2_candidates: usize,
    l1_shards: Box<[L1Shard]>,
    l2_shards: Box<[L2Shard]>,
}

const _: () = {
    assert!(std::mem::align_of::<L1Shard>() == 64);
    assert!(std::mem::align_of::<L2Shard>() == 64);
    assert!(std::mem::align_of::<AiPromptCache>() == 64);
    assert!(std::mem::offset_of!(AiPromptCache, charge_quota_on_hit) < 64);
};

impl std::fmt::Debug for AiPromptCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiPromptCache")
            .field("ttl_secs", &self.ttl_secs)
            .field("semantic_enabled", &self.semantic_enabled)
            .field("similarity_threshold", &self.similarity_threshold)
            .field("max_l2_candidates", &self.max_l2_candidates)
            .finish()
    }
}

impl AiPromptCache {
    pub fn new(spec: &AiCacheSpec) -> Self {
        let total_l1 = spec
            .l1_max_bytes
            .clamp(CACHE_MIN_L1_BYTES, CACHE_MAX_L1_BYTES);
        let max_bytes_per_shard = (total_l1 / CACHE_NUM_SHARDS).max(16 * 1024);
        let ttl_secs = spec.ttl_secs.clamp(1, CACHE_MAX_TTL_SECS);
        let threshold = spec
            .similarity_threshold
            .clamp(CACHE_MIN_THRESHOLD, CACHE_MAX_THRESHOLD);
        let max_l2_candidates = spec.max_l2_candidates.clamp(8, CACHE_MAX_L2_CANDIDATES);

        let mut l1_shards = Vec::with_capacity(CACHE_NUM_SHARDS);
        let mut l2_shards = Vec::with_capacity(CACHE_NUM_SHARDS);
        for _ in 0..CACHE_NUM_SHARDS {
            l1_shards.push(L1Shard {
                inner: RwLock::new(L1ShardInner {
                    map: FxHashMap::default(),
                    order: VecDeque::new(),
                    bytes_used: 0,
                }),
            });
            l2_shards.push(L2Shard {
                inner: RwLock::new(L2ShardInner {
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
            max_l2_candidates,
            l1_shards: l1_shards.into_boxed_slice(),
            l2_shards: l2_shards.into_boxed_slice(),
        }
    }

    #[inline(always)]
    fn shard_idx(hash: u128) -> usize {
        (hash as usize) & (CACHE_NUM_SHARDS - 1)
    }

    #[inline(always)]
    pub fn max_l2_candidates(&self) -> usize {
        self.max_l2_candidates
    }

    #[inline]
    pub fn get_l1(&self, exact_hash: u128, now_sec: u64) -> Option<CacheHit> {
        let shard = &self.l1_shards[Self::shard_idx(exact_hash)];
        let guard = shard.inner.read();
        let entry = guard.map.get(&exact_hash)?;
        if entry.expires_at_sec <= now_sec {
            return None;
        }
        entry.referenced.store(true, Ordering::Relaxed);
        Some(CacheHit {
            tier: CacheHitTier::L1Exact,
            payload: Arc::clone(&entry.payload),
            total_tokens: entry.total_tokens,
            similarity: 1.0,
        })
    }

    pub fn put_l1(&self, exact_hash: u128, payload: Arc<[u8]>, total_tokens: u64, now_sec: u64) {
        let entry_bytes = payload.len().saturating_add(64);
        if entry_bytes > self.max_bytes_per_shard {
            return;
        }
        let shard = &self.l1_shards[Self::shard_idx(exact_hash)];
        let mut guard = shard.inner.write();

        if let Some(prev) = guard.map.remove(&exact_hash) {
            guard.bytes_used = guard
                .bytes_used
                .saturating_sub(prev.payload.len().saturating_add(64));
        }

        // CLOCK eviction while over shard memory ceiling.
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
            L1Entry {
                payload,
                total_tokens,
                expires_at_sec: now_sec.saturating_add(self.ttl_secs),
                referenced: AtomicBool::new(true),
            },
        );
        guard.order.push_back(exact_hash);
    }

    #[inline]
    pub fn l2_bytes_used(&self) -> usize {
        self.l2_shards
            .iter()
            .map(|s| s.inner.read().bytes_used)
            .sum()
    }

    #[inline]
    pub fn l2_needs_hydrate(&self, namespace_hash: u128, now_sec: u64) -> bool {
        let shard = &self.l2_shards[Self::shard_idx(namespace_hash)];
        let guard = shard.inner.read();
        match guard.buckets.get(&namespace_hash) {
            None => true,
            Some(b) => now_sec.saturating_sub(b.hydrated_at_sec) >= L2_HYDRATE_TTL_SECS,
        }
    }

    pub fn hydrate_l2_namespace(
        &self,
        namespace_hash: u128,
        records: Vec<SemanticRecord>,
        now_sec: u64,
    ) {
        let shard = &self.l2_shards[Self::shard_idx(namespace_hash)];
        let mut guard = shard.inner.write();
        let is_new = !guard.buckets.contains_key(&namespace_hash);
        let bucket = guard
            .buckets
            .entry(namespace_hash)
            .or_insert_with(|| L2Bucket::new(now_sec));
        bucket.hydrated_at_sec = now_sec;
        bucket.referenced.store(true, Ordering::Relaxed);
        let freed = bucket.prune_expired(now_sec);
        let mut total_delta: isize = -(freed as isize);
        for rec in records {
            if rec.expires_at_sec <= now_sec || rec.qvec.is_empty() {
                continue;
            }
            if L2Bucket::entry_bytes(rec.qvec.len(), rec.payload.len()) > self.max_bytes_per_shard {
                continue;
            }
            total_delta += bucket.insert_or_evict(rec, self.max_l2_candidates, now_sec, true);
        }
        if is_new {
            guard.order.push_back(namespace_hash);
        }
        guard.bytes_used = guard.bytes_used.saturating_add_signed(total_delta);
        guard.enforce_budget(namespace_hash, self.max_bytes_per_shard, now_sec);
    }

    pub fn search_l2(
        &self,
        namespace_hash: u128,
        query: &QuantizedVec,
        now_sec: u64,
    ) -> Option<CacheHit> {
        if !self.semantic_enabled || query.data.is_empty() {
            return None;
        }
        let shard = &self.l2_shards[Self::shard_idx(namespace_hash)];
        let guard = shard.inner.read();
        let bucket = guard.buckets.get(&namespace_hash)?;
        let dim = bucket.dim;
        if dim == 0 || dim != query.data.len() {
            return None;
        }
        let best = if bucket.vecs.len() > L2_NTA_THRESHOLD_BYTES {
            #[cfg(target_arch = "x86_64")]
            {
                scan_l2_slab::<{ std::arch::x86_64::_MM_HINT_NTA }>(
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
                scan_l2_slab::<0>(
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
                scan_l2_slab::<{ std::arch::x86_64::_MM_HINT_T1 }>(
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
                scan_l2_slab::<0>(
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
            tier: CacheHitTier::L2Semantic,
            payload: Arc::clone(&cold.payload),
            total_tokens: cold.total_tokens,
            similarity: best_sim,
        })
    }

    pub fn put_l2(&self, namespace_hash: u128, record: SemanticRecord, now_sec: u64) {
        if !self.semantic_enabled || record.qvec.is_empty() {
            return;
        }
        let entry_bytes = L2Bucket::entry_bytes(record.qvec.len(), record.payload.len());
        if entry_bytes > self.max_bytes_per_shard {
            return;
        }
        let shard = &self.l2_shards[Self::shard_idx(namespace_hash)];
        let mut guard = shard.inner.write();
        let is_new = !guard.buckets.contains_key(&namespace_hash);
        let bucket = guard
            .buckets
            .entry(namespace_hash)
            .or_insert_with(|| L2Bucket::new(now_sec));
        let delta = bucket.insert_or_evict(record, self.max_l2_candidates, now_sec, false);
        if is_new {
            guard.order.push_back(namespace_hash);
        }
        guard.bytes_used = guard.bytes_used.saturating_add_signed(delta);
        guard.enforce_budget(namespace_hash, self.max_bytes_per_shard, now_sec);
    }
}

#[inline]
fn scan_l2_slab<const PREFETCH_HINT: i32>(
    vecs: &[i8],
    hot: &[L2HotMeta],
    dim: usize,
    query: &QuantizedVec,
    threshold: f32,
    now_sec: u64,
) -> Option<(usize, f32)> {
    let count = hot.len();
    let q_scale = query.scale;
    let q_slice = &query.data;
    let mut best_sim = threshold;
    let mut best_idx: Option<usize> = None;

    for (idx, meta) in hot.iter().enumerate() {
        if idx + 1 < count {
            #[cfg(target_arch = "x86_64")]
            {
                let base = (idx + 1) * dim;
                let mut cl = 0usize;
                while cl < dim {
                    // SAFETY: base + cl < vecs.len(); _mm_prefetch is a non-faulting hint.
                    unsafe {
                        std::arch::x86_64::_mm_prefetch(
                            vecs.as_ptr().add(base + cl),
                            PREFETCH_HINT,
                        );
                    }
                    cl += 64;
                }
            }
        }
        if meta.expires_at_sec <= now_sec {
            continue;
        }
        let off = idx * dim;
        let raw = dot_i8(&vecs[off..off + dim], q_slice);
        let sim = (raw as f32) * (meta.scale * q_scale);
        if sim >= best_sim {
            best_sim = sim;
            best_idx = Some(idx);
        }
    }

    best_idx.map(|i| (i, best_sim))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn dot_i8_avx2(a: &[i8], b: &[i8]) -> i32 {
    use std::arch::x86_64::*;

    let n = a.len().min(b.len());
    let pa = a.as_ptr();
    let pb = b.as_ptr();
    let mut v0 = _mm256_setzero_si256();
    let mut v1 = _mm256_setzero_si256();
    let mut v2 = _mm256_setzero_si256();
    let mut v3 = _mm256_setzero_si256();
    let mut i = 0usize;

    while i + 64 <= n {
        // SAFETY: i + 64 <= n <= min(a.len(), b.len()); four 16-byte unaligned loads stay in bounds.
        unsafe {
            let a0 = _mm256_cvtepi8_epi16(_mm_loadu_si128(pa.add(i) as *const __m128i));
            let b0 = _mm256_cvtepi8_epi16(_mm_loadu_si128(pb.add(i) as *const __m128i));
            v0 = _mm256_add_epi32(v0, _mm256_madd_epi16(a0, b0));

            let a1 = _mm256_cvtepi8_epi16(_mm_loadu_si128(pa.add(i + 16) as *const __m128i));
            let b1 = _mm256_cvtepi8_epi16(_mm_loadu_si128(pb.add(i + 16) as *const __m128i));
            v1 = _mm256_add_epi32(v1, _mm256_madd_epi16(a1, b1));

            let a2 = _mm256_cvtepi8_epi16(_mm_loadu_si128(pa.add(i + 32) as *const __m128i));
            let b2 = _mm256_cvtepi8_epi16(_mm_loadu_si128(pb.add(i + 32) as *const __m128i));
            v2 = _mm256_add_epi32(v2, _mm256_madd_epi16(a2, b2));

            let a3 = _mm256_cvtepi8_epi16(_mm_loadu_si128(pa.add(i + 48) as *const __m128i));
            let b3 = _mm256_cvtepi8_epi16(_mm_loadu_si128(pb.add(i + 48) as *const __m128i));
            v3 = _mm256_add_epi32(v3, _mm256_madd_epi16(a3, b3));
        }
        i += 64;
    }

    let mut acc = _mm256_add_epi32(_mm256_add_epi32(v0, v1), _mm256_add_epi32(v2, v3));
    while i + 16 <= n {
        // SAFETY: i + 16 <= n <= min(a.len(), b.len()).
        unsafe {
            let av = _mm256_cvtepi8_epi16(_mm_loadu_si128(pa.add(i) as *const __m128i));
            let bv = _mm256_cvtepi8_epi16(_mm_loadu_si128(pb.add(i) as *const __m128i));
            acc = _mm256_add_epi32(acc, _mm256_madd_epi16(av, bv));
        }
        i += 16;
    }

    let hi = _mm256_extracti128_si256::<1>(acc);
    let lo = _mm256_castsi256_si128(acc);
    let sum128 = _mm_add_epi32(lo, hi);
    let shuf1 = _mm_shuffle_epi32::<0x4e>(sum128);
    let sum64 = _mm_add_epi32(sum128, shuf1);
    let shuf2 = _mm_shuffle_epi32::<0xb1>(sum64);
    let mut sum = _mm_cvtsi128_si32(_mm_add_epi32(sum64, shuf2));

    while i < n {
        // SAFETY: i < n <= min(a.len(), b.len()).
        sum += unsafe { (*pa.add(i) as i32) * (*pb.add(i) as i32) };
        i += 1;
    }
    sum
}

#[cfg(not(all(target_arch = "x86_64", target_feature = "avx2")))]
#[inline]
fn dot_i8_scalar(a: &[i8], b: &[i8]) -> i32 {
    let n = a.len().min(b.len());
    let mut s0 = 0i32;
    let mut s1 = 0i32;
    let mut s2 = 0i32;
    let mut s3 = 0i32;
    let mut i = 0usize;
    while i + 4 <= n {
        s0 += (a[i] as i32) * (b[i] as i32);
        s1 += (a[i + 1] as i32) * (b[i + 1] as i32);
        s2 += (a[i + 2] as i32) * (b[i + 2] as i32);
        s3 += (a[i + 3] as i32) * (b[i + 3] as i32);
        i += 4;
    }
    let mut sum = (s0 + s1) + (s2 + s3);
    while i < n {
        sum += (a[i] as i32) * (b[i] as i32);
        i += 1;
    }
    sum
}

#[inline]
pub fn dot_i8(a: &[i8], b: &[i8]) -> i32 {
    #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
    {
        // SAFETY: compile-time target_feature guarantees AVX2 support.
        unsafe { dot_i8_avx2(a, b) }
    }
    #[cfg(all(target_arch = "x86_64", not(target_feature = "avx2")))]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: runtime CPUID check confirmed AVX2 support.
            return unsafe { dot_i8_avx2(a, b) };
        }
        dot_i8_scalar(a, b)
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        dot_i8_scalar(a, b)
    }
}

pub fn quantize_unit_vec(unit: &[f32]) -> Option<QuantizedVec> {
    if unit.is_empty() {
        return None;
    }
    let mut max_abs = 0.0f32;
    for &x in unit {
        let a = x.abs();
        if a > max_abs {
            max_abs = a;
        }
    }
    if !max_abs.is_finite() || max_abs <= 1e-12 {
        return None;
    }
    let scale = max_abs / 127.0f32;
    let inv_scale = 127.0f32 / max_abs;
    let mut data = Vec::with_capacity(unit.len());
    for &x in unit {
        data.push((x * inv_scale).round().clamp(-127.0, 127.0) as i8);
    }
    Some(QuantizedVec {
        scale,
        data: data.into_boxed_slice(),
    })
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn dot_f32_avx2_fma(a: &[f32], b: &[f32]) -> f32 {
    use std::arch::x86_64::*;

    let n = a.len().min(b.len());
    let pa = a.as_ptr();
    let pb = b.as_ptr();
    let mut v0 = _mm256_setzero_ps();
    let mut v1 = _mm256_setzero_ps();
    let mut v2 = _mm256_setzero_ps();
    let mut v3 = _mm256_setzero_ps();
    let mut i = 0usize;

    while i + 32 <= n {
        // SAFETY: i + 32 <= n <= min(a.len(), b.len()), so all four 8-float unaligned loads are in bounds.
        unsafe {
            v0 = _mm256_fmadd_ps(_mm256_loadu_ps(pa.add(i)), _mm256_loadu_ps(pb.add(i)), v0);
            v1 = _mm256_fmadd_ps(
                _mm256_loadu_ps(pa.add(i + 8)),
                _mm256_loadu_ps(pb.add(i + 8)),
                v1,
            );
            v2 = _mm256_fmadd_ps(
                _mm256_loadu_ps(pa.add(i + 16)),
                _mm256_loadu_ps(pb.add(i + 16)),
                v2,
            );
            v3 = _mm256_fmadd_ps(
                _mm256_loadu_ps(pa.add(i + 24)),
                _mm256_loadu_ps(pb.add(i + 24)),
                v3,
            );
        }
        i += 32;
    }

    let mut acc = _mm256_add_ps(_mm256_add_ps(v0, v1), _mm256_add_ps(v2, v3));
    while i + 8 <= n {
        // SAFETY: i + 8 <= n <= min(a.len(), b.len()).
        unsafe {
            acc = _mm256_fmadd_ps(_mm256_loadu_ps(pa.add(i)), _mm256_loadu_ps(pb.add(i)), acc);
        }
        i += 8;
    }

    let hi = _mm256_extractf128_ps::<1>(acc);
    let lo = _mm256_castps256_ps128(acc);
    let sum128 = _mm_add_ps(lo, hi);
    let shuf = _mm_movehl_ps(sum128, sum128);
    let sum64 = _mm_add_ps(sum128, shuf);
    let shuf2 = _mm_shuffle_ps::<0x55>(sum64, sum64);
    let mut sum = _mm_cvtss_f32(_mm_add_ss(sum64, shuf2));

    while i < n {
        // SAFETY: i < n <= min(a.len(), b.len()).
        sum += unsafe { *pa.add(i) * *pb.add(i) };
        i += 1;
    }
    sum
}

#[cfg(not(all(
    target_arch = "x86_64",
    target_feature = "avx2",
    target_feature = "fma"
)))]
#[inline]
fn dot_f32_scalar(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    let mut s0 = 0.0f32;
    let mut s1 = 0.0f32;
    let mut s2 = 0.0f32;
    let mut s3 = 0.0f32;
    let mut i = 0usize;
    while i + 4 <= n {
        s0 += a[i] * b[i];
        s1 += a[i + 1] * b[i + 1];
        s2 += a[i + 2] * b[i + 2];
        s3 += a[i + 3] * b[i + 3];
        i += 4;
    }
    let mut sum = (s0 + s1) + (s2 + s3);
    while i < n {
        sum += a[i] * b[i];
        i += 1;
    }
    sum
}

#[inline]
pub fn dot_f32(a: &[f32], b: &[f32]) -> f32 {
    #[cfg(all(
        target_arch = "x86_64",
        target_feature = "avx2",
        target_feature = "fma"
    ))]
    {
        // SAFETY: compile-time target_feature guarantees AVX2 and FMA support.
        unsafe { dot_f32_avx2_fma(a, b) }
    }
    #[cfg(all(
        target_arch = "x86_64",
        not(all(target_feature = "avx2", target_feature = "fma"))
    ))]
    {
        if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma")
        {
            // SAFETY: runtime CPUID check confirmed AVX2 and FMA support.
            return unsafe { dot_f32_avx2_fma(a, b) };
        }
        dot_f32_scalar(a, b)
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        dot_f32_scalar(a, b)
    }
}

pub fn normalize_unit_vec(vec: &mut [f32]) -> bool {
    let norm_sq = dot_f32(vec, vec);
    if !norm_sq.is_finite() || norm_sq <= 1e-12 {
        return false;
    }
    let inv = 1.0f32 / norm_sq.sqrt();
    for x in vec.iter_mut() {
        *x *= inv;
    }
    true
}

pub fn encode_semantic_record(rec: &SemanticRecord, out: &mut Vec<u8>) {
    out.clear();
    let total_len = 48 + rec.qvec.len() + rec.payload.len();
    out.reserve(total_len);
    out.extend_from_slice(&RECORD_MAGIC);
    out.extend_from_slice(&rec.exact_hash.to_le_bytes());
    out.extend_from_slice(&rec.expires_at_sec.to_le_bytes());
    out.extend_from_slice(&rec.total_tokens.to_le_bytes());
    out.extend_from_slice(&rec.scale.to_le_bytes());
    out.extend_from_slice(&(rec.qvec.len() as u32).to_le_bytes());
    out.extend_from_slice(&(rec.payload.len() as u32).to_le_bytes());
    for &q in rec.qvec.iter() {
        out.push(q as u8);
    }
    out.extend_from_slice(&rec.payload);
}

pub fn decode_semantic_record(bytes: &[u8]) -> Option<SemanticRecord> {
    if bytes.len() < 48 || bytes[..4] != RECORD_MAGIC {
        return None;
    }
    let exact_hash = u128::from_le_bytes(bytes[4..20].try_into().ok()?);
    let expires_at_sec = u64::from_le_bytes(bytes[20..28].try_into().ok()?);
    let total_tokens = u64::from_le_bytes(bytes[28..36].try_into().ok()?);
    let scale = f32::from_le_bytes(bytes[36..40].try_into().ok()?);
    let dim = u32::from_le_bytes(bytes[40..44].try_into().ok()?) as usize;
    let payload_len = u32::from_le_bytes(bytes[44..48].try_into().ok()?) as usize;
    if !scale.is_finite()
        || scale <= 0.0
        || dim == 0
        || dim > 8192
        || payload_len > CACHE_MAX_SSE_CAPTURE_BYTES
    {
        return None;
    }
    let payload_start = 48usize.checked_add(dim)?;
    let expected = payload_start.checked_add(payload_len)?;
    if bytes.len() != expected {
        return None;
    }
    let mut qvec = Vec::with_capacity(dim);
    for &b in &bytes[48..payload_start] {
        qvec.push(b as i8);
    }
    let payload: Arc<[u8]> = Arc::from(&bytes[payload_start..expected]);
    Some(SemanticRecord {
        exact_hash,
        expires_at_sec,
        total_tokens,
        scale,
        qvec: qvec.into_boxed_slice(),
        payload,
    })
}

pub fn parse_embedding_vector(body: &[u8]) -> Option<QuantizedVec> {
    const NEEDLE: &[u8] = b"\"embedding\"";
    let mut pos = 0usize;
    let arr_start = loop {
        let rel = body[pos..]
            .windows(NEEDLE.len())
            .position(|w| w == NEEDLE)?;
        let after_key = skip_ws(body, pos + rel + NEEDLE.len());
        if after_key < body.len() && body[after_key] == b':' {
            let val = skip_ws(body, after_key + 1);
            if val < body.len() && body[val] == b'[' {
                break val + 1;
            }
        }
        pos = pos + rel + NEEDLE.len();
    };

    let mut i = arr_start;
    let mut vec = Vec::with_capacity(384);
    while i < body.len() {
        i = skip_ws(body, i);
        if i >= body.len() {
            return None;
        }
        if body[i] == b']' {
            break;
        }
        let num_start = i;
        while i < body.len() && !matches!(body[i], b',' | b']' | b' ' | b'\t' | b'\r' | b'\n') {
            i += 1;
        }
        let s = std::str::from_utf8(&body[num_start..i]).ok()?;
        let val: f32 = s.parse().ok()?;
        if !val.is_finite() {
            return None;
        }
        vec.push(val);
        if vec.len() > 8192 {
            return None;
        }
        i = skip_ws(body, i);
        if i < body.len() && body[i] == b',' {
            i += 1;
        }
    }

    if vec.is_empty() || !normalize_unit_vec(&mut vec) {
        return None;
    }
    quantize_unit_vec(&vec)
}

/// Builds an OpenAI `/v1/embeddings` JSON body safely escaping `query_text`.
pub fn build_embedding_request_json(model: &str, query_text: &str, out: &mut Vec<u8>) {
    out.clear();
    out.reserve(32 + model.len() + query_text.len());
    out.extend_from_slice(b"{\"model\":\"");
    push_json_escaped(model.as_bytes(), out);
    out.extend_from_slice(b"\",\"input\":\"");
    push_json_escaped(query_text.as_bytes(), out);
    out.extend_from_slice(b"\"}");
}

fn push_json_escaped(src: &[u8], out: &mut Vec<u8>) {
    for &b in src {
        match b {
            b'"' => out.extend_from_slice(b"\\\""),
            b'\\' => out.extend_from_slice(b"\\\\"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'\t' => out.extend_from_slice(b"\\t"),
            0x00..=0x1f => {
                out.extend_from_slice(b"\\u00");
                const HEX: &[u8; 16] = b"0123456789abcdef";
                out.push(HEX[(b >> 4) as usize]);
                out.push(HEX[(b & 0xf) as usize]);
            }
            _ => out.push(b),
        }
    }
}

/// Extracts tenant/model/temperature/context-isolated cache keys and the final
/// user prompt text from an OpenAI chat/completions JSON request body.
/// Returns `None` if the request is ineligible (has tools/functions, non-user final
/// turn, multimodal content, or exceeds `CACHE_MAX_QUERY_BYTES`).
pub fn extract_cache_query<'a>(
    key_idx: u32,
    model: &[u8],
    body: &'a [u8],
) -> Option<ExtractedCacheQuery<'a>> {
    let mut i = skip_ws(body, 0);
    if i >= body.len() || body[i] != b'{' {
        return None;
    }
    i = skip_ws(body, i + 1);

    let mut temp_bucket: u8 = 10;
    let mut messages_span: Option<(usize, usize)> = None;
    let mut prompt_span: Option<(usize, usize)> = None;

    while i < body.len() && body[i] != b'}' {
        if body[i] != b'"' {
            return None;
        }
        let (k_start, k_end) = scan_json_string(body, i)?;
        let key = &body[k_start..k_end];
        i = skip_ws(body, k_end + 1);
        if i >= body.len() || body[i] != b':' {
            return None;
        }
        i = skip_ws(body, i + 1);
        if i >= body.len() {
            return None;
        }

        match key {
            b"tools" | b"tool_choice" | b"functions" | b"function_call" => {
                if !body[i..].starts_with(b"null") {
                    return None;
                }
                i = skip_json_value(body, i)?;
            }
            b"temperature" => {
                let end = skip_json_value(body, i)?;
                if let Ok(s) = std::str::from_utf8(&body[i..end])
                    && let Ok(v) = s.trim().parse::<f32>()
                    && v.is_finite()
                {
                    temp_bucket = (v.clamp(0.0, 2.0) * 10.0).round() as u8;
                }
                i = end;
            }
            b"messages" => {
                if body[i] != b'[' {
                    return None;
                }
                let end = skip_json_value(body, i)?;
                messages_span = Some((i, end));
                i = end;
            }
            b"prompt" => {
                if body[i] == b'"' {
                    let (s, e) = scan_json_string(body, i)?;
                    prompt_span = Some((s, e));
                    i = e + 1;
                } else {
                    return None;
                }
            }
            _ => {
                i = skip_json_value(body, i)?;
            }
        }
        i = skip_ws(body, i);
        if i < body.len() && body[i] == b',' {
            i = skip_ws(body, i + 1);
        }
    }

    let mut ctx_hasher = Hash128::new();
    let query_raw: &[u8];

    if let Some((ms, me)) = messages_span {
        let mut prev: Option<(&[u8], &[u8])> = None;
        let mut p = skip_ws(body, ms + 1);
        while p < me && body[p] != b']' {
            if body[p] != b'{' {
                return None;
            }
            let obj_end = skip_json_value(body, p)?;
            let mut role: Option<&[u8]> = None;
            let mut content: Option<&[u8]> = None;
            let mut q = skip_ws(body, p + 1);
            while q < obj_end && body[q] != b'}' {
                if body[q] != b'"' {
                    return None;
                }
                let (ks, ke) = scan_json_string(body, q)?;
                let fk = &body[ks..ke];
                q = skip_ws(body, ke + 1);
                if q >= obj_end || body[q] != b':' {
                    return None;
                }
                q = skip_ws(body, q + 1);
                if fk == b"role" && q < obj_end && body[q] == b'"' {
                    let (vs, ve) = scan_json_string(body, q)?;
                    role = Some(&body[vs..ve]);
                    q = ve + 1;
                } else if fk == b"content" && q < obj_end && body[q] == b'"' {
                    let (vs, ve) = scan_json_string(body, q)?;
                    content = Some(&body[vs..ve]);
                    q = ve + 1;
                } else if fk == b"content" {
                    return None;
                } else {
                    q = skip_json_value(body, q)?;
                }
                q = skip_ws(body, q);
                if q < obj_end && body[q] == b',' {
                    q = skip_ws(body, q + 1);
                }
            }
            let cur = (role?, content?);
            if let Some((pr, pc)) = prev {
                ctx_hasher.update(pr);
                ctx_hasher.update(&[0x1f]);
                ctx_hasher.update(pc);
                ctx_hasher.update(&[0x1e]);
            }
            prev = Some(cur);
            p = skip_ws(body, obj_end);
            if p < me && body[p] == b',' {
                p = skip_ws(body, p + 1);
            }
        }
        let (last_role, last_content) = prev?;
        if last_role != b"user" {
            return None;
        }
        query_raw = last_content;
    } else if let Some((ps, pe)) = prompt_span {
        query_raw = &body[ps..pe];
    } else {
        return None;
    }

    if query_raw.is_empty() || query_raw.len() > CACHE_MAX_QUERY_BYTES {
        return None;
    }

    let query_text = std::str::from_utf8(query_raw).ok()?.trim();
    if query_text.is_empty() {
        return None;
    }

    let mut ns_hasher = Hash128::new();
    ns_hasher.update(&key_idx.to_le_bytes());
    ns_hasher.update(&[0x00, temp_bucket]);
    ns_hasher.update(model);
    ns_hasher.update(&[0x00]);
    ns_hasher.update(&ctx_hasher.finish().to_le_bytes());
    let namespace_hash = ns_hasher.finish();

    let mut exact_hasher = Hash128::new();
    exact_hasher.update(&namespace_hash.to_le_bytes());
    hash_normalized_prompt(query_text.as_bytes(), &mut exact_hasher);
    let exact_hash = exact_hasher.finish();

    Some(ExtractedCacheQuery {
        namespace_hash,
        exact_hash,
        query_text,
    })
}

fn hash_normalized_prompt(raw: &[u8], hasher: &mut Hash128) {
    let mut end = raw.len();
    while end > 0
        && matches!(
            raw[end - 1],
            b' ' | b'\t' | b'\r' | b'\n' | b'?' | b'.' | b'!' | b',' | b';' | b':'
        )
    {
        end -= 1;
    }
    let mut in_ws = true;
    for &b in &raw[..end] {
        if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
            if !in_ws {
                hasher.update(b" ");
                in_ws = true;
            }
        } else {
            let lower = b.to_ascii_lowercase();
            hasher.update(&[lower]);
            in_ws = false;
        }
    }
}

struct Hash128 {
    lo: u64,
    hi: u64,
}

impl Hash128 {
    #[inline(always)]
    const fn new() -> Self {
        Self {
            lo: 0xcbf2_9ce4_8422_2325,
            hi: 0x8422_2325_cbf2_9ce4,
        }
    }

    #[inline(always)]
    fn update(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.lo ^= b as u64;
            self.lo = self.lo.wrapping_mul(0x0000_0100_0000_01b3);
            self.hi ^= (b as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
            self.hi = self.hi.rotate_left(13).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        }
    }

    #[inline(always)]
    const fn finish(&self) -> u128 {
        ((self.hi as u128) << 64) | (self.lo as u128)
    }
}

#[inline(always)]
fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() {
        match b[i] {
            b' ' | b'\t' | b'\r' | b'\n' => i += 1,
            _ => break,
        }
    }
    i
}

#[inline]
fn scan_json_string(b: &[u8], open_quote: usize) -> Option<(usize, usize)> {
    debug_assert_eq!(b[open_quote], b'"');
    let mut i = open_quote + 1;
    while i < b.len() {
        let rel = memchr2(b'"', b'\\', &b[i..])?;
        let hit = i + rel;
        if b[hit] == b'"' {
            return Some((open_quote + 1, hit));
        }
        i = hit + 2;
    }
    None
}

fn skip_json_value(b: &[u8], start: usize) -> Option<usize> {
    let i = skip_ws(b, start);
    if i >= b.len() {
        return None;
    }
    match b[i] {
        b'"' => {
            let (_, end) = scan_json_string(b, i)?;
            Some(end + 1)
        }
        b'{' | b'[' => {
            let mut depth = 0usize;
            let mut p = i;
            while p < b.len() {
                match b[p] {
                    b'"' => {
                        let (_, end) = scan_json_string(b, p)?;
                        p = end + 1;
                    }
                    b'{' | b'[' => {
                        depth += 1;
                        p += 1;
                    }
                    b'}' | b']' => {
                        depth -= 1;
                        p += 1;
                        if depth == 0 {
                            return Some(p);
                        }
                    }
                    _ => {
                        let rel = memchr(b'"', &b[p..]);
                        let mut q = p + 1;
                        let limit = rel.map(|r| p + r).unwrap_or(b.len());
                        while q < limit {
                            if matches!(b[q], b'{' | b'[' | b'}' | b']') {
                                break;
                            }
                            q += 1;
                        }
                        p = q;
                    }
                }
            }
            None
        }
        _ => {
            let mut p = i;
            while p < b.len() && !matches!(b[p], b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n')
            {
                p += 1;
            }
            Some(p)
        }
    }
}
