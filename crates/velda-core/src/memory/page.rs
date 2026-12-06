use std::mem::{ManuallyDrop, align_of, size_of};
use std::ops::{Deref, DerefMut};
use std::ptr::NonNull;
use std::sync::Arc;

use super::arena::{MAX_OWNER_ID, MemoryArena, OwnerId, PAGE_SIZE, acquire_or_dedicated};
use super::ops::{copy_non_temporal, zero_non_temporal};

const FLAGS_SHIFT: u32 = 24;

pub struct ArenaRegion<T = u8> {
    arena: Arc<MemoryArena>,
    ptr: NonNull<T>,
    len: usize,
    start_page: u32,
    num_pages: u32,
    owner_and_flags: u32,
    generation: u32,
}

const _: () = assert!(size_of::<ArenaRegion>() == 40);

// SAFETY: `ArenaRegion<T>` exclusively owns its backing pages and contained `T` values.
unsafe impl<T: Send> Send for ArenaRegion<T> {}
// SAFETY: Shared references only expose `&[T]` to initialized elements.
unsafe impl<T: Sync> Sync for ArenaRegion<T> {}

impl<T> std::fmt::Debug for ArenaRegion<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ArenaRegion")
            .field("start_page", &self.start_page)
            .field("num_pages", &self.num_pages)
            .field("len", &self.len)
            .field("owner", &self.owner())
            .field("flags", &self.flags())
            .field("generation", &self.generation)
            .finish()
    }
}

impl ArenaRegion<u8> {
    #[inline(always)]
    pub(super) fn new(
        arena: Arc<MemoryArena>,
        start_page: u32,
        num_pages: u32,
        owner: OwnerId,
        flags: u8,
        generation: u32,
    ) -> Self {
        let ptr = NonNull::new(arena.page_ptr(start_page))
            .expect("MemoryArena page pointer must be non-null");
        let len = (num_pages as usize) * PAGE_SIZE;
        Self {
            arena,
            ptr,
            len,
            start_page,
            num_pages,
            owner_and_flags: (owner & MAX_OWNER_ID) | ((flags as u32) << FLAGS_SHIFT),
            generation,
        }
    }

    #[inline(always)]
    pub fn set_len(&mut self, len: usize) {
        assert!(
            len <= self.len_bytes(),
            "ArenaRegion len {len} exceeds capacity {}",
            self.len_bytes()
        );
        self.len = len;
    }

    #[inline]
    pub fn zero(&mut self) {
        let total = self.len_bytes();
        // SAFETY: `ptr` owns `total` committed writable bytes.
        let buf = unsafe { std::slice::from_raw_parts_mut(self.ptr.as_ptr(), total) };
        zero_non_temporal(buf);
    }

    #[inline]
    pub fn copy_from_non_temporal(&mut self, dst_offset: usize, src: &[u8]) {
        assert!(
            dst_offset + src.len() <= self.len_bytes(),
            "non-temporal copy exceeds ArenaRegion bounds"
        );
        // SAFETY: Bounds checked above; `ptr` owns `len_bytes()` writable bytes.
        let dst =
            unsafe { std::slice::from_raw_parts_mut(self.ptr.as_ptr().add(dst_offset), src.len()) };
        copy_non_temporal(src, dst);
    }
}

impl<T> ArenaRegion<T> {
    fn from_raw_bytes(raw: ArenaRegion<u8>, len: usize) -> Self {
        let raw = ManuallyDrop::new(raw);
        // SAFETY: `raw` is wrapped in `ManuallyDrop`, transferring `arena` ownership without double-drop.
        let arena = unsafe { std::ptr::read(&raw.arena) };
        Self {
            arena,
            ptr: raw.ptr.cast::<T>(),
            len,
            start_page: raw.start_page,
            num_pages: raw.num_pages,
            owner_and_flags: raw.owner_and_flags,
            generation: raw.generation,
        }
    }

    pub fn zeroed(owner: OwnerId, len: usize, flags: u8) -> Self {
        assert!(size_of::<T>() > 0, "ArenaRegion does not support ZST");
        assert!(
            align_of::<T>() <= PAGE_SIZE,
            "ArenaRegion element alignment exceeds PAGE_SIZE"
        );
        assert!(
            !std::mem::needs_drop::<T>(),
            "ArenaRegion::zeroed requires !needs_drop::<T>()"
        );

        let count = len.max(1);
        let byte_size = count
            .checked_mul(size_of::<T>())
            .expect("ArenaRegion byte size overflow");
        let num_pages = byte_size.div_ceil(PAGE_SIZE).max(1);
        let mut raw = acquire_or_dedicated(owner, num_pages, flags);
        raw.zero();
        Self::from_raw_bytes(raw, len)
    }

