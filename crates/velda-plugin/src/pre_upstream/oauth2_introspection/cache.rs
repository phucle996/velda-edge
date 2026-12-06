use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use http::header::HeaderValue;
use ring::digest::{Context as DigestContext, SHA256};
use ring::rand::{SecureRandom, SystemRandom};
use velda_core::HeaderKey;
use velda_core::memory::{ArenaRegion, FLAG_LOCAL, OwnerId, register_global_owner};

use crate::hook::current_worker_lane;
use crate::pre_upstream::jwt_auth::simd::{
    GROUP_WIDTH, TagLine, empty_slot_mask64, match_tag7_mask64, prefetch_bucket_l3,
};

pub(super) const MAX_OAUTH2_TOKEN_BYTES: usize = 16 * 1024;

const MAX_HOT_L3_TOTAL_BYTES: usize = 4 * 1024 * 1024;

const MAX_COLD_DRAM_TOTAL_BYTES: usize = 256 * 1024 * 1024;

const COLD_DRAM_MEMORY_PERCENT: usize = 2;

const TAG_HASH_MASK: u8 = 0x7F;
const TAG_REJECT_BIT: u8 = 0x80;

const FLAG_VALID_PASS: u8 = 0x01;
const FLAG_FORBIDDEN_SCOPE: u8 = 0x02;
const FLAG_UNAUTHORIZED: u8 = 0x04;
const FLAG_REVALIDATING: u8 = 0x80;

pub(super) type SharedProjectedHeaders = Arc<[(HeaderKey, HeaderValue)]>;

#[inline]
const fn compute_stale_refresh_secs(cache_ttl_seconds: u64) -> u64 {
    if cache_ttl_seconds <= 3 {
        0
    } else {
        let ten_pct = cache_ttl_seconds / 10;
        if ten_pct < 3 {
            3
        } else if ten_pct > 10 {
            10
        } else {
            ten_pct
        }
    }
}

#[inline]
const fn max_oauth2_cold_dram_bytes_for(total_memory_bytes: usize) -> usize {
    let pct = (total_memory_bytes / 100).saturating_mul(COLD_DRAM_MEMORY_PERCENT);
    if pct > MAX_COLD_DRAM_TOTAL_BYTES {
        MAX_COLD_DRAM_TOTAL_BYTES
    } else {
        pct
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CacheLookupKind {
    Miss,
    Hit,
    Stale,
    Forbidden,
    Unauthorized,
}

#[derive(Clone, Debug)]
pub(super) enum ColdOutcome {
    Allow(Option<SharedProjectedHeaders>),
    Forbidden,
    Unauthorized,
    Unavailable,
}

#[repr(C, align(64))]
struct BucketGroup {
    tags: TagLine,
    flags: [u8; GROUP_WIDTH],
    keys: [u128; GROUP_WIDTH],
    expiries: [u64; GROUP_WIDTH],
    reval_at: [u64; GROUP_WIDTH],
    headers: [Option<SharedProjectedHeaders>; GROUP_WIDTH],
    ref_mask: u64,
    clock_hand: u8,
}

impl BucketGroup {
    fn new() -> Self {
        Self {
            tags: TagLine([0u8; GROUP_WIDTH]),
            flags: [0u8; GROUP_WIDTH],
            keys: [0u128; GROUP_WIDTH],
            expiries: [0u64; GROUP_WIDTH],
            reval_at: [0u64; GROUP_WIDTH],
            headers: std::array::from_fn(|_| None),
            ref_mask: 0,
            clock_hand: 0,
        }
    }

    #[inline]
    fn select_slot(&mut self, fp: u128, tag7: u8, now_epoch: u64) -> usize {
        let mut hit_mask = match_tag7_mask64(&self.tags, tag7);
        while hit_mask != 0 {
            let idx = hit_mask.trailing_zeros() as usize;
            if self.keys[idx] == fp {
                return idx;
            }
            hit_mask &= hit_mask - 1;
        }

        let empty_mask = empty_slot_mask64(&self.tags);
        if empty_mask != 0 {
            return empty_mask.trailing_zeros() as usize;
        }

        let start = self.clock_hand as usize;
        for offset in 0..GROUP_WIDTH {
            let idx = (start + offset) & (GROUP_WIDTH - 1);
            if self.expiries[idx] <= now_epoch {
                self.clock_hand = ((idx + 1) & (GROUP_WIDTH - 1)) as u8;
                return idx;
            }
        }

        for offset in 0..GROUP_WIDTH {
            let idx = (start + offset) & (GROUP_WIDTH - 1);
            let bit = 1u64 << idx;
            if (self.ref_mask & bit) == 0 {
                self.clock_hand = ((idx + 1) & (GROUP_WIDTH - 1)) as u8;
                return idx;
            }
            self.ref_mask &= !bit;
        }

        let victim = start & (GROUP_WIDTH - 1);
        self.clock_hand = ((victim + 1) & (GROUP_WIDTH - 1)) as u8;
        victim
    }
}

struct LaneBuckets {
    hot: Option<ArenaRegion<BucketGroup>>,
    cold: Option<ArenaRegion<BucketGroup>>,
}

#[inline(never)]
#[cold]
fn alloc_bucket_groups(owner: OwnerId, count: usize) -> ArenaRegion<BucketGroup> {
    ArenaRegion::from_fn(owner, count, FLAG_LOCAL, |_| BucketGroup::new())
}

#[repr(C, align(64))]
struct CoreCacheLane {
    hot_base: AtomicPtr<BucketGroup>,
    owner: OwnerId,
    hot_groups_per_core: u16,
    cold_groups_per_core: u16,
    buckets: Mutex<LaneBuckets>,
}

impl CoreCacheLane {
    fn new(owner: OwnerId, hot_groups_per_core: u16, cold_groups_per_core: u16) -> Self {
        Self {
            hot_base: AtomicPtr::new(std::ptr::null_mut()),
            owner,
            hot_groups_per_core,
            cold_groups_per_core,
            buckets: Mutex::new(LaneBuckets {
                hot: None,
                cold: None,
            }),
        }
    }

    #[inline(always)]
    fn acquire_and_init_hot(&self) -> MutexGuard<'_, LaneBuckets> {
        let mut prealloc = if self.hot_base.load(Ordering::Acquire).is_null() {
            Some(alloc_bucket_groups(
                self.owner,
                self.hot_groups_per_core as usize,
            ))
        } else {
            None
        };
        let mut guard = self.buckets.lock().unwrap_or_else(|p| p.into_inner());
        if guard.hot.is_none() {
            let slice = prealloc.take().unwrap_or_else(|| {
                alloc_bucket_groups(self.owner, self.hot_groups_per_core as usize)
            });
            self.hot_base
                .store(slice.as_ptr().cast_mut(), Ordering::Release);
            guard.hot = Some(slice);
        }
        guard
    }

    #[inline(always)]
    fn acquire_if_init(&self) -> Option<MutexGuard<'_, LaneBuckets>> {
        if self.hot_base.load(Ordering::Relaxed).is_null() {
            return None;
        }
        let guard = self.buckets.lock().unwrap_or_else(|p| p.into_inner());
        if guard.hot.is_some() {
            Some(guard)
        } else {
            None
        }
    }
}

