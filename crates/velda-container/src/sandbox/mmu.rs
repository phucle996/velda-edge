use velda_core::memory::PAGE_SIZE;

use crate::error::ContainerError;
use crate::sandbox::layout::{ArenaLayout, FIBER_STACK_BYTES, GUARD_PAGE_BYTES};

fn mmap_none(len: usize) -> Result<*mut u8, ContainerError> {
    // SAFETY: Anonymous private PROT_NONE reservation reserves virtual address space with zero physical RSS.
    let raw = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_NONE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        )
    };
    if raw == libc::MAP_FAILED {
        return Err(ContainerError::Memory(format!(
            "mmap(PROT_NONE, {len}) failed"
        )));
    }
    Ok(raw as *mut u8)
}

unsafe fn mprotect_range(ptr: *mut u8, len: usize, prot: i32) -> Result<(), ContainerError> {
    if len == 0 {
        return Ok(());
    }
    // SAFETY: Caller guarantees `ptr` is page-aligned and `[ptr..ptr+len)` lies inside a live mmap region.
    let rc = unsafe { libc::mprotect(ptr as *mut libc::c_void, len, prot) };
    if rc != 0 {
        return Err(ContainerError::Memory(format!(
            "mprotect(len={len}, prot={prot}) failed"
        )));
    }
    Ok(())
}

pub struct GuardedArenaMap {
    mmap_base: *mut u8,
    mmap_len: usize,
    mem_base: *mut u8,
    layout: ArenaLayout,
}

// SAFETY: `GuardedArenaMap` uniquely owns its anonymous private mapping.
unsafe impl Send for GuardedArenaMap {}

impl GuardedArenaMap {
    pub fn allocate(layout: ArenaLayout) -> Result<Self, ContainerError> {
        layout.assert_invariants();
        let mmap_len = GUARD_PAGE_BYTES
            .checked_add(layout.usable_bytes)
            .and_then(|v| v.checked_add(GUARD_PAGE_BYTES))
            .ok_or_else(|| ContainerError::Memory("guarded arena mmap length overflow".into()))?;

        let mmap_base = mmap_none(mmap_len)?;
        // SAFETY: `mmap_base` spans `GUARD_PAGE_BYTES + usable_bytes + GUARD_PAGE_BYTES`.
        let mem_base = unsafe { mmap_base.add(GUARD_PAGE_BYTES) };
        let rw = libc::PROT_READ | libc::PROT_WRITE;

        let init = (|| -> Result<(), ContainerError> {
            // SAFETY: Every sub-range is page-aligned and disjoint from leading/middle/trailing PROT_NONE guards.
            unsafe {
                mprotect_range(mem_base, layout.module_linear_len, rw)?;
                mprotect_range(mem_base.add(layout.log_buf_off), layout.log_buf_cap, rw)?;
                mprotect_range(mem_base.add(layout.env_buf_off), layout.ro_tail_cap, rw)?;
                mprotect_range(
                    mem_base.add(layout.value_stack_off),
                    layout.value_stack_bytes,
                    rw,
                )?;
            }
            Ok(())
        })();

        if let Err(e) = init {
            // SAFETY: `mmap_base..mmap_base+mmap_len` was allocated by `mmap_none` above.
            unsafe {
                libc::munmap(mmap_base as *mut libc::c_void, mmap_len);
            }
            return Err(e);
        }

        Ok(Self {
            mmap_base,
            mmap_len,
            mem_base,
            layout,
        })
    }

    pub fn lock_readonly_regions(&mut self) -> Result<(), ContainerError> {
        // SAFETY: `rodata_page_end` and `ro_tail_cap` are page-aligned inside `mem_base..mem_base+linear_len`.
        unsafe {
            mprotect_range(self.mem_base, self.layout.rodata_page_end, libc::PROT_READ)?;
            mprotect_range(
                self.mem_base.add(self.layout.env_buf_off),
                self.layout.ro_tail_cap,
                libc::PROT_READ,
            )?;
        }
        Ok(())
    }