    pub fn zeroed_pages(owner: OwnerId, min_elems: usize, extra_pages: usize, flags: u8) -> Self {
        assert!(size_of::<T>() > 0, "ArenaRegion does not support ZST");
        assert!(
            align_of::<T>() <= PAGE_SIZE,
            "ArenaRegion element alignment exceeds PAGE_SIZE"
        );
        assert!(
            !std::mem::needs_drop::<T>(),
            "ArenaRegion::zeroed_pages requires !needs_drop::<T>()"
        );

        let min_bytes = min_elems
            .max(1)
            .checked_mul(size_of::<T>())
            .expect("ArenaRegion byte size overflow");
        let num_pages = min_bytes
            .div_ceil(PAGE_SIZE)
            .max(1)
            .saturating_add(extra_pages);
        let mut raw = acquire_or_dedicated(owner, num_pages, flags);
        let total_bytes = raw.len_bytes();
        raw.zero();
        let cap = total_bytes / size_of::<T>();
        Self::from_raw_bytes(raw, cap)
    }

    pub fn from_fn(owner: OwnerId, len: usize, flags: u8, mut f: impl FnMut(usize) -> T) -> Self {
        assert!(size_of::<T>() > 0, "ArenaRegion does not support ZST");
        assert!(
            align_of::<T>() <= PAGE_SIZE,
            "ArenaRegion element alignment exceeds PAGE_SIZE"
        );

        let count = len.max(1);
        let byte_size = count
            .checked_mul(size_of::<T>())
            .expect("ArenaRegion byte size overflow");
        let num_pages = byte_size.div_ceil(PAGE_SIZE).max(1);
        let raw = acquire_or_dedicated(owner, num_pages, flags);

        let mut region = Self::from_raw_bytes(raw, 0);
        let base = region.as_mut_ptr();
        for i in 0..len {
            let val = f(i);
            // SAFETY: `i < len` within the page-aligned region of `byte_size >= len * size_of::<T>()`.
            unsafe {
                base.add(i).write(val);
            }
            region.len = i + 1;
        }
        region
    }

    #[inline(always)]
    pub fn start_page(&self) -> u32 {
        self.start_page
    }

    #[inline(always)]
    pub fn num_pages(&self) -> usize {
        self.num_pages as usize
    }

    #[inline(always)]
    pub fn len_bytes(&self) -> usize {
        (self.num_pages as usize) * PAGE_SIZE
    }

    #[inline(always)]
    pub fn owner(&self) -> OwnerId {
        self.owner_and_flags & MAX_OWNER_ID
    }

    #[inline(always)]
    pub fn flags(&self) -> u8 {
        (self.owner_and_flags >> FLAGS_SHIFT) as u8
    }

    #[inline(always)]
    pub fn generation(&self) -> u32 {
        self.generation
    }

    #[inline(always)]
    pub fn len(&self) -> usize {
        self.len
    }

    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[inline(always)]
    pub fn as_ptr(&self) -> *const T {
        self.ptr.as_ptr()
    }

    #[inline(always)]
    pub fn as_mut_ptr(&mut self) -> *mut T {
        self.ptr.as_ptr()
    }

    #[inline(always)]
    pub fn as_slice(&self) -> &[T] {
        // SAFETY: `ptr` is `PAGE_SIZE`-aligned (`>= align_of::<T>()`) with `self.len` initialized elements.
        unsafe { std::slice::from_raw_parts(self.ptr.as_ptr(), self.len) }
    }

    #[inline(always)]
    pub fn as_mut_slice(&mut self) -> &mut [T] {
        // SAFETY: `&mut self` grants exclusive access to `self.len` initialized elements.
        unsafe { std::slice::from_raw_parts_mut(self.ptr.as_ptr(), self.len) }
    }
}

impl<T> Deref for ArenaRegion<T> {
    type Target = [T];

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        self.as_slice()
    }
}

impl<T> DerefMut for ArenaRegion<T> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.as_mut_slice()
    }
}

impl<T> Drop for ArenaRegion<T> {
    #[inline]
    fn drop(&mut self) {
        if std::mem::needs_drop::<T>() {
            let base = self.ptr.as_ptr();
            for i in 0..self.len {
                // SAFETY: Elements `0..self.len` are initialized and `&mut self` grants exclusive access.
                unsafe {
                    std::ptr::drop_in_place(base.add(i));
                }
            }
        }
        self.arena.release_region(
            self.start_page,
            self.num_pages,
            self.owner(),
            self.generation,
        );
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::memory::arena::{FLAG_LOCAL, register_global_owner};

    #[test]
    fn typed_drop_and_zeroed() {
        let owner = register_global_owner("region_test");
        let zeroed = ArenaRegion::<u64>::zeroed(owner, 16, FLAG_LOCAL);
        assert_eq!(zeroed.len(), 16);
        assert!(zeroed.iter().all(|&v| v == 0));

        let drops = Arc::new(AtomicUsize::new(0));
        struct DropCounter(Arc<AtomicUsize>);
        impl Drop for DropCounter {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
        }

        let region =
            ArenaRegion::from_fn(owner, 5, FLAG_LOCAL, |_| DropCounter(Arc::clone(&drops)));
        assert_eq!(region.len(), 5);
        drop(region);
        assert_eq!(drops.load(Ordering::Relaxed), 5);
    }
}
