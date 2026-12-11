use super::alloc::{insert_coalesced_extent, recycle_extent_locked};
use super::{ArenaState, FLAG_DRAINING, MemoryArena, OWNER_FREE, OWNER_READY};

const SHRINK_IDLE_SECS: u64 = 30;

impl MemoryArena {
    pub(super) fn reap_draining_locked(&self, st: &mut ArenaState) -> usize {
        if st.draining.is_empty() {
            return 0;
        }
        let min_active = self.epochs.min_active_epoch();
        let mut reclaimed = 0usize;
        let mut write_idx = 0usize;

        for read_idx in 0..st.draining.len() {
            let entry = st.draining[read_idx];
            if entry.retire_epoch < min_active {
                let meta = st.meta[entry.start_page as usize];
                if meta.generation == entry.generation && (meta.flags() & FLAG_DRAINING) != 0 {
                    let prev_owner = meta.owner();
                    recycle_extent_locked(st, entry.start_page, entry.num_pages, prev_owner);
                    reclaimed += entry.num_pages as usize;
                }
            } else {
                st.draining[write_idx] = entry;
                write_idx += 1;
            }
        }
        st.draining.truncate(write_idx);
        reclaimed
    }

    pub(super) fn commit_bottom_locked(&self, st: &mut ArenaState, target_pages: usize) -> usize {
        let mut committed = 0usize;
        while committed < target_pages {
            let Some((start, len)) = st.uncommitted_ready.pop() else {
                break;
            };
            let take = (len as usize).min(target_pages - committed);
            if !self.commit_range(start as usize, take) {
                insert_coalesced_extent(&mut st.uncommitted_ready, start, len);
                return committed;
            }
            if take < len as usize {
                insert_coalesced_extent(
                    &mut st.uncommitted_ready,
                    start + take as u32,
                    len - take as u32,
                );
            }
            st.ready_pages.reserve(take);
            for p in (start as usize..start as usize + take).rev() {
                st.meta[p].set(OWNER_READY, 0);
                st.ready_pages.push(p as u32);
            }
            st.add_owner_pages(OWNER_READY, take as u32);
            committed += take;
        }

        if committed >= target_pages {
            return committed;
        }

        let avail = st.high_committed.saturating_sub(st.low_committed);
        if avail == 0 {
            return committed;
        }
        let to_commit = (target_pages - committed).min(avail);
        let start = st.low_committed;
        if !self.commit_range(start, to_commit) {
            return committed;
        }
        st.low_committed += to_commit;
        st.ready_pages.reserve(to_commit);
        for p in (start..start + to_commit).rev() {
            st.meta[p].set(OWNER_READY, 0);
            st.ready_pages.push(p as u32);
        }
        st.add_owner_pages(OWNER_READY, to_commit as u32);
        committed + to_commit
    }

    fn shrink_idle_batches_at(&self, now_sec: u64) -> usize {
        const MAX_BATCHES_PER_TICK: usize = 16;

        let stride = self.commit_stride_pages.max(1);
        let low_warm_cap = self.ready_low_watermark.max(stride);
        let top_warm_cap = 0usize;

        let (low_blocks, top_blocks) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());

            let cur_low = st.ready_pages.len();
            let mut low_blocks: Vec<(u32, u32)> = Vec::new();
            if cur_low < low_warm_cap + stride {
                st.low_shrink_since_sec = 0;
                st.low_min_free_pages = cur_low;
            } else if st.low_shrink_since_sec == 0 || st.low_min_free_pages < low_warm_cap + stride
            {
                st.low_shrink_since_sec = now_sec;
                st.low_min_free_pages = cur_low;
            } else if now_sec.saturating_sub(st.low_shrink_since_sec) >= SHRINK_IDLE_SECS {
                let mut budget =
                    ((st.low_min_free_pages - low_warm_cap) / stride).min(MAX_BATCHES_PER_TICK);
                let mut block_start = 0usize;
                while block_start + stride <= st.low_committed && budget > 0 {
                    if st.meta[block_start..block_start + stride]
                        .iter()
                        .all(|m| m.owner() == OWNER_READY)
                    {
                        for m in &mut st.meta[block_start..block_start + stride] {
                            m.set(OWNER_FREE, 0);
                        }
                        if let Some(last) = low_blocks.last_mut()
                            && last.0 as usize + last.1 as usize == block_start
                        {
                            last.1 += stride as u32;
                        } else {
                            low_blocks.push((block_start as u32, stride as u32));
                        }
                        budget -= 1;
                    }
                    block_start += stride;
                }
                if !low_blocks.is_empty() {
                    let removed: usize = low_blocks.iter().map(|(_, l)| *l as usize).sum();
                    let st_ref = &mut *st;
                    st_ref
                        .ready_pages
                        .retain(|&p| st_ref.meta[p as usize].owner() == OWNER_READY);
                    st.sub_owner_pages(OWNER_READY, removed as u32);
                    st.low_min_free_pages = st.ready_pages.len();
                    if st.ready_pages.len() < low_warm_cap + stride {
                        st.low_shrink_since_sec = 0;
                    }
                }
            }