    pub fn unlock_ro_tail_for_wipe(&mut self) {
        if self.layout.ro_tail_cap == 0 {
            return;
        }
        // SAFETY: `env_buf_off` and `ro_tail_cap` are page-aligned inside the owned mapping.
        let _ = unsafe {
            mprotect_range(
                self.mem_base.add(self.layout.env_buf_off),
                self.layout.ro_tail_cap,
                libc::PROT_READ | libc::PROT_WRITE,
            )
        };
    }

    pub fn unlock_growth_range(
        &mut self,
        old_len: usize,
        new_len: usize,
    ) -> Result<(), ContainerError> {
        if new_len <= old_len {
            return Ok(());
        }
        debug_assert!(old_len.is_multiple_of(PAGE_SIZE) && new_len.is_multiple_of(PAGE_SIZE));
        debug_assert!(new_len <= self.layout.max_linear_len);
        // SAFETY: `[old_len..new_len)` lies strictly inside the reserved `[0..max_linear_len)` growth region.
        unsafe {
            mprotect_range(
                self.mem_base.add(old_len),
                new_len - old_len,
                libc::PROT_READ | libc::PROT_WRITE,
            )
        }
    }

    pub fn relock_growth_gap(&mut self, current_len: usize) {
        let init_len = self.layout.module_linear_len;
        if current_len <= init_len {
            return;
        }
        let len = current_len - init_len;
        // SAFETY: `[init_len..current_len)` is page-aligned inside `[0..max_linear_len)`.
        unsafe {
            let ptr = self.mem_base.add(init_len) as *mut libc::c_void;
            let _ = libc::madvise(ptr, len, libc::MADV_DONTNEED);
            let _ = libc::mprotect(ptr, len, libc::PROT_NONE);
        }
    }

    #[inline(always)]
    pub fn base_ptr(&self) -> *const u8 {
        self.mem_base
    }

    #[inline(always)]
    pub fn base_ptr_mut(&mut self) -> *mut u8 {
        self.mem_base
    }

    #[inline(always)]
    pub fn active_linear(&self, cur_len: usize) -> &[u8] {
        debug_assert!(cur_len <= self.layout.max_linear_len);
        // SAFETY: `[0..cur_len)` is mapped at least `PROT_READ`.
        unsafe { std::slice::from_raw_parts(self.mem_base, cur_len) }
    }

    #[inline(always)]
    pub fn slice_ro(&self, start: usize, len: usize) -> &[u8] {
        // SAFETY: Caller verified `[start..start+len)` lies within a readable mapped sub-range.
        unsafe { std::slice::from_raw_parts(self.mem_base.add(start), len) }
    }

    #[inline(always)]
    pub fn slice_rw_mut(&mut self, start: usize, len: usize) -> &mut [u8] {
        // SAFETY: Caller verified `[start..start+len)` lies within a writable mapped sub-range.
        unsafe { std::slice::from_raw_parts_mut(self.mem_base.add(start), len) }
    }

    #[inline(always)]
    pub fn value_stack_mut(&mut self) -> &mut [u64] {
        // SAFETY: `value_stack_off` is page-aligned (8-byte aligned), RW, and isolated by PROT_NONE guards.
        unsafe {
            let ptr = self.mem_base.add(self.layout.value_stack_off) as *mut u64;
            std::slice::from_raw_parts_mut(ptr, self.layout.value_stack_slots)
        }
    }

    #[inline(always)]
    pub fn value_stack_bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: `value_stack_off..value_stack_off+value_stack_bytes` is mapped RW.
        unsafe {
            std::slice::from_raw_parts_mut(
                self.mem_base.add(self.layout.value_stack_off),
                self.layout.value_stack_bytes,
            )
        }
    }

    #[inline(always)]
    pub fn layout(&self) -> &ArenaLayout {
        &self.layout
    }
}

impl Drop for GuardedArenaMap {
    fn drop(&mut self) {
        if !self.mmap_base.is_null() && self.mmap_len > 0 {
            // SAFETY: `mmap_base..mmap_base+mmap_len` was created by `mmap_none` in `allocate`.
            unsafe {
                libc::munmap(self.mmap_base as *mut libc::c_void, self.mmap_len);
            }
        }
    }
}

pub struct GuardedFiberStack {
    mmap_base: *mut u8,
    mmap_len: usize,
    stack_top: usize,
}

// SAFETY: `GuardedFiberStack` uniquely owns its private mapping.
unsafe impl Send for GuardedFiberStack {}

