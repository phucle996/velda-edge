use std::sync::Arc;

use super::super::page::ArenaRegion;
use super::{
    ArenaState, DrainingExtent, FLAG_CONTIGUOUS, FLAG_DEMAND_ZERO, FLAG_DRAINING, FLAG_SHARED,
    MAX_OWNER_ID, MemoryArena, OWNER_FREE, OWNER_READY, OwnerId, PageMeta, ShrinkerFn,
};

pub(super) fn insert_coalesced_extent(
    extents: &mut Vec<(u32, u32)>,
    start_page: u32,
    num_pages: u32,
) {
    let pos = extents
        .binary_search_by_key(&start_page, |&(s, _)| s)
        .unwrap_or_else(|p| p);
    extents.insert(pos, (start_page, num_pages));

    if pos + 1 < extents.len() {
        let (cur_s, cur_l) = extents[pos];
        let (next_s, next_l) = extents[pos + 1];
        if cur_s + cur_l == next_s {
            extents[pos] = (cur_s, cur_l + next_l);
            extents.remove(pos + 1);
        }
    }
    if pos > 0 {
        let (prev_s, prev_l) = extents[pos - 1];
        let (cur_s, cur_l) = extents[pos];
        if prev_s + prev_l == cur_s {
            extents[pos - 1] = (prev_s, prev_l + cur_l);
            extents.remove(pos);
        }
    }
}

pub(super) fn take_extent_at_least(extents: &mut Vec<(u32, u32)>, num_pages: usize) -> Option<u32> {
    let pos = extents
        .iter()
        .position(|&(_, len)| (len as usize) >= num_pages)?;
    let (start, len) = extents[pos];
    let rem = (len as usize) - num_pages;
    if rem == 0 {
        extents.remove(pos);
    } else {
        extents[pos] = (start + num_pages as u32, rem as u32);
    }
    Some(start)
}

pub(super) fn recycle_extent_locked(
    st: &mut ArenaState,
    start_page: u32,
    num_pages: u32,
    prev_owner: OwnerId,
) {
    let start = start_page as usize;
    let is_contiguous = (st.meta[start].flags() & FLAG_CONTIGUOUS) != 0;
    if !is_contiguous {
        let meta = &mut st.meta[start];
        meta.set(OWNER_READY, 0);
        meta.generation = meta.generation.wrapping_add(1);
        st.ready_pages.push(start_page);
        st.sub_owner_pages(prev_owner, 1);
        st.add_owner_pages(OWNER_READY, 1);
        return;
    }

    let count = num_pages as usize;
    for idx in start..start + count {
        let meta = &mut st.meta[idx];
        meta.set(OWNER_FREE, 0);
        meta.generation = meta.generation.wrapping_add(1);
    }
    st.sub_owner_pages(prev_owner, num_pages);
    insert_coalesced_extent(&mut st.top_free_extents, start_page, num_pages);
    st.top_free_pages += count;
}

fn take_top_free_extent(
    st: &mut ArenaState,
    owner: OwnerId,
    num_pages: usize,
    flags: u8,
) -> Option<(u32, u32)> {
    let start = take_extent_at_least(&mut st.top_free_extents, num_pages)?;
    st.top_free_pages -= num_pages;
    if st.top_free_pages < st.top_min_free_pages {
        st.top_min_free_pages = st.top_free_pages;
    }
    let generation = mark_extent_meta(
        &mut st.meta,
        start as usize,
        num_pages,
        owner,
        flags | FLAG_CONTIGUOUS,
    );
    st.add_owner_pages(owner, num_pages as u32);
    Some((start, generation))
}

fn mark_extent_meta(
    meta: &mut [PageMeta],
    start: usize,
    num_pages: usize,
    owner: OwnerId,
    flags: u8,
) -> u32 {
    let generation = meta[start].generation.wrapping_add(1);
    for m in &mut meta[start..start + num_pages] {
        m.set(owner, flags);
        m.generation = generation;
    }
    generation
}

