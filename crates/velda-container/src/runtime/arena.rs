use velda_core::memory::PAGE_SIZE;

use crate::abi::env::wipe_bytes;
use crate::error::{ContainerError, ContainerTrap};
use crate::limits::{ContainerLimits, WASM_PAGE_SIZE};
use crate::sandbox::{ArenaLayout, GuardedArenaMap, GuardedFiberStack};
use crate::wasm::decode::{DataSegment, GlobalDef};

pub struct ContainerArena {
    map: GuardedArenaMap,
    pub layout: ArenaLayout,
    pub initial_memory_pages: u32,
    pub max_memory_pages: u32,
    pub current_memory_pages: u32,
    pub module_linear_len: usize,
    pub current_linear_len: usize,
    pub max_linear_len: usize,
    pub log_buf_off: usize,
    pub log_buf_cap: usize,
    pub log_buf_end: usize,
    pub env_buf_off: usize,
    pub env_buf_len: usize,
    pub etp_buf_off: usize,
    pub etp_buf_len: usize,
    pub ro_tail_end: usize,
    pub ro_tail_cap: usize,
    pub linear_len: usize,
    pub rodata_end: u32,
    pub value_stack_off: usize,
    pub value_stack_slots: usize,
    fiber_stack: Option<GuardedFiberStack>,
    dirty_bitmap: Box<[u64]>,
    ever_dirty_bitmap: Box<[u64]>,
    init_dirty_bitmap: Box<[u64]>,
    pub globals: Box<[u64]>,
    initial_globals: Box<[u64]>,
    mutable_segments: Box<[(u32, Box<[u8]>)]>,
    pub passive_data: Box<[Option<Box<[u8]>>]>,
    initial_passive_data: Box<[Option<Box<[u8]>>]>,
}