impl GuardedFiberStack {
    pub fn allocate() -> Result<Self, ContainerError> {
        let mmap_len = GUARD_PAGE_BYTES + FIBER_STACK_BYTES + GUARD_PAGE_BYTES;
        let mmap_base = mmap_none(mmap_len)?;
        // SAFETY: Middle `FIBER_STACK_BYTES` pages are page-aligned between bottom and top PROT_NONE guards.
        let res = unsafe {
            mprotect_range(
                mmap_base.add(GUARD_PAGE_BYTES),
                FIBER_STACK_BYTES,
                libc::PROT_READ | libc::PROT_WRITE,
            )
        };
        if let Err(e) = res {
            // SAFETY: `mmap_base..mmap_base+mmap_len` was allocated by `mmap_none`.
            unsafe {
                libc::munmap(mmap_base as *mut libc::c_void, mmap_len);
            }
            return Err(e);
        }
        let stack_base = (mmap_base as usize) + GUARD_PAGE_BYTES;
        let stack_top = (stack_base + FIBER_STACK_BYTES) & !15;
        Ok(Self {
            mmap_base,
            mmap_len,
            stack_top,
        })
    }

    #[inline(always)]
    pub fn top(&self) -> usize {
        self.stack_top
    }
}

impl Drop for GuardedFiberStack {
    fn drop(&mut self) {
        if !self.mmap_base.is_null() && self.mmap_len > 0 {
            // SAFETY: `mmap_base..mmap_base+mmap_len` was allocated by `mmap_none` in `allocate`.
            unsafe {
                libc::munmap(self.mmap_base as *mut libc::c_void, self.mmap_len);
            }
        }
    }
}

pub struct GuardedCodeMap {
    mmap_base: *mut u8,
    mmap_len: usize,
    code_ptr: *const u8,
    code_len: usize,
}

// SAFETY: Executable code bytes are strictly immutable `PROT_READ | PROT_EXEC` after seal (W^X).
unsafe impl Send for GuardedCodeMap {}
// SAFETY: Shared read/execute across threads without interior mutability.
unsafe impl Sync for GuardedCodeMap {}

impl GuardedCodeMap {
    pub fn seal(code: &[u8]) -> Result<Self, ContainerError> {
        let code_len = code.len().next_multiple_of(PAGE_SIZE).max(PAGE_SIZE);
        let mmap_len = GUARD_PAGE_BYTES + code_len + GUARD_PAGE_BYTES;
        let mmap_base = mmap_none(mmap_len)?;
        // SAFETY: `code_ptr` is page-aligned inside `mmap_base`, bounded by leading & trailing PROT_NONE guards.
        let code_mut = unsafe { mmap_base.add(GUARD_PAGE_BYTES) };
        let res = (|| -> Result<(), ContainerError> {
            unsafe {
                mprotect_range(code_mut, code_len, libc::PROT_READ | libc::PROT_WRITE)?;
                std::ptr::copy_nonoverlapping(code.as_ptr(), code_mut, code.len());
                mprotect_range(code_mut, code_len, libc::PROT_READ | libc::PROT_EXEC)?;
            }
            Ok(())
        })();
        if let Err(e) = res {
            // SAFETY: `mmap_base..mmap_base+mmap_len` was allocated by `mmap_none`.
            unsafe {
                libc::munmap(mmap_base as *mut libc::c_void, mmap_len);
            }
            return Err(e);
        }
        Ok(Self {
            mmap_base,
            mmap_len,
            code_ptr: code_mut as *const u8,
            code_len,
        })
    }

    #[inline(always)]
    pub fn as_ptr(&self) -> *const u8 {
        self.code_ptr
    }

    #[inline(always)]
    pub fn byte_len(&self) -> usize {
        self.code_len
    }
}

impl Drop for GuardedCodeMap {
    fn drop(&mut self) {
        if !self.mmap_base.is_null() && self.mmap_len > 0 {
            // SAFETY: `mmap_base..mmap_base+mmap_len` was allocated by `mmap_none` in `seal`.
            unsafe {
                libc::munmap(self.mmap_base as *mut libc::c_void, self.mmap_len);
            }
        }
    }
}
