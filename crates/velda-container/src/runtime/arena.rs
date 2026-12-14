use std::sync::OnceLock;

use velda_core::memory::{
    ArenaRegion, FLAG_DEMAND_ZERO, FLAG_LOCAL, OwnerId, PAGE_SIZE, acquire_or_dedicated,
    register_global_owner,
};

fn container_owner_id() -> OwnerId {
    static OWNER: OnceLock<OwnerId> = OnceLock::new();
    *OWNER.get_or_init(|| register_global_owner("velda_container"))
}

fn fiber_owner_id() -> OwnerId {
    static OWNER: OnceLock<OwnerId> = OnceLock::new();
    *OWNER.get_or_init(|| register_global_owner("velda_container_fiber"))
}

use crate::abi::env::wipe_bytes;
use crate::error::{ContainerError, ContainerTrap};
use crate::limits::{ContainerLimits, MAX_CALL_DEPTH, VALUE_STACK_SLOTS, WASM_PAGE_SIZE};
use crate::wasm::decode::{DataSegment, GlobalDef};

pub struct ContainerArena {
    region: ArenaRegion,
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
    fiber_stack: Option<ArenaRegion>,
    dirty_bitmap: Box<[u64]>,
    ever_dirty_bitmap: Box<[u64]>,
    init_dirty_bitmap: Box<[u64]>,
    pub globals: Box<[u64]>,
    initial_globals: Box<[u64]>,
    mutable_segments: Box<[(u32, Box<[u8]>)]>,
    pub passive_data: Box<[Option<Box<[u8]>>]>,
    initial_passive_data: Box<[Option<Box<[u8]>>]>,
}