impl MemoryArena {
    fn reclaim_owner(&self, owner: OwnerId, needed_pages: usize) -> usize {
        if owner <= OWNER_READY || needed_pages == 0 {
            return 0;
        }
        let callbacks: Vec<ShrinkerFn> = {
            let list = self.shrinkers.lock().unwrap_or_else(|e| e.into_inner());
            list.iter()
                .filter(|entry| entry.owner == owner)
                .map(|entry| Arc::clone(&entry.callback))
                .collect()
        };

        let mut reclaimed = 0usize;
        for cb in callbacks {
            if reclaimed >= needed_pages {
                break;
            }
            reclaimed += cb(needed_pages - reclaimed);
        }
        reclaimed
    }

    pub fn acquire(
        self: &Arc<Self>,
        owner: OwnerId,
        num_pages: usize,
        flags: u8,
    ) -> Option<ArenaRegion> {
        if owner <= OWNER_READY || owner > MAX_OWNER_ID || num_pages == 0 {
            return None;
        }
        if (flags & FLAG_SHARED) != 0 && (flags & FLAG_DEMAND_ZERO) != 0 {
            return None;
        }
        let caller_flags = flags & (FLAG_SHARED | FLAG_DEMAND_ZERO);
        if let Some(region) = self.try_acquire_once(owner, num_pages, caller_flags) {
            return Some(region);
        }
        if self.reclaim_owner(owner, num_pages) > 0 {
            return self.try_acquire_once(owner, num_pages, caller_flags);
        }
        None
    }

    fn try_acquire_once(
        self: &Arc<Self>,
        owner: OwnerId,
        num_pages: usize,
        flags: u8,
    ) -> Option<ArenaRegion> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !st.is_valid_owner(owner) {
            return None;
        }

        let demand_zero = (flags & FLAG_DEMAND_ZERO) != 0;

        if num_pages == 1 && !demand_zero {
            if st.ready_pages.is_empty() {
                self.reap_draining_locked(&mut st);
            }
            if st.ready_pages.is_empty() {
                self.commit_bottom_locked(&mut st, self.commit_stride_pages.max(1));
            }
            let page_idx = st.ready_pages.pop()?;
            let rem = st.ready_pages.len();
            if rem < st.low_min_free_pages {
                st.low_min_free_pages = rem;
            }
            let meta = &mut st.meta[page_idx as usize];
            debug_assert_eq!(meta.owner(), OWNER_READY);
            meta.set(owner, flags);
            meta.generation = meta.generation.wrapping_add(1);
            let generation = meta.generation;
            st.sub_owner_pages(OWNER_READY, 1);
            st.add_owner_pages(owner, 1);
            return Some(ArenaRegion::new(
                Arc::clone(self),
                page_idx,
                1,
                owner,
                flags,
                generation,
            ));
        }

        if demand_zero {
            if let Some(start) = take_extent_at_least(&mut st.top_uncommitted_extents, num_pages) {
                if !self.commit_range_demand_zero(start as usize, num_pages) {
                    insert_coalesced_extent(
                        &mut st.top_uncommitted_extents,
                        start,
                        num_pages as u32,
                    );
                    return None;
                }
                let generation = mark_extent_meta(
                    &mut st.meta,
                    start as usize,
                    num_pages,
                    owner,
                    flags | FLAG_CONTIGUOUS,
                );
                st.add_owner_pages(owner, num_pages as u32);
                return Some(ArenaRegion::new(
                    Arc::clone(self),
                    start,
                    num_pages as u32,
                    owner,
                    flags,
                    generation,
                ));
            }

            let avail = st.high_committed.saturating_sub(st.low_committed);
            if avail >= num_pages {
                let start = st.high_committed - num_pages;
                if !self.commit_range_demand_zero(start, num_pages) {
                    return None;
                }
                st.high_committed = start;
                let generation = mark_extent_meta(
                    &mut st.meta,
                    start,
                    num_pages,
                    owner,
                    flags | FLAG_CONTIGUOUS,
                );
                st.add_owner_pages(owner, num_pages as u32);
                return Some(ArenaRegion::new(
                    Arc::clone(self),
                    start as u32,
                    num_pages as u32,
                    owner,
                    flags,
                    generation,
                ));
            }

            let recycled =
                take_top_free_extent(&mut st, owner, num_pages, flags).or_else(|| {
                    if self.reap_draining_locked(&mut st) > 0 {
                        take_top_free_extent(&mut st, owner, num_pages, flags)
                    } else {
                        None
                    }
                })?;
            let (start, generation) = recycled;
            drop(st);
            self.discard_range_demand_zero(start as usize, num_pages);
            return Some(ArenaRegion::new(
                Arc::clone(self),
                start,
                num_pages as u32,
                owner,
                flags,
                generation,
            ));
        }

