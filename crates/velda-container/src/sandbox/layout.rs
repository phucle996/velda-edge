use std::ops::Range;

use velda_core::memory::PAGE_SIZE;

use crate::error::{ContainerError, ContainerTrap};
use crate::limits::{ContainerLimits, MAX_CALL_DEPTH, VALUE_STACK_SLOTS, WASM_PAGE_SIZE};

pub const GUARD_PAGE_BYTES: usize = PAGE_SIZE;
pub const MAX_FIBER_FRAME_BYTES: usize = (MAX_CALL_DEPTH as usize + 2) * 16;
pub const FIBER_STACK_BYTES: usize = 16 * 1024;

const _: () = assert!(GUARD_PAGE_BYTES.is_power_of_two());
const _: () = assert!(MAX_FIBER_FRAME_BYTES <= FIBER_STACK_BYTES);
const _: () = assert!(FIBER_STACK_BYTES.is_multiple_of(PAGE_SIZE));
const _: () = assert!(WASM_PAGE_SIZE.is_multiple_of(PAGE_SIZE));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArenaLayout {
    pub initial_memory_pages: u32,
    pub max_memory_pages: u32,
    pub rodata_end: u32,
    pub rodata_page_end: usize,
    pub module_linear_len: usize,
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
    pub middle_guard_off: usize,
    pub value_stack_off: usize,
    pub value_stack_slots: usize,
    pub value_stack_bytes: usize,
    pub usable_bytes: usize,
    pub bitmap_words: usize,
}

impl ArenaLayout {
    pub fn compute(
        initial_pages: u32,
        max_pages: u32,
        rodata_end: u32,
        limits: &ContainerLimits,
        env_buf_len: usize,
        etp_buf_len: usize,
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
        let rodata_page_end = (rodata_end as usize) & !(PAGE_SIZE - 1);
        let max_linear_len = (effective_max_pages as usize)
            .checked_mul(WASM_PAGE_SIZE)
            .ok_or_else(|| ContainerError::Memory("max linear memory byte size overflow".into()))?;
        let log_buf_cap = limits.max_log_bytes as usize;
        if !log_buf_cap.is_multiple_of(PAGE_SIZE) {
            return Err(ContainerError::Config(format!(
                "max_log_bytes {log_buf_cap} must be page-aligned"
            )));
        }
        let log_buf_off = max_linear_len;
        let log_buf_end = log_buf_off
            .checked_add(log_buf_cap)
            .ok_or_else(|| ContainerError::Memory("log buffer byte size overflow".into()))?;
        let env_buf_off = log_buf_end;
        let etp_buf_off = env_buf_off
            .checked_add(env_buf_len.next_multiple_of(4))
            .ok_or_else(|| ContainerError::Memory("etp buffer offset overflow".into()))?;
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
        let middle_guard_off = linear_len;
        let value_stack_off = middle_guard_off
            .checked_add(GUARD_PAGE_BYTES)
            .ok_or_else(|| ContainerError::Memory("middle guard offset overflow".into()))?;
        let value_stack_slots = VALUE_STACK_SLOTS;
        let value_stack_bytes = (value_stack_slots * 8).next_multiple_of(PAGE_SIZE);
        let usable_bytes = value_stack_off
            .checked_add(value_stack_bytes)
            .ok_or_else(|| ContainerError::Memory("container arena byte size overflow".into()))?;
        let writable_os_pages = log_buf_end.div_ceil(PAGE_SIZE);
        let bitmap_words = writable_os_pages.div_ceil(64).max(1);

        let layout = Self {
            initial_memory_pages: initial_pages,
            max_memory_pages: effective_max_pages,
            rodata_end,
            rodata_page_end,
            module_linear_len,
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
            middle_guard_off,
            value_stack_off,
            value_stack_slots,
            value_stack_bytes,
            usable_bytes,
            bitmap_words,
        };
        layout.assert_invariants();
        Ok(layout)
    }