            let cur_top = st.top_free_pages;
            let mut top_blocks: Vec<(u32, u32)> = Vec::new();
            if cur_top < top_warm_cap + stride {
                st.top_shrink_since_sec = 0;
                st.top_min_free_pages = cur_top;
            } else if st.top_shrink_since_sec == 0 || st.top_min_free_pages < top_warm_cap + stride
            {
                st.top_shrink_since_sec = now_sec;
                st.top_min_free_pages = cur_top;
            } else if now_sec.saturating_sub(st.top_shrink_since_sec) >= SHRINK_IDLE_SECS {
                let mut budget =
                    ((st.top_min_free_pages - top_warm_cap) / stride).min(MAX_BATCHES_PER_TICK);
                let mut next_extents = Vec::with_capacity(st.top_free_extents.len());
                let mut taken_total = 0usize;

                for &(start, len) in &st.top_free_extents {
                    let s = start as usize;
                    let end = s + len as usize;
                    let aligned_start = s.div_ceil(stride) * stride;
                    let aligned_end = (end / stride) * stride;
                    if budget > 0 && aligned_end > aligned_start {
                        let take_blocks = ((aligned_end - aligned_start) / stride).min(budget);
                        let take_pages = take_blocks * stride;
                        if aligned_start > s {
                            next_extents.push((start, (aligned_start - s) as u32));
                        }
                        top_blocks.push((aligned_start as u32, take_pages as u32));
                        if aligned_start + take_pages < end {
                            next_extents.push((
                                (aligned_start + take_pages) as u32,
                                (end - (aligned_start + take_pages)) as u32,
                            ));
                        }
                        budget -= take_blocks;
                        taken_total += take_pages;
                    } else {
                        next_extents.push((start, len));
                    }
                }

                if taken_total > 0 {
                    st.top_free_extents = next_extents;
                    st.top_free_pages -= taken_total;
                    st.top_min_free_pages = st.top_free_pages;
                    if st.top_free_pages < top_warm_cap + stride {
                        st.top_shrink_since_sec = 0;
                    }
                }
            }

            (low_blocks, top_blocks)
        };

        if low_blocks.is_empty() && top_blocks.is_empty() {
            return 0;
        }

        let mut decommitted = 0usize;
        for &(start, len) in &low_blocks {
            self.decommit_range(start as usize, len as usize);
            decommitted += len as usize;
        }
        for &(start, len) in &top_blocks {
            self.decommit_range(start as usize, len as usize);
            decommitted += len as usize;
        }

        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        for (start, len) in low_blocks {
            insert_coalesced_extent(&mut st.uncommitted_ready, start, len);
        }
        while let Some(&(s, len)) = st.uncommitted_ready.last() {
            if (s + len) as usize == st.low_committed {
                st.uncommitted_ready.pop();
                st.low_committed -= len as usize;
            } else {
                break;
            }
        }

        for (start, len) in top_blocks {
            insert_coalesced_extent(&mut st.top_uncommitted_extents, start, len);
        }
        while let Some(&(s, len)) = st.top_uncommitted_extents.first() {
            if s as usize == st.high_committed {
                st.top_uncommitted_extents.remove(0);
                st.high_committed += len as usize;
            } else {
                break;
            }
        }

        decommitted
    }

    pub fn maintain_ready_reserve(&self) -> (usize, usize) {
        self.maintain_ready_reserve_at(crate::clock::coarse_sec())
    }

    pub(super) fn maintain_ready_reserve_at(&self, now_sec: u64) -> (usize, usize) {
        let (reaped, committed) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let reaped = self.reap_draining_locked(&mut st);
            let mut committed = 0usize;
            if st.ready_pages.len() < self.ready_low_watermark {
                let needed =
                    (self.ready_low_watermark - st.ready_pages.len()).max(self.commit_stride_pages);
                committed = self.commit_bottom_locked(&mut st, needed);
            }
            (reaped, committed)
        };
        self.shrink_idle_batches_at(now_sec);
        (reaped, committed)
    }

    pub fn reap_draining(&self) -> usize {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.reap_draining_locked(&mut st)
    }
}
