use std::marker::PhantomData;
use std::mem::{align_of, size_of};

use velda_core::memory::{ArenaRegion, FLAG_LOCAL, OwnerId, PAGE_SIZE, acquire_or_dedicated};

pub(crate) struct PageAlignedSlab<T> {
    region: ArenaRegion,
    owner: OwnerId,
    cap: usize,
    len: usize,
    _marker: PhantomData<T>,
}

// SAFETY: `PageAlignedSlab<T>` uniquely owns its backing `ArenaRegion` and contained `T` values.
unsafe impl<T: Send> Send for PageAlignedSlab<T> {}
// SAFETY: Shared references only expose `&[T]`, which is `Sync` whenever `T: Sync`.
unsafe impl<T: Sync> Sync for PageAlignedSlab<T> {}

impl<T> PageAlignedSlab<T> {
    pub fn with_pages_and_owner(min_pages: usize, owner: OwnerId) -> Self {
        assert!(
            size_of::<T>() > 0,
            "Zero-sized types are not supported in PageAlignedSlab"
        );
        assert!(
            align_of::<T>() <= PAGE_SIZE,
            "Element alignment cannot exceed PAGE_SIZE"
        );

        let min_pages_for_one = size_of::<T>().div_ceil(PAGE_SIZE).max(1);
        let pages = min_pages.max(min_pages_for_one);
        let byte_size = pages
            .checked_mul(PAGE_SIZE)
            .expect("PageAlignedSlab byte size overflow");
        let mut region = acquire_or_dedicated(owner, pages, FLAG_LOCAL);
        region.as_mut_slice()[..byte_size].fill(0);
        let cap = byte_size / size_of::<T>();

        Self {
            region,
            owner,
            cap,
            len: 0,
            _marker: PhantomData,
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[cfg(test)]
    #[inline]
    pub fn capacity(&self) -> usize {
        self.cap
    }

    #[cfg(test)]
    #[inline]
    pub fn page_count(&self) -> usize {
        self.region.num_pages()
    }

    #[cfg(test)]
    #[inline]
    pub fn byte_len(&self) -> usize {
        self.region.len_bytes()
    }

    #[inline]
    pub fn as_slice(&self) -> &[T] {
        // SAFETY: `region` is aligned to `PAGE_SIZE >= align_of::<T>()` and the first `len` elements are initialized.
        unsafe { std::slice::from_raw_parts(self.region.as_ptr().cast::<T>(), self.len) }
    }

    #[inline]
    pub fn as_mut_slice(&mut self) -> &mut [T] {
        // SAFETY: `&mut self` grants exclusive access; the first `len` elements are initialized and properly aligned.
        unsafe { std::slice::from_raw_parts_mut(self.region.as_mut_ptr().cast::<T>(), self.len) }
    }

    #[inline]
    pub fn push(&mut self, value: T) {
        if self.len == self.cap {
            self.grow_pages();
        }
        // SAFETY: `self.len < self.cap`, so slot `self.len` is within the allocated page buffer and properly aligned.
        unsafe {
            let dst = self.region.as_mut_ptr().cast::<T>().add(self.len);
            dst.write(value);
        }
        self.len += 1;
    }

    #[inline]
    pub fn swap_remove(&mut self, index: usize) -> Option<T> {
        if index >= self.len {
            return None;
        }
        self.len -= 1;
        // SAFETY: Both `index` and the former last element `self.len` are initialized and in bounds.
        unsafe {
            let base = self.region.as_mut_ptr().cast::<T>();
            let removed = base.add(index).read();
            if index != self.len {
                let last = base.add(self.len).read();
                base.add(index).write(last);
            }
            Some(removed)
        }
    }

    pub fn clear(&mut self) {
        let len = self.len;
        self.len = 0;
        let base = self.region.as_mut_ptr().cast::<T>();
        for i in 0..len {
            // SAFETY: Elements `0..len` are initialized; `self.len` is already zeroed for unwind safety.
            unsafe {
                std::ptr::drop_in_place(base.add(i));
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn grow_pages(&mut self) {
        let new_pages = self
            .region
            .num_pages()
            .checked_mul(2)
            .expect("PageAlignedSlab page count overflow");
        let new_bytes = new_pages
            .checked_mul(PAGE_SIZE)
            .expect("PageAlignedSlab byte size overflow");

        let mut new_region = acquire_or_dedicated(self.owner, new_pages, FLAG_LOCAL);
        if self.len > 0 {
            // SAFETY: `self.region` and `new_region` are non-overlapping page-aligned regions holding `self.len` initialized `T`s.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    self.region.as_ptr().cast::<T>(),
                    new_region.as_mut_ptr().cast::<T>(),
                    self.len,
                );
            }
        }

        self.region = new_region;
        self.cap = new_bytes / size_of::<T>();
    }
}

impl<T> Drop for PageAlignedSlab<T> {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velda_core::memory::register_global_owner;

    #[test]
    fn slab_growth_and_alignment() {
        #[repr(align(64))]
        #[derive(Debug, PartialEq)]
        struct Elem([u64; 8]);

        let owner = register_global_owner("conn_pool:test");
        let mut slab = PageAlignedSlab::<Elem>::with_pages_and_owner(1, owner);
        assert_eq!(slab.page_count(), 1);
        assert_eq!(slab.byte_len(), 4096);
        assert_eq!(slab.capacity(), 64);
        assert_eq!((slab.as_slice().as_ptr() as usize) % PAGE_SIZE, 0);

        for i in 0..64u64 {
            slab.push(Elem([i; 8]));
        }
        assert_eq!(slab.page_count(), 1);

        slab.push(Elem([64; 8]));
        assert_eq!(slab.page_count(), 2);
        assert_eq!(slab.byte_len(), 8192);
        assert_eq!(slab.capacity(), 128);
        assert_eq!((slab.as_slice().as_ptr() as usize) % PAGE_SIZE, 0);
        assert_eq!(slab.as_slice()[64], Elem([64; 8]));

        let removed = slab.swap_remove(0).unwrap();
        assert_eq!(removed, Elem([0; 8]));
        assert_eq!(slab.len(), 64);
        assert_eq!(slab.as_slice()[0], Elem([64; 8]));
    }
}