struct DisplacedSlot {
    tag: u8,
    flag: u8,
    fp: u128,
    exp: u64,
    reval_at: u64,
    headers: Option<SharedProjectedHeaders>,
}

enum DemoteOutcome {
    Done(Option<SharedProjectedHeaders>),
    NeedColdAlloc(DisplacedSlot),
}

#[inline]
fn write_cold_slot(
    cold_groups: &mut [BucketGroup],
    cold_group_mask: u16,
    victim: DisplacedSlot,
    now_epoch: u64,
) -> Option<SharedProjectedHeaders> {
    let cidx = ((victim.fp >> 20) as usize) & (cold_group_mask as usize);
    let Some(cgroup) = cold_groups.get_mut(cidx) else {
        return victim.headers;
    };
    let cslot = cgroup.select_slot(victim.fp, victim.tag & TAG_HASH_MASK, now_epoch);
    cgroup.tags.0[cslot] = victim.tag;
    cgroup.flags[cslot] = victim.flag & !FLAG_REVALIDATING;
    cgroup.keys[cslot] = victim.fp;
    cgroup.expiries[cslot] = victim.exp;
    cgroup.reval_at[cslot] = victim.reval_at;
    cgroup.ref_mask &= !(1u64 << cslot);
    std::mem::replace(&mut cgroup.headers[cslot], victim.headers)
}

#[inline]
fn try_demote_victim_if_valid(
    cold_opt: &mut Option<ArenaRegion<BucketGroup>>,
    cold_groups_per_core: u16,
    cold_group_mask: u16,
    victim: DisplacedSlot,
    now_epoch: u64,
) -> DemoteOutcome {
    let eligible = victim.tag != 0
        && victim.exp > now_epoch
        && (victim.flag & FLAG_UNAUTHORIZED) == 0
        && (victim.flag & (FLAG_VALID_PASS | FLAG_FORBIDDEN_SCOPE)) != 0;
    if !eligible || cold_groups_per_core == 0 {
        return DemoteOutcome::Done(victim.headers);
    }
    let Some(cold_groups) = cold_opt.as_mut() else {
        return DemoteOutcome::NeedColdAlloc(victim);
    };
    DemoteOutcome::Done(write_cold_slot(
        cold_groups,
        cold_group_mask,
        victim,
        now_epoch,
    ))
}