    #[inline]
    pub fn assert_invariants(&self) {
        assert!(self.rodata_page_end <= self.rodata_end as usize);
        assert!(self.rodata_page_end.is_multiple_of(PAGE_SIZE));
        assert!(self.rodata_end as usize <= self.module_linear_len);
        assert!(self.module_linear_len <= self.max_linear_len);
        assert!(self.max_linear_len == self.log_buf_off);
        assert!(self.log_buf_off.is_multiple_of(PAGE_SIZE));
        assert!(self.log_buf_off <= self.log_buf_end);
        assert!(self.log_buf_end.is_multiple_of(PAGE_SIZE));
        assert!(self.log_buf_end == self.env_buf_off);
        assert!(self.env_buf_off <= self.etp_buf_off);
        assert!(self.etp_buf_off <= self.ro_tail_end || self.etp_buf_len == 0);
        assert!(self.ro_tail_end <= self.linear_len);
        assert!(self.linear_len.is_multiple_of(PAGE_SIZE));
        assert!(self.middle_guard_off == self.linear_len);
        assert!(self.value_stack_off == self.middle_guard_off + GUARD_PAGE_BYTES);
        assert!(self.value_stack_off.is_multiple_of(PAGE_SIZE));
        assert!(self.value_stack_bytes.is_multiple_of(PAGE_SIZE));
        assert!(self.usable_bytes == self.value_stack_off + self.value_stack_bytes);
        assert!(self.log_buf_end.div_ceil(PAGE_SIZE) <= self.bitmap_words * 64);
    }

    #[inline(always)]
    pub fn check_read(
        &self,
        current_linear_len: usize,
        base: u32,
        offset: u32,
        width: usize,
        func_idx: u32,
    ) -> Result<usize, ContainerTrap> {
        let addr = (base as u64) + (offset as u64);
        let end = addr + (width as u64);
        if end <= current_linear_len as u64
            || (addr >= self.log_buf_off as u64 && end <= self.ro_tail_end as u64)
        {
            return Ok(addr as usize);
        }
        Err(ContainerTrap::OutOfBoundsMemory {
            addr,
            width: width as u32,
            mem_len: current_linear_len as u32,
            func_idx,
        })
    }

    #[inline(always)]
    pub fn check_write(
        &self,
        current_linear_len: usize,
        base: u32,
        offset: u32,
        width: usize,
        func_idx: u32,
    ) -> Result<usize, ContainerTrap> {
        let addr = (base as u64) + (offset as u64);
        if addr < self.rodata_end as u64 {
            return Err(ContainerTrap::ReadOnlyMemoryWrite {
                addr: addr as u32,
                rodata_end: self.rodata_end,
                func_idx,
            });
        }
        let end = addr + (width as u64);
        if end <= current_linear_len as u64
            || (addr >= self.log_buf_off as u64 && end <= self.log_buf_end as u64)
        {
            return Ok(addr as usize);
        }
        Err(ContainerTrap::OutOfBoundsMemory {
            addr,
            width: width as u32,
            mem_len: current_linear_len as u32,
            func_idx,
        })
    }

    #[inline(always)]
    pub fn check_host_read(
        &self,
        current_linear_len: usize,
        ptr: u32,
        len: u32,
    ) -> Option<Range<usize>> {
        let start = ptr as usize;
        let end = start.checked_add(len as usize)?;
        if end <= current_linear_len || (start >= self.log_buf_off && end <= self.ro_tail_end) {
            Some(start..end)
        } else {
            None
        }
    }

    #[inline(always)]
    pub fn check_host_write(
        &self,
        current_linear_len: usize,
        ptr: u32,
        len: usize,
    ) -> Result<Option<Range<usize>>, ContainerTrap> {
        if len > 0 && ptr < self.rodata_end {
            return Err(ContainerTrap::ReadOnlyMemoryWrite {
                addr: ptr,
                rodata_end: self.rodata_end,
                func_idx: u32::MAX,
            });
        }
        let start = ptr as usize;
        let Some(end) = start.checked_add(len) else {
            return Ok(None);
        };
        if end <= current_linear_len {
            Ok(Some(start..end))
        } else {
            Ok(None)
        }
    }

    #[inline(always)]
    pub fn check_grow(
        &self,
        current_pages: u32,
        delta: u32,
        func_idx: u32,
    ) -> Result<u32, ContainerTrap> {
        if delta == 0 {
            return Ok(current_pages);
        }
        let new_pages = (current_pages as u64) + (delta as u64);
        if new_pages > self.max_memory_pages as u64 {
            return Err(ContainerTrap::OutOfMemory {
                current_bytes: (current_pages as usize * WASM_PAGE_SIZE) as u32,
                requested_bytes: new_pages.saturating_mul(WASM_PAGE_SIZE as u64),
                limit_bytes: self.max_linear_len as u32,
                func_idx,
            });
        }
        Ok(new_pages as u32)
    }
}