        if let Some((start, generation)) = take_top_free_extent(&mut st, owner, num_pages, flags) {
            return Some(ArenaRegion::new(
                Arc::clone(self),
                start,
                num_pages as u32,
                owner,
                flags,
                generation,
            ));
        }

        if self.reap_draining_locked(&mut st) > 0
            && let Some((start, generation)) =
                take_top_free_extent(&mut st, owner, num_pages, flags)
        {
            return Some(ArenaRegion::new(
                Arc::clone(self),
                start,
                num_pages as u32,
                owner,
                flags,
                generation,
            ));
        }

        let avail = st.high_committed.saturating_sub(st.low_committed);
        if avail >= num_pages {
            let start = st.high_committed - num_pages;
            if !self.commit_range(start, num_pages) {
                return None;
            }
            st.high_committed = start;
            let generation = mark_extent_meta(
                &mut st.meta,
                start,
                num_pages,
                owner,
                flags | FLAG_CONTIGUOUS,
            );
            st.add_owner_pages(owner, num_pages as u32);
            return Some(ArenaRegion::new(
                Arc::clone(self),
                start as u32,
                num_pages as u32,
                owner,
                flags,
                generation,
            ));
        }

        let start = take_extent_at_least(&mut st.top_uncommitted_extents, num_pages)?;
        if !self.commit_range(start as usize, num_pages) {
            insert_coalesced_extent(&mut st.top_uncommitted_extents, start, num_pages as u32);
            return None;
        }
        let generation = mark_extent_meta(
            &mut st.meta,
            start as usize,
            num_pages,
            owner,
            flags | FLAG_CONTIGUOUS,
        );
        st.add_owner_pages(owner, num_pages as u32);
        Some(ArenaRegion::new(
            Arc::clone(self),
            start,
            num_pages as u32,
            owner,
            flags,
            generation,
        ))
    }

    pub(in crate::memory) fn release_region(
        &self,
        start_page: u32,
        num_pages: u32,
        owner: OwnerId,
        generation: u32,
    ) -> bool {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let start = start_page as usize;
        let count = num_pages as usize;
        if count == 0 || start + count > st.meta.len() {
            return false;
        }
        for idx in start..start + count {
            let meta = st.meta[idx];
            if meta.owner() != owner
                || meta.generation != generation
                || (meta.flags() & FLAG_DRAINING) != 0
            {
                return false;
            }
        }

        let meta_flags = st.meta[start].flags();
        if (meta_flags & FLAG_DEMAND_ZERO) != 0 {
            for idx in start..start + count {
                let meta = &mut st.meta[idx];
                meta.set(OWNER_FREE, 0);
                meta.generation = meta.generation.wrapping_add(1);
            }
            st.sub_owner_pages(owner, num_pages);
            drop(st);

            self.decommit_range(start, count);

            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            insert_coalesced_extent(&mut st.top_uncommitted_extents, start_page, num_pages);
            while let Some(&(s, len)) = st.top_uncommitted_extents.first() {
                if s as usize == st.high_committed {
                    st.top_uncommitted_extents.remove(0);
                    st.high_committed += len as usize;
                } else {
                    break;
                }
            }
            return true;
        }

        let is_shared = (meta_flags & FLAG_SHARED) != 0;
        if is_shared {
            let retire_epoch = self.epochs.advance();
            if self.epochs.min_active_epoch() <= retire_epoch {
                for idx in start..start + count {
                    st.meta[idx].add_flag(FLAG_DRAINING);
                }
                st.draining.push(DrainingExtent {
                    start_page,
                    num_pages,
                    generation,
                    retire_epoch,
                });
                return true;
            }
        }

        recycle_extent_locked(&mut st, start_page, num_pages, owner);
        true
    }
}