#[cold]
#[inline(never)]
fn finish_deferred_cold_demote(
    lane: &CoreCacheLane,
    cold_group_mask: u16,
    victim: DisplacedSlot,
    now_epoch: u64,
) -> Option<SharedProjectedHeaders> {
    let mut prealloc = Some(alloc_bucket_groups(
        lane.owner,
        lane.cold_groups_per_core as usize,
    ));
    let mut guard = lane.buckets.lock().unwrap_or_else(|p| p.into_inner());
    let cold_groups = guard.cold.get_or_insert_with(|| prealloc.take().unwrap());
    let dropped = write_cold_slot(cold_groups, cold_group_mask, victim, now_epoch);
    drop(guard);
    drop(prealloc);
    dropped
}

#[cfg(target_os = "linux")]
fn probe_per_core_l3_bytes() -> usize {
    let raw_size = std::fs::read_to_string("/sys/devices/system/cpu/cpu0/cache/index3/size")
        .ok()
        .and_then(|s| parse_sysfs_cache_bytes(&s));
    let shared_cpus =
        std::fs::read_to_string("/sys/devices/system/cpu/cpu0/cache/index3/shared_cpu_list")
            .ok()
            .map(|s| count_cpu_list(&s))
            .filter(|&c| c > 0);
    if let (Some(bytes), Some(cpus)) = (raw_size, shared_cpus) {
        return (bytes / cpus).max(128 * 1024);
    }
    1024 * 1024
}

#[cfg(not(target_os = "linux"))]
fn probe_per_core_l3_bytes() -> usize {
    1024 * 1024
}

#[cfg(target_os = "linux")]
fn parse_sysfs_cache_bytes(s: &str) -> Option<usize> {
    let t = s.trim();
    if let Some(k) = t.strip_suffix('K').or_else(|| t.strip_suffix('k')) {
        return k.trim().parse::<usize>().ok().map(|v| v * 1024);
    }
    if let Some(m) = t.strip_suffix('M').or_else(|| t.strip_suffix('m')) {
        return m.trim().parse::<usize>().ok().map(|v| v * 1024 * 1024);
    }
    t.parse::<usize>().ok()
}

#[cfg(target_os = "linux")]
fn count_cpu_list(s: &str) -> usize {
    let mut total = 0usize;
    for part in s.trim().split(',') {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        if let Some((a, b)) = p.split_once('-')
            && let (Ok(lo), Ok(hi)) = (a.trim().parse::<usize>(), b.trim().parse::<usize>())
            && hi >= lo
        {
            total += hi - lo + 1;
        } else if p.parse::<usize>().is_ok() {
            total += 1;
        }
    }
    total
}

#[repr(C, align(64))]
pub struct IntrospectionCache {
    boot_salt: [u8; 32],
    lanes: Option<Box<[CoreCacheLane]>>,
    cache_ttl_secs: u32,
    negative_ttl_secs: u32,
    lane_mask: u16,
    hot_group_mask: u16,
    cold_group_mask: u16,
    stale_refresh_secs: u8,
    enabled: u8,
}

const _: () = assert!(std::mem::size_of::<IntrospectionCache>() == 64);
const _: () = assert!(std::mem::align_of::<IntrospectionCache>() == 64);
const _: () = assert!(std::mem::size_of::<BucketGroup>() == 3264);
const _: () = assert!(std::mem::align_of::<BucketGroup>() == 64);
const _: () = assert!(std::mem::offset_of!(BucketGroup, tags) == 0);
const _: () = assert!(std::mem::align_of::<CoreCacheLane>() == 64);
const _: () = assert!(std::mem::size_of::<CoreCacheLane>().is_multiple_of(64));

impl IntrospectionCache {
    pub(super) fn new(cache_ttl_secs: u64, negative_ttl_secs: u64) -> Self {
        let cores = velda_core::worker::get_allowed_cores().len().max(1);
        let mem = velda_core::hardware::global_hardware_topology().memory_bytes();
        Self::hardware_sized(cores, mem, cache_ttl_secs, negative_ttl_secs)
    }

