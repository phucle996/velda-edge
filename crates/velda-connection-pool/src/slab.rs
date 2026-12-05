use std::alloc::{Layout, alloc_zeroed, dealloc, handle_alloc_error, realloc};
use std::marker::PhantomData;
use std::mem::{align_of, size_of};
use std::ptr::NonNull;

pub(crate) const PAGE_SIZE: usize = 4096;

pub(crate) struct PageAlignedSlab<T> {
    ptr: NonNull<u8>,
    pages: usize,
    cap: usize,
    len: usize,
    _marker: PhantomData<T>,
}

// SAFETY: `PageAlignedSlab<T>` uniquely owns its heap allocation and contained `T` values.
unsafe impl<T: Send> Send for PageAlignedSlab<T> {}
// SAFETY: Shared references only expose `&[T]`, which is `Sync` whenever `T: Sync`.
unsafe impl<T: Sync> Sync for PageAlignedSlab<T> {}

impl<T> PageAlignedSlab<T> {
    pub fn with_pages(min_pages: usize) -> Self {
        assert!(
            size_of::<T>() > 0,
            "Zero-sized types are not supported in PageAlignedSlab"
        );
        assert!(
            align_of::<T>() <= PAGE_SIZE,
            "Element alignment cannot exceed PAGE_SIZE"
        );

        let pages = min_pages.max(1);
        let byte_size = pages
            .checked_mul(PAGE_SIZE)
            .expect("PageAlignedSlab byte size overflow");
        let layout =
            Layout::from_size_align(byte_size, PAGE_SIZE).expect("Invalid PageAlignedSlab layout");

        // SAFETY: `byte_size >= PAGE_SIZE > 0` and `PAGE_SIZE` is a valid power-of-two alignment.
        let raw = unsafe { alloc_zeroed(layout) };
        let ptr = NonNull::new(raw).unwrap_or_else(|| handle_alloc_error(layout));
        let cap = byte_size / size_of::<T>();

        Self {
            ptr,
            pages,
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
        self.pages
    }

    #[cfg(test)]
    #[inline]
    pub fn byte_len(&self) -> usize {
        self.pages * PAGE_SIZE
    }

    #[inline]
    pub fn as_slice(&self) -> &[T] {
        // SAFETY: `ptr` is aligned to `PAGE_SIZE >= align_of::<T>()` and the first `len` elements are initialized.
        unsafe { std::slice::from_raw_parts(self.ptr.as_ptr() as *const T, self.len) }
    }

    #[inline]
    pub fn as_mut_slice(&mut self) -> &mut [T] {
        // SAFETY: `&mut self` grants exclusive access; the first `len` elements are initialized and properly aligned.
        unsafe { std::slice::from_raw_parts_mut(self.ptr.as_ptr() as *mut T, self.len) }
    }

    #[inline]
    pub fn push(&mut self, value: T) {
        if self.len == self.cap {
            self.grow_pages();
        }
        // SAFETY: `self.len < self.cap`, so slot `self.len` is within the allocated page buffer and properly aligned.
        unsafe {
            let dst = (self.ptr.as_ptr() as *mut T).add(self.len);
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
            let base = self.ptr.as_ptr() as *mut T;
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
        let base = self.ptr.as_ptr() as *mut T;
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
        let old_bytes = self.pages * PAGE_SIZE;
        let old_layout = Layout::from_size_align(old_bytes, PAGE_SIZE)
            .expect("Invalid old PageAlignedSlab layout");

        let new_pages = self
            .pages
            .checked_mul(2)
            .expect("PageAlignedSlab page count overflow");
        let new_bytes = new_pages
            .checked_mul(PAGE_SIZE)
            .expect("PageAlignedSlab byte size overflow");
        let new_layout = Layout::from_size_align(new_bytes, PAGE_SIZE)
            .expect("Invalid new PageAlignedSlab layout");

        // SAFETY: `ptr` was allocated with `old_layout` and `new_bytes > 0` matches `new_layout`.
        let new_raw = unsafe { realloc(self.ptr.as_ptr(), old_layout, new_bytes) };
        self.ptr = NonNull::new(new_raw).unwrap_or_else(|| handle_alloc_error(new_layout));
        self.pages = new_pages;
        self.cap = new_bytes / size_of::<T>();
    }
}

impl<T> Drop for PageAlignedSlab<T> {
    fn drop(&mut self) {
        self.clear();
        let bytes = self.pages * PAGE_SIZE;
        let layout =
            Layout::from_size_align(bytes, PAGE_SIZE).expect("Invalid PageAlignedSlab drop layout");
        // SAFETY: All elements were dropped in `clear()` and `ptr` was allocated with `layout`.
        unsafe {
            dealloc(self.ptr.as_ptr(), layout);
        }
    }
}

pub(crate) struct FixedPageSlab<T> {
    ptr: NonNull<u8>,
    pages: usize,
    cap: usize,
    _marker: PhantomData<T>,
}

// SAFETY: `FixedPageSlab<T>` uniquely owns its fixed page allocation and contained `T` values.
unsafe impl<T: Send> Send for FixedPageSlab<T> {}
// SAFETY: Shared references only expose `&[T]`, which is `Sync` whenever `T: Sync`.
unsafe impl<T: Sync> Sync for FixedPageSlab<T> {}

impl<T> FixedPageSlab<T> {
    pub fn with_capacity(min_slots: usize) -> Self {
        assert!(
            size_of::<T>() > 0,
            "Zero-sized types are not supported in FixedPageSlab"
        );
        assert!(
            align_of::<T>() <= PAGE_SIZE,
            "Element alignment cannot exceed PAGE_SIZE"
        );

        let min_bytes = min_slots
            .max(1)
            .checked_mul(size_of::<T>())
            .expect("FixedPageSlab byte size overflow");
        let pages = min_bytes.div_ceil(PAGE_SIZE).max(1);
        let byte_size = pages * PAGE_SIZE;
        let layout =
            Layout::from_size_align(byte_size, PAGE_SIZE).expect("Invalid FixedPageSlab layout");

        // SAFETY: `byte_size >= PAGE_SIZE > 0` and `PAGE_SIZE` is a valid power-of-two alignment.
        let raw = unsafe { alloc_zeroed(layout) };
        let ptr = NonNull::new(raw).unwrap_or_else(|| handle_alloc_error(layout));
        let cap = byte_size / size_of::<T>();

        Self {
            ptr,
            pages,
            cap,
            _marker: PhantomData,
        }
    }

    #[inline]
    pub fn as_slice(&self) -> &[T] {
        // SAFETY: `ptr` is aligned to `PAGE_SIZE >= align_of::<T>()` and holds `cap` zero-initialized slots.
        unsafe { std::slice::from_raw_parts(self.ptr.as_ptr() as *const T, self.cap) }
    }
}

impl<T> Drop for FixedPageSlab<T> {
    fn drop(&mut self) {
        let base = self.ptr.as_ptr() as *mut T;
        for i in 0..self.cap {
            // SAFETY: Each slot `0..cap` is valid and uniquely owned on Drop.
            unsafe {
                std::ptr::drop_in_place(base.add(i));
            }
        }
        let bytes = self.pages * PAGE_SIZE;
        let layout =
            Layout::from_size_align(bytes, PAGE_SIZE).expect("Invalid FixedPageSlab drop layout");
        // SAFETY: `ptr` was allocated with `alloc_zeroed` using the exact same `layout`.
        unsafe {
            dealloc(self.ptr.as_ptr(), layout);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slab_growth_and_alignment() {
        #[repr(align(64))]
        #[derive(Debug, PartialEq)]
        struct Elem([u64; 8]);

        let mut slab = PageAlignedSlab::<Elem>::with_pages(1);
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
