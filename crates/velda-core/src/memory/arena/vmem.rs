use std::ptr::NonNull;

#[cfg(target_os = "linux")]
use super::HUGE_PAGE_SIZE;
use super::{MemoryArena, PAGE_SIZE};

pub(super) enum VirtualBacking {
    #[cfg(target_os = "linux")]
    MmapReserved { len: usize },
    #[cfg(not(target_os = "linux"))]
    Heap(std::alloc::Layout),
}

pub(super) fn reserve_virtual_backing(reserved_bytes: usize) -> (NonNull<u8>, VirtualBacking) {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: Anonymous PROT_NONE virtual reservation uses zero physical RSS until mprotect commit.
        let raw = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                reserved_bytes,
                libc::PROT_NONE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        assert!(
            raw != libc::MAP_FAILED && !raw.is_null(),
            "MemoryArena virtual reservation failed for {reserved_bytes} bytes"
        );
        (
            NonNull::new(raw as *mut u8).unwrap(),
            VirtualBacking::MmapReserved {
                len: reserved_bytes,
            },
        )
    }

    #[cfg(not(target_os = "linux"))]
    {
        let layout = std::alloc::Layout::from_size_align(reserved_bytes, PAGE_SIZE)
            .expect("invalid MemoryArena layout");
        // SAFETY: `layout.size() > 0` and alignment is a power of two.
        let raw = unsafe { std::alloc::alloc_zeroed(layout) };
        assert!(!raw.is_null(), "MemoryArena heap allocation failed");
        (NonNull::new(raw).unwrap(), VirtualBacking::Heap(layout))
    }
}

pub(super) fn release_virtual_backing(base: NonNull<u8>, backing: &VirtualBacking) {
    match *backing {
        #[cfg(target_os = "linux")]
        VirtualBacking::MmapReserved { len } => {
            // SAFETY: `base` was returned by `libc::mmap` with exact length `len`.
            unsafe {
                libc::munmap(base.as_ptr() as *mut libc::c_void, len);
            }
        }
        #[cfg(not(target_os = "linux"))]
        VirtualBacking::Heap(layout) => {
            // SAFETY: `base` was allocated with `std::alloc::alloc_zeroed(layout)`.
            unsafe {
                std::alloc::dealloc(base.as_ptr(), layout);
            }
        }
    }
}

impl MemoryArena {
    pub(super) fn commit_range(&self, start_page: usize, num_pages: usize) -> bool {
        if num_pages == 0 {
            return true;
        }
        debug_assert!(start_page + num_pages <= self.total_pages);
        #[cfg(target_os = "linux")]
        {
            let byte_offset = start_page * PAGE_SIZE;
            let byte_len = num_pages * PAGE_SIZE;
            // SAFETY: `[byte_offset .. byte_offset + byte_len]` lies strictly inside the reserved mmap.
            unsafe {
                let ptr = self.base.as_ptr().add(byte_offset) as *mut libc::c_void;
                if libc::mprotect(ptr, byte_len, libc::PROT_READ | libc::PROT_WRITE) != 0 {
                    return false;
                }
                if byte_len >= HUGE_PAGE_SIZE {
                    let _ = libc::madvise(ptr, byte_len, libc::MADV_HUGEPAGE);
                }
                let byte_ptr = self.base.as_ptr().add(byte_offset);
                for p in 0..num_pages {
                    std::ptr::write_volatile(byte_ptr.add(p * PAGE_SIZE), 0);
                }
            }
        }
        true
    }

    pub(super) fn commit_range_demand_zero(&self, start_page: usize, num_pages: usize) -> bool {
        if num_pages == 0 {
            return true;
        }
        debug_assert!(start_page + num_pages <= self.total_pages);
        #[cfg(target_os = "linux")]
        {
            let byte_offset = start_page * PAGE_SIZE;
            let byte_len = num_pages * PAGE_SIZE;
            // SAFETY: `[byte_offset .. byte_offset + byte_len]` lies strictly inside the reserved
            // anonymous `PROT_NONE` mmap; `mprotect(PROT_READ|PROT_WRITE)` enables demand-zero
            // 4 KiB faulting without touching physical RAM.
            unsafe {
                let ptr = self.base.as_ptr().add(byte_offset) as *mut libc::c_void;
                if libc::mprotect(ptr, byte_len, libc::PROT_READ | libc::PROT_WRITE) != 0 {
                    return false;
                }
                // QUIRK: Prevent Linux THP (`always` mode) from faulting 2 MiB on a 1-byte write
                // inside a sparse demand-zero arena.
                let _ = libc::madvise(ptr, byte_len, libc::MADV_NOHUGEPAGE);
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let byte_offset = start_page * PAGE_SIZE;
            let byte_len = num_pages * PAGE_SIZE;
            // SAFETY: `[byte_offset .. byte_offset + byte_len]` lies inside the heap backing.
            unsafe {
                std::ptr::write_bytes(self.base.as_ptr().add(byte_offset), 0, byte_len);
            }
        }
        true
    }

    pub(super) fn discard_range_demand_zero(&self, start_page: usize, num_pages: usize) {
        if num_pages == 0 {
            return;
        }
        debug_assert!(start_page + num_pages <= self.total_pages);
        #[cfg(target_os = "linux")]
        {
            let byte_offset = start_page * PAGE_SIZE;
            let byte_len = num_pages * PAGE_SIZE;
            // SAFETY: `[byte_offset .. byte_offset + byte_len]` is exclusively owned by the caller;
            // `MADV_DONTNEED` immediately drops physical pages so subsequent reads return zero.
            unsafe {
                let ptr = self.base.as_ptr().add(byte_offset) as *mut libc::c_void;
                let _ = libc::madvise(ptr, byte_len, libc::MADV_DONTNEED);
                let _ = libc::madvise(ptr, byte_len, libc::MADV_NOHUGEPAGE);
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let byte_offset = start_page * PAGE_SIZE;
            let byte_len = num_pages * PAGE_SIZE;
            // SAFETY: `[byte_offset .. byte_offset + byte_len]` lies inside the heap backing.
            unsafe {
                std::ptr::write_bytes(self.base.as_ptr().add(byte_offset), 0, byte_len);
            }
        }
    }

    pub(super) fn decommit_range(&self, start_page: usize, num_pages: usize) {
        if num_pages == 0 {
            return;
        }
        debug_assert!(start_page + num_pages <= self.total_pages);
        #[cfg(target_os = "linux")]
        {
            let byte_offset = start_page * PAGE_SIZE;
            let byte_len = num_pages * PAGE_SIZE;
            // SAFETY: `[byte_offset .. byte_offset + byte_len]` lies inside the reserved mmap,
            // and the caller holds exclusive ownership of these free pages detached from `ArenaState`.
            unsafe {
                let ptr = self.base.as_ptr().add(byte_offset) as *mut libc::c_void;
                let _ = libc::madvise(ptr, byte_len, libc::MADV_DONTNEED);
                let _ = libc::mprotect(ptr, byte_len, libc::PROT_NONE);
            }
        }
    }
}