    fn hardware_sized(
        lane_count: usize,
        total_memory_bytes: usize,
        cache_ttl_secs: u64,
        negative_ttl_secs: u64,
    ) -> Self {
        let num_lanes = lane_count.clamp(1, 512).next_power_of_two();
        let per_core_l3 = probe_per_core_l3_bytes();
        let group_bytes = std::mem::size_of::<BucketGroup>().max(1);

        let global_hot_cap = (MAX_HOT_L3_TOTAL_BYTES / num_lanes).max(group_bytes);
        let hot_budget_bytes = (per_core_l3 / 16)
            .clamp(16 * 1024, 256 * 1024)
            .min(global_hot_cap);
        let raw_hot = (hot_budget_bytes / group_bytes).clamp(1, 64);
        let hot_groups = 1usize << raw_hot.ilog2();

        let dram_ceiling = max_oauth2_cold_dram_bytes_for(total_memory_bytes).max(group_bytes);
        let per_core_cold_bytes = (dram_ceiling / num_lanes).max(group_bytes);
        let raw_cold = (per_core_cold_bytes / group_bytes).clamp(1, 1024);
        let cold_groups = 1usize << raw_cold.ilog2();

        Self::with_tier_sizes(
            num_lanes,
            hot_groups,
            cold_groups,
            cache_ttl_secs,
            negative_ttl_secs,
        )
    }

    fn with_tier_sizes(
        lane_count: usize,
        hot_groups_per_core: usize,
        cold_groups_per_core: usize,
        cache_ttl_secs: u64,
        negative_ttl_secs: u64,
    ) -> Self {
        let mut boot_salt = [0u8; 32];
        if SystemRandom::new().fill(&mut boot_salt).is_err() {
            let seed = velda_core::clock::now_unix_nanos();
            for (i, b) in boot_salt.iter_mut().enumerate() {
                *b = ((seed >> ((i & 7) * 8)) as u8) ^ ((i as u8).wrapping_mul(0x9E));
            }
        }

        let pos_ttl = cache_ttl_secs.min(u32::MAX as u64) as u32;
        let neg_ttl = negative_ttl_secs.min(u32::MAX as u64) as u32;
        let stale_secs = compute_stale_refresh_secs(pos_ttl as u64) as u8;

        if pos_ttl == 0 && neg_ttl == 0 {
            return Self {
                boot_salt,
                lanes: None,
                cache_ttl_secs: 0,
                negative_ttl_secs: 0,
                lane_mask: 0,
                hot_group_mask: 0,
                cold_group_mask: 0,
                stale_refresh_secs: 0,
                enabled: 0,
            };
        }

        let num_lanes = lane_count.clamp(1, 512).next_power_of_two();
        let hot_groups = hot_groups_per_core.clamp(1, 256).next_power_of_two();
        let cold_groups = if cold_groups_per_core == 0 {
            0usize
        } else {
            cold_groups_per_core.clamp(1, 1024).next_power_of_two()
        };

        let owner = register_global_owner("oauth2_introspection");
        let mut lanes = Vec::with_capacity(num_lanes);
        for _ in 0..num_lanes {
            lanes.push(CoreCacheLane::new(
                owner,
                hot_groups as u16,
                cold_groups as u16,
            ));
        }

        Self {
            boot_salt,
            lanes: Some(lanes.into_boxed_slice()),
            cache_ttl_secs: pos_ttl,
            negative_ttl_secs: neg_ttl,
            lane_mask: (num_lanes - 1) as u16,
            hot_group_mask: (hot_groups - 1) as u16,
            cold_group_mask: if cold_groups > 0 {
                (cold_groups - 1) as u16
            } else {
                0
            },
            stale_refresh_secs: stale_secs,
            enabled: 1,
        }
    }

    #[inline(always)]
    pub(super) fn is_enabled(&self) -> bool {
        self.enabled != 0
    }

    #[inline(always)]
    pub(super) fn current_lane_idx(&self) -> usize {
        current_worker_lane() & (self.lane_mask as usize)
    }