// SAFETY: `ContainerArena` owns its backing `ArenaRegion` uniquely.
unsafe impl Send for ContainerArena {}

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
        let effective_max_pages = max_pages.max(initial_pages);
        let module_linear_len = (initial_pages as usize)
            .checked_mul(WASM_PAGE_SIZE)
            .ok_or_else(|| ContainerError::Memory("linear memory byte size overflow".into()))?;
        if rodata_end as usize > module_linear_len {
            return Err(ContainerError::Validation(format!(
                "rodata_end {rodata_end} exceeds initial linear memory {module_linear_len}"
            )));
        }
        let max_linear_len = (effective_max_pages as usize)
            .checked_mul(WASM_PAGE_SIZE)
            .ok_or_else(|| ContainerError::Memory("max linear memory byte size overflow".into()))?;
        let log_buf_cap = limits.max_log_bytes as usize;
        let log_buf_off = max_linear_len;
        let log_buf_end = log_buf_off
            .checked_add(log_buf_cap)
            .ok_or_else(|| ContainerError::Memory("log buffer byte size overflow".into()))?;
        let env_buf_off = log_buf_end;
        let env_buf_len = baked_env.len();
        let etp_buf_off = env_buf_off
            .checked_add(env_buf_len.next_multiple_of(4))
            .ok_or_else(|| ContainerError::Memory("etp buffer offset overflow".into()))?;
        let etp_buf_len = baked_etp.len();
        let ro_tail_end = if etp_buf_len > 0 {
            etp_buf_off
                .checked_add(etp_buf_len)
                .ok_or_else(|| ContainerError::Memory("etp buffer end overflow".into()))?
        } else if env_buf_len > 0 {
            env_buf_off
                .checked_add(env_buf_len)
                .ok_or_else(|| ContainerError::Memory("env buffer end overflow".into()))?
        } else {
            log_buf_end
        };
        let ro_tail_used = ro_tail_end - log_buf_end;
        let ro_tail_cap = if ro_tail_used > 0 {
            ro_tail_used.next_multiple_of(PAGE_SIZE)
        } else {
            0
        };
        let linear_len = log_buf_end
            .checked_add(ro_tail_cap)
            .ok_or_else(|| ContainerError::Memory("ro tail byte size overflow".into()))?;
        let value_stack_slots = VALUE_STACK_SLOTS;
        let value_stack_bytes = (value_stack_slots * 8).next_multiple_of(PAGE_SIZE);
        let total_bytes = linear_len
            .checked_add(value_stack_bytes)
            .ok_or_else(|| ContainerError::Memory("container arena byte size overflow".into()))?;
        let total_pages = total_bytes.div_ceil(PAGE_SIZE).max(1);

        let mut region = acquire_or_dedicated(
            container_owner_id(),
            total_pages,
            FLAG_LOCAL | FLAG_DEMAND_ZERO,
        );
        if env_buf_len > 0 {
            region.as_mut_slice()[env_buf_off..env_buf_off + env_buf_len]
                .copy_from_slice(baked_env);
        }
        if etp_buf_len > 0 {
            region.as_mut_slice()[etp_buf_off..etp_buf_off + etp_buf_len]
                .copy_from_slice(baked_etp);
        }

        let mut mutable_segments = Vec::new();
        let mut passive_data = Vec::with_capacity(data_segments.len());

        {
            let mem = &mut region.as_mut_slice()[..module_linear_len];
            for seg in data_segments {
                if let Some(off) = seg.active_offset {
                    let start = off as usize;
                    let end = start.checked_add(seg.bytes.len()).ok_or_else(|| {
                        ContainerError::Validation("active data segment offset overflow".into())
                    })?;
                    if end > module_linear_len {
                        return Err(ContainerError::Validation(format!(
                            "active data segment [{start}..{end}) exceeds linear memory {module_linear_len}"
                        )));
                    }
                    mem[start..end].copy_from_slice(&seg.bytes);
                    if end > rodata_end as usize {
                        mutable_segments.push((off, seg.bytes.clone()));
                    }
                    passive_data.push(None);
                } else {
                    passive_data.push(Some(seg.bytes.clone()));
                }
            }
        }

        let initial_globals: Box<[u64]> = globals.iter().map(|g| g.init.to_u64()).collect();
        let live_globals = initial_globals.clone();
        let writable_os_pages = log_buf_end.div_ceil(PAGE_SIZE);
        let bitmap_words = writable_os_pages.div_ceil(64).max(1);

        Ok(Self {
            region,
            initial_memory_pages: initial_pages,
            max_memory_pages: effective_max_pages,
            current_memory_pages: initial_pages,
            module_linear_len,
            current_linear_len: module_linear_len,
            max_linear_len,
            log_buf_off,
            log_buf_cap,
            log_buf_end,
            env_buf_off,
            env_buf_len,
            etp_buf_off,
            etp_buf_len,
            ro_tail_end,
            ro_tail_cap,
            linear_len,
            rodata_end,
            value_stack_off: linear_len,
            value_stack_slots,
            fiber_stack: None,
            dirty_bitmap: vec![0u64; bitmap_words].into_boxed_slice(),
            ever_dirty_bitmap: vec![0u64; bitmap_words].into_boxed_slice(),
            init_dirty_bitmap: vec![0u64; bitmap_words].into_boxed_slice(),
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
        if delta == 0 {
            return Ok(old_pages);
        }
        let new_pages = (old_pages as u64) + (delta as u64);
        if new_pages > self.max_memory_pages as u64 {
            return Err(ContainerTrap::OutOfMemory {
                current_bytes: self.current_linear_len as u32,
                requested_bytes: new_pages.saturating_mul(WASM_PAGE_SIZE as u64),
                limit_bytes: self.max_linear_len as u32,
                func_idx,
            });
        }
        self.current_memory_pages = new_pages as u32;
        self.current_linear_len = (new_pages as usize) * WASM_PAGE_SIZE;
        Ok(old_pages)
    }

    #[inline(always)]
    pub fn linear_mem(&self) -> &[u8] {
        &self.region.as_slice()[..self.linear_len]
    }

    #[inline(always)]
    pub fn linear_mem_mut(&mut self) -> &mut [u8] {
        &mut self.region.as_mut_slice()[..self.linear_len]
    }

    #[inline(always)]
    pub fn linear_ptr_mut(&mut self) -> *mut u8 {
        self.region.as_mut_ptr()
    }

    #[inline(always)]
    pub fn dirty_bitmap_mut_ptr(&mut self) -> *mut u64 {
        self.dirty_bitmap.as_mut_ptr()
    }

    #[inline(always)]
    pub fn value_stack_mut(&mut self) -> &mut [u64] {
        // SAFETY: `value_stack_off` is 4096-byte aligned (multiple of 8) and spans `value_stack_slots * 8` bytes.
        unsafe {
            let ptr = self.region.as_mut_ptr().add(self.value_stack_off) as *mut u64;
            std::slice::from_raw_parts_mut(ptr, self.value_stack_slots)
        }
    }

    pub fn ensure_fiber_stack_top(&mut self) -> usize {
        const MAX_FIBER_FRAME_BYTES: usize = (MAX_CALL_DEPTH as usize + 2) * 16;
        const FIBER_STACK_BYTES: usize = 16 * 1024;
        const _: () = assert!(MAX_FIBER_FRAME_BYTES <= FIBER_STACK_BYTES);
        let region = self.fiber_stack.get_or_insert_with(|| {
            acquire_or_dedicated(
                fiber_owner_id(),
                FIBER_STACK_BYTES / PAGE_SIZE,
                FLAG_LOCAL | FLAG_DEMAND_ZERO,
            )
        });
        let base = region.as_mut_ptr() as usize;
        (base + FIBER_STACK_BYTES) & !15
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

    pub fn reset_after_trap(&mut self) {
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

        let ro_end = self.rodata_end as usize;
        let log_buf_end = self.log_buf_end;
        let mem = &mut self.region.as_mut_slice()[..log_buf_end];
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
                let page = (word_idx << 6) + tz;
                let start = (page * PAGE_SIZE).max(ro_end);
                let end = ((page + 1) * PAGE_SIZE).min(log_buf_end);
                if start < end {
                    mem[start..end].fill(0);
                }
            }
        }
        for (off, bytes) in &self.mutable_segments {
            let start = *off as usize;
            let end = start + bytes.len();
            if end <= self.module_linear_len {
                mem[start..end].copy_from_slice(bytes);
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
        let ro_end = self.rodata_end as usize;
        let log_buf_end = self.log_buf_end;
        let mem = self.region.as_mut_slice();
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
                let page = (word_idx << 6) + tz;
                let start = (page * PAGE_SIZE).max(ro_end);
                let end = ((page + 1) * PAGE_SIZE).min(log_buf_end);
                if start < end {
                    wipe_bytes(&mut mem[start..end]);
                }
            }
        }
        if self.env_buf_len > 0 {
            let end = self.env_buf_off + self.env_buf_len;
            wipe_bytes(&mut mem[self.env_buf_off..end]);
        }
        if self.etp_buf_len > 0 {
            let end = self.etp_buf_off + self.etp_buf_len;
            wipe_bytes(&mut mem[self.etp_buf_off..end]);
        }
        let vstack_end = self.value_stack_off + self.value_stack_slots * 8;
        if vstack_end <= mem.len() {
            wipe_bytes(&mut mem[self.value_stack_off..vstack_end]);
        }
        for g in &mut self.globals {
            // SAFETY: volatile write prevents dead-store elimination of guest global state on drop.
            unsafe { std::ptr::write_volatile(g as *mut u64, 0) };
        }
    }
}