impl ContainerArena {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        initial_pages: u32,
        max_pages: u32,
        rodata_end: u32,
        limits: &ContainerLimits,
        globals: &[GlobalDef],
        data_segments: &[DataSegment],
        baked_env: &[u8],
        baked_etp: &[u8],
    ) -> Result<Self, ContainerError> {
        let layout = ArenaLayout::compute(
            initial_pages,
            max_pages,
            rodata_end,
            limits,
            baked_env.len(),
            baked_etp.len(),
        )?;
        let mut map = GuardedArenaMap::allocate(layout)?;

        if !baked_env.is_empty() {
            map.slice_rw_mut(layout.env_buf_off, layout.env_buf_len)
                .copy_from_slice(baked_env);
        }
        if !baked_etp.is_empty() {
            map.slice_rw_mut(layout.etp_buf_off, layout.etp_buf_len)
                .copy_from_slice(baked_etp);
        }

        let mut mutable_segments = Vec::new();
        let mut passive_data = Vec::with_capacity(data_segments.len());

        {
            let mem = map.slice_rw_mut(0, layout.module_linear_len);
            for seg in data_segments {
                if let Some(off) = seg.active_offset {
                    let start = off as usize;
                    let end = start.checked_add(seg.bytes.len()).ok_or_else(|| {
                        ContainerError::Validation("active data segment offset overflow".into())
                    })?;
                    if end > layout.module_linear_len {
                        return Err(ContainerError::Validation(format!(
                            "active data segment [{start}..{end}) exceeds linear memory {}",
                            layout.module_linear_len
                        )));
                    }
                    mem[start..end].copy_from_slice(&seg.bytes);
                    if end > layout.rodata_end as usize {
                        mutable_segments.push((off, seg.bytes.clone()));
                    }
                    passive_data.push(None);
                } else {
                    passive_data.push(Some(seg.bytes.clone()));
                }
            }
        }

        map.lock_readonly_regions()?;

        let initial_globals: Box<[u64]> = globals.iter().map(|g| g.init.to_u64()).collect();
        let live_globals = initial_globals.clone();

        Ok(Self {
            map,
            layout,
            initial_memory_pages: layout.initial_memory_pages,
            max_memory_pages: layout.max_memory_pages,
            current_memory_pages: layout.initial_memory_pages,
            module_linear_len: layout.module_linear_len,
            current_linear_len: layout.module_linear_len,
            max_linear_len: layout.max_linear_len,
            log_buf_off: layout.log_buf_off,
            log_buf_cap: layout.log_buf_cap,
            log_buf_end: layout.log_buf_end,
            env_buf_off: layout.env_buf_off,
            env_buf_len: layout.env_buf_len,
            etp_buf_off: layout.etp_buf_off,
            etp_buf_len: layout.etp_buf_len,
            ro_tail_end: layout.ro_tail_end,
            ro_tail_cap: layout.ro_tail_cap,
            linear_len: layout.linear_len,
            rodata_end: layout.rodata_end,
            value_stack_off: layout.value_stack_off,
            value_stack_slots: layout.value_stack_slots,
            fiber_stack: None,
            dirty_bitmap: vec![0u64; layout.bitmap_words].into_boxed_slice(),
            ever_dirty_bitmap: vec![0u64; layout.bitmap_words].into_boxed_slice(),
            init_dirty_bitmap: vec![0u64; layout.bitmap_words].into_boxed_slice(),
            globals: live_globals,
            initial_globals,
            mutable_segments: mutable_segments.into_boxed_slice(),
            initial_passive_data: passive_data.clone().into_boxed_slice(),
            passive_data: passive_data.into_boxed_slice(),
        })
    }

    #[inline]
    pub fn grow_memory_pages(&mut self, delta: u32, func_idx: u32) -> Result<u32, ContainerTrap> {
        let old_pages = self.current_memory_pages;
        let new_pages = self.layout.check_grow(old_pages, delta, func_idx)?;
        if new_pages == old_pages {
            return Ok(old_pages);
        }
        let old_bytes = self.current_linear_len;
        let new_bytes = (new_pages as usize) * WASM_PAGE_SIZE;
        if self.map.unlock_growth_range(old_bytes, new_bytes).is_err() {
            return Err(ContainerTrap::OutOfMemory {
                current_bytes: old_bytes as u32,
                requested_bytes: new_bytes as u64,
                limit_bytes: self.max_linear_len as u32,
                func_idx,
            });
        }
        self.current_memory_pages = new_pages;
        self.current_linear_len = new_bytes;
        Ok(old_pages)
    }

    #[inline(always)]
    pub fn linear_mem(&self) -> &[u8] {
        self.map.active_linear(self.current_linear_len)
    }

    #[inline(always)]
    pub fn active_linear_range(&self, start: usize, len: usize) -> &[u8] {
        assert!(start.saturating_add(len) <= self.current_linear_len);
        self.map.slice_ro(start, len)
    }

    #[inline(always)]
    pub fn active_linear_range_mut(&mut self, start: usize, len: usize) -> &mut [u8] {
        assert!(start >= self.layout.rodata_page_end);
        assert!(start.saturating_add(len) <= self.current_linear_len);
        self.map.slice_rw_mut(start, len)
    }

    #[inline(always)]
    pub fn log_buf(&self) -> &[u8] {
        self.map.slice_ro(self.log_buf_off, self.log_buf_cap)
    }

    #[inline(always)]
    pub fn log_buf_mut(&mut self) -> &mut [u8] {
        self.map.slice_rw_mut(self.log_buf_off, self.log_buf_cap)
    }

    #[inline(always)]
    pub fn read_host_slice(&self, ptr: u32, len: u32) -> Option<&[u8]> {
        let range = self
            .layout
            .check_host_read(self.current_linear_len, ptr, len)?;
        Some(self.map.slice_ro(range.start, range.len()))
    }

    #[inline(always)]
    pub fn write_host_slice_mut(
        &mut self,
        ptr: u32,
        len: usize,
    ) -> Result<Option<&mut [u8]>, ContainerTrap> {
        let Some(range) = self
            .layout
            .check_host_write(self.current_linear_len, ptr, len)?
        else {
            return Ok(None);
        };
        Ok(Some(self.map.slice_rw_mut(range.start, range.len())))
    }

    #[inline]
    pub fn memory_copy(
        &mut self,
        dst: u32,
        src: u32,
        len: usize,
        func_idx: u32,
    ) -> Result<(), ContainerTrap> {
        let s = self
            .layout
            .check_read(self.current_linear_len, src, 0, len, func_idx)?;
        let d = self
            .layout
            .check_write(self.current_linear_len, dst, 0, len, func_idx)?;
        if len > 0 {
            let base = self.map.base_ptr_mut();
            // SAFETY: `[s..s+len)` is verified readable and `[d..d+len)` is verified writable; `ptr::copy` handles overlap.
            unsafe {
                std::ptr::copy(base.add(s), base.add(d), len);
            }
            self.mark_dirty_range(d, len);
        }
        Ok(())
    }

    #[inline]
    pub fn memory_fill(
        &mut self,
        dst: u32,
        val: u8,
        len: usize,
        func_idx: u32,
    ) -> Result<(), ContainerTrap> {
        let d = self
            .layout
            .check_write(self.current_linear_len, dst, 0, len, func_idx)?;
        if len > 0 {
            self.map.slice_rw_mut(d, len).fill(val);
            self.mark_dirty_range(d, len);
        }
        Ok(())
    }

    #[inline]
    pub fn memory_init(
        &mut self,
        seg_idx: u32,
        dst: u32,
        src: usize,
        len: usize,
        func_idx: u32,
    ) -> Result<(), ContainerTrap> {
        let seg_len = self
            .passive_data
            .get(seg_idx as usize)
            .and_then(|s| s.as_deref())
            .map_or(0, <[u8]>::len);
        let src_end = src
            .checked_add(len)
            .ok_or(ContainerTrap::OutOfBoundsMemory {
                addr: src as u64,
                width: len as u32,
                mem_len: seg_len as u32,
                func_idx,
            })?;
        if src_end > seg_len {
            return Err(ContainerTrap::OutOfBoundsMemory {
                addr: src as u64,
                width: len as u32,
                mem_len: seg_len as u32,
                func_idx,
            });
        }
        let d = self
            .layout
            .check_write(self.current_linear_len, dst, 0, len, func_idx)?;
        if len > 0 {
            let seg = self.passive_data[seg_idx as usize].as_deref().unwrap();
            self.map
                .slice_rw_mut(d, len)
                .copy_from_slice(&seg[src..src_end]);
            self.mark_dirty_range(d, len);
        }
        Ok(())
    }

    #[inline(always)]
    pub fn linear_ptr_mut(&mut self) -> *mut u8 {
        self.map.base_ptr_mut()
    }

    #[inline(always)]
    pub fn dirty_bitmap_mut_ptr(&mut self) -> *mut u64 {
        self.dirty_bitmap.as_mut_ptr()
    }

    #[inline(always)]
    pub fn value_stack_mut(&mut self) -> &mut [u64] {
        self.map.value_stack_mut()
    }

    pub fn ensure_fiber_stack_top(&mut self) -> usize {
        if self.fiber_stack.is_none() {
            self.fiber_stack =
                Some(GuardedFiberStack::allocate().expect("allocate guarded fiber stack"));
        }
        self.fiber_stack.as_ref().unwrap().top()
    }

    #[inline(always)]
    pub fn mark_dirty_range(&mut self, addr: usize, len: usize) {
        if len == 0 || addr >= self.log_buf_end {
            return;
        }
        let end = addr.saturating_add(len).min(self.log_buf_end);
        let first_page = addr / PAGE_SIZE;
        let last_page = (end - 1) / PAGE_SIZE;
        for page in first_page..=last_page {
            self.dirty_bitmap[page >> 6] |= 1u64 << (page & 63);
        }
    }

    #[inline]
    pub fn dirty_page_count(&self) -> u32 {
        self.dirty_bitmap.iter().map(|w| w.count_ones()).sum()
    }

    fn wipe_dirty_pages(&mut self, volatile: bool) {
        let ro_end = self.rodata_end as usize;
        let cur_len = self.current_linear_len;
        let log_off = self.log_buf_off;
        let log_end = self.log_buf_end;

        for (word_idx, ((word, ever_word), init_word)) in self
            .dirty_bitmap
            .iter_mut()
            .zip(self.ever_dirty_bitmap.iter_mut())
            .zip(self.init_dirty_bitmap.iter())
            .enumerate()
        {
            let mut bits = *word | *ever_word | *init_word;
            *word = 0;
            *ever_word = 0;
            while bits != 0 {
                let tz = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let page_start = ((word_idx << 6) + tz) * PAGE_SIZE;
                let page_end = page_start + PAGE_SIZE;
                let (start, end) = if page_start < log_off {
                    (page_start.max(ro_end), page_end.min(cur_len))
                } else {
                    (page_start.max(log_off), page_end.min(log_end))
                };
                if start < end {
                    let dst = self.map.slice_rw_mut(start, end - start);
                    if volatile {
                        wipe_bytes(dst);
                    } else {
                        dst.fill(0);
                    }
                }
            }
        }
    }

    pub fn reset_after_trap(&mut self) {
        self.wipe_dirty_pages(false);
        self.map.relock_growth_gap(self.current_linear_len);
        self.current_memory_pages = self.initial_memory_pages;
        self.current_linear_len = self.module_linear_len;
        self.globals.copy_from_slice(&self.initial_globals);
        for (dst, src) in self
            .passive_data
            .iter_mut()
            .zip(self.initial_passive_data.iter())
        {
            if dst.is_none() && src.is_some() {
                *dst = src.clone();
            }
        }
        let ro_page_end = self.layout.rodata_page_end;
        let mod_len = self.module_linear_len;
        for (off, bytes) in &self.mutable_segments {
            let start = *off as usize;
            let end = start + bytes.len();
            if end <= mod_len && start >= ro_page_end {
                self.map
                    .slice_rw_mut(start, bytes.len())
                    .copy_from_slice(bytes);
            } else if end <= mod_len && end > self.rodata_end as usize {
                let wr_start = self.rodata_end as usize;
                let skip = wr_start - start;
                self.map
                    .slice_rw_mut(wr_start, end - wr_start)
                    .copy_from_slice(&bytes[skip..]);
            }
        }
    }

    #[inline]
    pub fn snapshot_init_dirty_pages(&mut self) {
        self.init_dirty_bitmap.copy_from_slice(&self.dirty_bitmap);
        self.dirty_bitmap.fill(0);
    }

    #[inline]
    pub fn clear_dirty_tracking(&mut self) {
        for (ever, cur) in self
            .ever_dirty_bitmap
            .iter_mut()
            .zip(self.dirty_bitmap.iter_mut())
        {
            *ever |= *cur;
            *cur = 0;
        }
    }
}

impl Drop for ContainerArena {
    fn drop(&mut self) {
        self.wipe_dirty_pages(true);
        if self.ro_tail_cap > 0 {
            self.map.unlock_ro_tail_for_wipe();
            if self.env_buf_len > 0 {
                wipe_bytes(self.map.slice_rw_mut(self.env_buf_off, self.env_buf_len));
            }
            if self.etp_buf_len > 0 {
                wipe_bytes(self.map.slice_rw_mut(self.etp_buf_off, self.etp_buf_len));
            }
        }
        wipe_bytes(self.map.value_stack_bytes_mut());
        for g in &mut self.globals {
            // SAFETY: volatile write prevents dead-store elimination of guest global state on drop.
            unsafe { std::ptr::write_volatile(g as *mut u64, 0) };
        }
    }
}