    #[inline]
    pub(super) fn token_to_u128(&self, token: &str) -> u128 {
        let mut ctx = DigestContext::new(&SHA256);
        ctx.update(&self.boot_salt);
        ctx.update(&[0u8]);
        ctx.update(token.as_bytes());
        let d = ctx.finish();
        let bytes = d.as_ref();
        u128::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
            bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15],
        ])
    }

    #[inline(always)]
    pub(super) fn prefetch_control_l1(&self) {
        let ptr = (self as *const Self) as *const u8;
        #[cfg(target_arch = "x86_64")]
        // SAFETY: Prefetch is a non-faulting microarchitectural hint on x86_64.
        unsafe {
            core::arch::x86_64::_mm_prefetch(ptr as *const i8, core::arch::x86_64::_MM_HINT_T0);
        }
        #[cfg(target_arch = "aarch64")]
        // SAFETY: Prefetch is a non-faulting microarchitectural hint on aarch64.
        unsafe {
            core::arch::asm!(
                "prfm pldl1keep, [{0}]",
                in(reg) ptr,
                options(nostack, preserves_flags, readonly)
            );
        }
        #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
        let _ = ptr;
    }

    #[inline(always)]
    fn tag7_from_fp(fp: u128) -> u8 {
        let raw = ((fp >> 120) as u8) & TAG_HASH_MASK;
        if raw == 0 { 1 } else { raw }
    }

    #[inline(always)]
    fn hot_group_index(&self, fp: u128) -> usize {
        ((fp >> 4) as usize) & (self.hot_group_mask as usize)
    }

    #[inline]
    pub(super) fn lookup_and_apply<F>(
        &self,
        fp: u128,
        now_epoch: u64,
        mut apply_positive: F,
    ) -> CacheLookupKind
    where
        F: FnMut(&[(HeaderKey, HeaderValue)]),
    {
        let Some(lanes) = self.lanes.as_deref() else {
            return CacheLookupKind::Miss;
        };

        let lane_idx = self.current_lane_idx();
        let Some(lane) = lanes.get(lane_idx) else {
            return CacheLookupKind::Miss;
        };
        let hot_idx = self.hot_group_index(fp);
        let tag7 = Self::tag7_from_fp(fp);

        let base = lane.hot_base.load(Ordering::Acquire);
        if !base.is_null() {
            // SAFETY: `hot_base` points to an initialized slice of `hot_group_mask + 1` groups for `IntrospectionCache`'s lifetime.
            let target_ptr = unsafe { base.add(hot_idx) } as *const u8;
            prefetch_bucket_l3(target_ptr);
        }

        let Some(mut guard) = lane.acquire_if_init() else {
            return CacheLookupKind::Miss;
        };
        let cold_groups_cap = lane.cold_groups_per_core;
        let LaneBuckets { hot, cold } = &mut *guard;
        let Some(hot_groups) = hot.as_mut() else {
            return CacheLookupKind::Miss;
        };

        let Some(group) = hot_groups.get_mut(hot_idx) else {
            return CacheLookupKind::Miss;
        };
        let mut mask = match_tag7_mask64(&group.tags, tag7);
        while mask != 0 {
            let idx = mask.trailing_zeros() as usize;
            if group.keys[idx] == fp {
                let exp = group.expiries[idx];
                if exp <= now_epoch {
                    let old_hdrs = group.headers[idx].take();
                    group.tags.0[idx] = 0;
                    group.flags[idx] = 0;
                    group.keys[idx] = 0;
                    group.expiries[idx] = 0;
                    group.reval_at[idx] = 0;
                    group.ref_mask &= !(1u64 << idx);
                    drop(guard);
                    drop(old_hdrs);
                    return CacheLookupKind::Miss;
                }

                group.ref_mask |= 1u64 << idx;
                let flag = group.flags[idx];
                if (flag & FLAG_UNAUTHORIZED) != 0 {
                    return CacheLookupKind::Unauthorized;
                }
                if (flag & FLAG_FORBIDDEN_SCOPE) != 0 {
                    return CacheLookupKind::Forbidden;
                }
                if (flag & FLAG_VALID_PASS) != 0 {
                    if let Some(pairs) = group.headers[idx].as_deref() {
                        apply_positive(pairs);
                    }
                    let stale_window = self.stale_refresh_secs as u64;
                    if stale_window > 0 && exp.saturating_sub(now_epoch) <= stale_window {
                        let reval_in_flight = (flag & FLAG_REVALIDATING) != 0
                            && now_epoch.saturating_sub(group.reval_at[idx]) <= stale_window;
                        if !reval_in_flight {
                            return CacheLookupKind::Stale;
                        }
                    }
                    return CacheLookupKind::Hit;
                }
                return CacheLookupKind::Miss;
            }
            mask &= mask - 1;
        }

        if cold_groups_cap > 0
            && let Some(cold_groups) = cold.as_mut()
            && let Some(cgroup) =
                cold_groups.get_mut(((fp >> 20) as usize) & (self.cold_group_mask as usize))
        {
            let mut cmask = match_tag7_mask64(&cgroup.tags, tag7);
            while cmask != 0 {
                let cslot = cmask.trailing_zeros() as usize;
                if cgroup.keys[cslot] == fp {
                    let cexp = cgroup.expiries[cslot];
                    let ctag = cgroup.tags.0[cslot];
                    let cflag = cgroup.flags[cslot];
                    let chdrs = cgroup.headers[cslot].take();
                    cgroup.tags.0[cslot] = 0;
                    cgroup.flags[cslot] = 0;
                    cgroup.keys[cslot] = 0;
                    cgroup.expiries[cslot] = 0;
                    cgroup.reval_at[cslot] = 0;
                    cgroup.ref_mask &= !(1u64 << cslot);

                    if cexp <= now_epoch {
                        drop(guard);
                        drop(chdrs);
                        return CacheLookupKind::Miss;
                    }

                    let Some(hgroup) = hot_groups.get_mut(hot_idx) else {
                        return CacheLookupKind::Miss;
                    };
                    let hslot = hgroup.select_slot(fp, tag7, now_epoch);
                    let victim = DisplacedSlot {
                        tag: hgroup.tags.0[hslot],
                        flag: hgroup.flags[hslot],
                        fp: hgroup.keys[hslot],
                        exp: hgroup.expiries[hslot],
                        reval_at: hgroup.reval_at[hslot],
                        headers: hgroup.headers[hslot].take(),
                    };

                    let stale_window = self.stale_refresh_secs as u64;
                    let res = if (cflag & FLAG_FORBIDDEN_SCOPE) != 0 {
                        CacheLookupKind::Forbidden
                    } else if (cflag & FLAG_VALID_PASS) != 0 {
                        if let Some(pairs) = chdrs.as_deref() {
                            apply_positive(pairs);
                        }
                        if stale_window > 0 && cexp.saturating_sub(now_epoch) <= stale_window {
                            CacheLookupKind::Stale
                        } else {
                            CacheLookupKind::Hit
                        }
                    } else {
                        CacheLookupKind::Unauthorized
                    };

                    hgroup.tags.0[hslot] = ctag;
                    hgroup.flags[hslot] = cflag & !FLAG_REVALIDATING;
                    hgroup.keys[hslot] = fp;
                    hgroup.expiries[hslot] = cexp;
                    hgroup.reval_at[hslot] = 0;
                    hgroup.ref_mask |= 1u64 << hslot;
                    hgroup.headers[hslot] = chdrs;

                    let dropped = if victim.fp != fp {
                        match try_demote_victim_if_valid(
                            cold,
                            cold_groups_cap,
                            self.cold_group_mask,
                            victim,
                            now_epoch,
                        ) {
                            DemoteOutcome::Done(h) => h,
                            DemoteOutcome::NeedColdAlloc(deferred) => {
                                drop(guard);
                                let h = finish_deferred_cold_demote(
                                    lane,
                                    self.cold_group_mask,
                                    deferred,
                                    now_epoch,
                                );
                                drop(h);
                                return res;
                            }
                        }
                    } else {
                        victim.headers
                    };
                    drop(guard);
                    drop(dropped);
                    return res;
                }
                cmask &= cmask - 1;
            }
        }

        CacheLookupKind::Miss
    }

    #[cfg(test)]
    fn lookup(&self, fp: u128, now_epoch: u64) -> CacheLookupKind {
        self.lookup_and_apply(fp, now_epoch, |_| {})
    }

    #[inline]
    pub(super) fn mark_revalidating(&self, fp: u128, now_epoch: u64) -> bool {
        let Some(lanes) = self.lanes.as_deref() else {
            return false;
        };
        let Some(lane) = lanes.get(self.current_lane_idx()) else {
            return false;
        };
        let Some(mut guard) = lane.acquire_if_init() else {
            return false;
        };
        let Some(hot_groups) = guard.hot.as_mut() else {
            return false;
        };
        let hot_idx = self.hot_group_index(fp);
        let tag7 = Self::tag7_from_fp(fp);
        let Some(group) = hot_groups.get_mut(hot_idx) else {
            return false;
        };
        let stale_window = self.stale_refresh_secs as u64;

        let mut mask = match_tag7_mask64(&group.tags, tag7);
        while mask != 0 {
            let idx = mask.trailing_zeros() as usize;
            if group.keys[idx] == fp {
                let flag = group.flags[idx];
                if (flag & FLAG_REVALIDATING) != 0
                    && now_epoch.saturating_sub(group.reval_at[idx]) <= stale_window
                {
                    return false;
                }
                group.flags[idx] = flag | FLAG_REVALIDATING;
                group.reval_at[idx] = now_epoch;
                return true;
            }
            mask &= mask - 1;
        }
        false
    }

    #[inline]
    pub(super) fn finish_revalidation(&self, fp: u128) {
        self.finish_revalidation_on_lane(self.current_lane_idx(), fp);
    }

    pub(super) fn finish_revalidation_on_lane(&self, lane_idx: usize, fp: u128) {
        let Some(lanes) = self.lanes.as_deref() else {
            return;
        };
        let Some(lane) = lanes.get(lane_idx & (self.lane_mask as usize)) else {
            return;
        };
        let Some(mut guard) = lane.acquire_if_init() else {
            return;
        };
        let Some(hot_groups) = guard.hot.as_mut() else {
            return;
        };
        let hot_idx = self.hot_group_index(fp);
        let tag7 = Self::tag7_from_fp(fp);
        let Some(group) = hot_groups.get_mut(hot_idx) else {
            return;
        };

        let mut mask = match_tag7_mask64(&group.tags, tag7);
        while mask != 0 {
            let idx = mask.trailing_zeros() as usize;
            if group.keys[idx] == fp {
                group.flags[idx] &= !FLAG_REVALIDATING;
                return;
            }
            mask &= mask - 1;
        }
    }

    #[cfg(test)]
    fn store_positive(
        &self,
        fp: u128,
        has_required_scopes: bool,
        headers: Option<SharedProjectedHeaders>,
        token_exp_epoch: Option<u64>,
        now_epoch: u64,
    ) {
        self.store_positive_on_lane(
            self.current_lane_idx(),
            fp,
            has_required_scopes,
            headers,
            token_exp_epoch,
            now_epoch,
        );
    }

    pub(super) fn store_positive_on_lane(
        &self,
        lane_idx: usize,
        fp: u128,
        has_required_scopes: bool,
        headers: Option<SharedProjectedHeaders>,
        token_exp_epoch: Option<u64>,
        now_epoch: u64,
    ) {
        if self.cache_ttl_secs == 0 {
            return;
        }
        let mut effective_exp = now_epoch.saturating_add(self.cache_ttl_secs as u64);
        if let Some(exp) = token_exp_epoch {
            effective_exp = effective_exp.min(exp);
        }
        if effective_exp <= now_epoch {
            return;
        }

        let tag_bit = if has_required_scopes {
            0u8
        } else {
            TAG_REJECT_BIT
        };
        let flag_byte = if has_required_scopes {
            FLAG_VALID_PASS
        } else {
            FLAG_FORBIDDEN_SCOPE
        };
        self.write_slot_on_lane(
            lane_idx,
            fp,
            tag_bit,
            flag_byte,
            effective_exp,
            headers,
            now_epoch,
        );
    }

    #[cfg(test)]
    fn store_negative(&self, fp: u128, now_epoch: u64) {
        self.store_negative_on_lane(self.current_lane_idx(), fp, now_epoch);
    }

    pub(super) fn store_negative_on_lane(&self, lane_idx: usize, fp: u128, now_epoch: u64) {
        if self.negative_ttl_secs == 0 {
            return;
        }
        let expire = now_epoch.saturating_add(self.negative_ttl_secs as u64);
        if expire <= now_epoch {
            return;
        }
        self.write_slot_on_lane(
            lane_idx,
            fp,
            TAG_REJECT_BIT,
            FLAG_UNAUTHORIZED,
            expire,
            None,
            now_epoch,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn write_slot_on_lane(
        &self,
        lane_idx: usize,
        fp: u128,
        tag_polarity_bit: u8,
        flag_state: u8,
        expires_at: u64,
        headers: Option<SharedProjectedHeaders>,
        now_epoch: u64,
    ) {
        let Some(lanes) = self.lanes.as_deref() else {
            return;
        };
        let Some(lane) = lanes.get(lane_idx & (self.lane_mask as usize)) else {
            return;
        };
        let hot_idx = self.hot_group_index(fp);
        let tag7 = Self::tag7_from_fp(fp);

        let mut guard = lane.acquire_and_init_hot();
        let cold_groups_cap = lane.cold_groups_per_core;
        let LaneBuckets { hot, cold } = &mut *guard;
        let Some(hot_groups) = hot.as_mut() else {
            return;
        };

        let Some(group) = hot_groups.get_mut(hot_idx) else {
            return;
        };
        let slot = group.select_slot(fp, tag7, now_epoch);
        let is_refresh = group.tags.0[slot] != 0 && group.keys[slot] == fp;
        let victim = DisplacedSlot {
            tag: group.tags.0[slot],
            flag: group.flags[slot],
            fp: group.keys[slot],
            exp: group.expiries[slot],
            reval_at: group.reval_at[slot],
            headers: group.headers[slot].take(),
        };

        group.tags.0[slot] = tag_polarity_bit | tag7;
        group.flags[slot] = flag_state;
        group.keys[slot] = fp;
        group.expiries[slot] = expires_at;
        group.reval_at[slot] = 0;
        if is_refresh {
            group.ref_mask |= 1u64 << slot;
        } else {
            group.ref_mask &= !(1u64 << slot);
        }
        group.headers[slot] = headers;

        let mut stale_cold_hdrs = None;
        if cold_groups_cap > 0
            && let Some(cold_groups) = cold.as_mut()
            && let Some(cgroup) =
                cold_groups.get_mut(((fp >> 20) as usize) & (self.cold_group_mask as usize))
        {
            let mut cmask = match_tag7_mask64(&cgroup.tags, tag7);
            while cmask != 0 {
                let cslot = cmask.trailing_zeros() as usize;
                if cgroup.keys[cslot] == fp {
                    stale_cold_hdrs = cgroup.headers[cslot].take();
                    cgroup.tags.0[cslot] = 0;
                    cgroup.flags[cslot] = 0;
                    cgroup.keys[cslot] = 0;
                    cgroup.expiries[cslot] = 0;
                    cgroup.reval_at[cslot] = 0;
                    cgroup.ref_mask &= !(1u64 << cslot);
                    break;
                }
                cmask &= cmask - 1;
            }
        }

        let dropped = if victim.tag != 0 && victim.fp != fp {
            match try_demote_victim_if_valid(
                cold,
                cold_groups_cap,
                self.cold_group_mask,
                victim,
                now_epoch,
            ) {
                DemoteOutcome::Done(h) => h,
                DemoteOutcome::NeedColdAlloc(deferred) => {
                    drop(guard);
                    drop(stale_cold_hdrs);
                    let h = finish_deferred_cold_demote(
                        lane,
                        self.cold_group_mask,
                        deferred,
                        now_epoch,
                    );
                    drop(h);
                    return;
                }
            }
        } else {
            victim.headers
        };
        drop(guard);
        drop(stale_cold_hdrs);
        drop(dropped);
    }

    #[cfg(test)]
    fn is_cold_allocated_on_lane(&self, lane_idx: usize) -> bool {
        let Some(lanes) = self.lanes.as_deref() else {
            return false;
        };
        lanes[lane_idx & (self.lane_mask as usize)]
            .acquire_if_init()
            .is_some_and(|g| g.cold.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hook::set_current_worker_lane;

    #[test]
    fn lookup_and_stale() {
        assert_eq!(compute_stale_refresh_secs(3), 0);
        assert_eq!(compute_stale_refresh_secs(10), 3);
        assert_eq!(compute_stale_refresh_secs(50), 5);
        assert_eq!(compute_stale_refresh_secs(300), 10);

        let cache = IntrospectionCache::with_tier_sizes(2, 2, 4, 100, 10);
        let now = 1_000_000;
        let fp = cache.token_to_u128("opaque_tok_1");

        set_current_worker_lane(0);
        cache.store_positive(fp, true, None, Some(now + 200), now);
        assert_eq!(cache.lookup(fp, now + 50), CacheLookupKind::Hit);

        set_current_worker_lane(1);
        assert_eq!(cache.lookup(fp, now + 50), CacheLookupKind::Miss);
        set_current_worker_lane(0);

        assert_eq!(cache.lookup(fp, now + 95), CacheLookupKind::Stale);
        assert!(cache.mark_revalidating(fp, now + 95));
        assert!(!cache.mark_revalidating(fp, now + 96));
        assert_eq!(cache.lookup(fp, now + 96), CacheLookupKind::Hit);

        cache.store_negative(fp, now + 96);
        assert_eq!(cache.lookup(fp, now + 97), CacheLookupKind::Unauthorized);
    }

    #[test]
    fn tier_demote_and_revoke() {
        set_current_worker_lane(0);
        let cache = IntrospectionCache::with_tier_sizes(1, 1, 2, 300, 10);
        let now = 1_000_000;

        let valid_fp = cache.token_to_u128("valid_token_0");
        cache.store_positive(valid_fp, true, None, Some(now + 600), now);
        assert!(!cache.is_cold_allocated_on_lane(0));

        for i in 0..70u64 {
            let neg_fp = cache.token_to_u128(&format!("spray_401_{i}"));
            cache.store_negative(neg_fp, now);
        }
        assert!(cache.is_cold_allocated_on_lane(0));
        assert_eq!(cache.lookup(valid_fp, now + 5), CacheLookupKind::Hit);

        let sample_401 = cache.token_to_u128("spray_401_0");
        for i in 0..90u64 {
            let more_fp = cache.token_to_u128(&format!("more_tok_{i}"));
            cache.store_positive(more_fp, true, None, Some(now + 600), now);
        }
        assert_eq!(cache.lookup(sample_401, now + 5), CacheLookupKind::Miss);

        cache.store_negative(valid_fp, now + 5);
        assert_eq!(
            cache.lookup(valid_fp, now + 6),
            CacheLookupKind::Unauthorized
        );
        assert_eq!(cache.lookup(valid_fp, now + 20), CacheLookupKind::Miss);
    }
}
