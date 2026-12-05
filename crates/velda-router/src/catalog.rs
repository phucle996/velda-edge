use std::alloc::{Layout, alloc_zeroed, dealloc};
use std::ptr::NonNull;
use std::sync::Arc;

use arc_swap::ArcSwapOption;

static GLOBAL_ROUTE_CATALOG: ArcSwapOption<RouteCatalog> = ArcSwapOption::const_empty();

const PAGE_SIZE: usize = 4096;

pub fn set_global_route_catalog(catalog: RouteCatalog) {
    GLOBAL_ROUTE_CATALOG.store(Some(Arc::new(catalog)));
}

pub fn with_route_bytes<R>(id: u16, f: impl FnOnce(&[u8]) -> R) -> R {
    if id == velda_core::UNMATCHED_ROUTE_ID {
        return f(b"unmatched");
    }
    let guard = GLOBAL_ROUTE_CATALOG.load();
    if let Some(cat) = guard.as_ref()
        && let Some(bytes) = cat.get_bytes(id)
    {
        return f(bytes);
    }
    f(b"unmatched")
}

#[derive(Debug)]
pub struct RouteCatalog {
    ptr: NonNull<u8>,
    capacity: usize,
    entry_count: usize,
}

// SAFETY: `RouteCatalog` owns its immutable page-aligned allocation; no interior mutability exists.
unsafe impl Send for RouteCatalog {}
// SAFETY: Shared references only read immutable bytes within `[ptr, ptr + capacity)`.
unsafe impl Sync for RouteCatalog {}

impl Drop for RouteCatalog {
    fn drop(&mut self) {
        let layout = Layout::from_size_align(self.capacity, PAGE_SIZE)
            .expect("RouteCatalog layout must be valid");
        // SAFETY: `self.ptr` was allocated with `alloc_zeroed(layout)` and has not been freed.
        unsafe {
            dealloc(self.ptr.as_ptr(), layout);
        }
    }
}

impl Default for RouteCatalog {
    fn default() -> Self {
        Self::build(std::iter::empty::<&str>())
    }
}

impl RouteCatalog {
    pub fn build(names: impl IntoIterator<Item = impl AsRef<str>>) -> Self {
        let names_vec: Vec<String> = names.into_iter().map(|n| n.as_ref().to_string()).collect();
        let count = names_vec.len();

        let data_start = count * 4;
        let total_name_bytes: usize = names_vec.iter().map(|n| n.len()).sum();
        let total_required = data_start + total_name_bytes;
        assert!(
            total_required <= u16::MAX as usize,
            "RouteCatalog byte size {total_required} exceeds u16 offset limit"
        );

        let pages = total_required.div_ceil(PAGE_SIZE).max(1);
        let capacity = pages * PAGE_SIZE;

        let layout = Layout::from_size_align(capacity, PAGE_SIZE)
            .expect("Page layout creation must succeed");

        // SAFETY: `capacity >= PAGE_SIZE > 0` and `PAGE_SIZE` is a power of two.
        let raw_ptr = unsafe { alloc_zeroed(layout) };
        let ptr = NonNull::new(raw_ptr).expect("Page allocation failed");

        // SAFETY: `ptr` owns `capacity >= total_required` writable bytes; index slots occupy
        // `[0, data_start)` and route bytes occupy `[data_start, total_required)` without overlap.
        unsafe {
            let base = ptr.as_ptr();
            let mut current_data_offset = data_start;
            for (i, name) in names_vec.iter().enumerate() {
                let name_bytes = name.as_bytes();
                let name_len = name_bytes.len();

                let index_slot = base.add(i * 4);
                std::ptr::write_unaligned(index_slot as *mut u16, current_data_offset as u16);
                std::ptr::write_unaligned(index_slot.add(2) as *mut u16, name_len as u16);

                std::ptr::copy_nonoverlapping(
                    name_bytes.as_ptr(),
                    base.add(current_data_offset),
                    name_len,
                );

                current_data_offset += name_len;
            }
        }

        Self {
            ptr,
            capacity,
            entry_count: count,
        }
    }

    #[inline(always)]
    pub fn get_bytes(&self, id: u16) -> Option<&[u8]> {
        let idx = id as usize;
        if idx >= self.entry_count {
            return None;
        }

        // SAFETY: `self.ptr` points to `self.capacity` initialized, immutable bytes for `&self`.
        let slice = unsafe { std::slice::from_raw_parts(self.ptr.as_ptr(), self.capacity) };
        let slot_offset = idx * 4;
        let offset = u16::from_ne_bytes([slice[slot_offset], slice[slot_offset + 1]]) as usize;
        let len = u16::from_ne_bytes([slice[slot_offset + 2], slice[slot_offset + 3]]) as usize;

        Some(&slice[offset..offset + len])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_alignment() {
        let catalog = RouteCatalog::build(["healthz", "api-users", "api-orders", "checkout"]);

        assert_eq!(catalog.entry_count, 4);
        assert_eq!(catalog.capacity, PAGE_SIZE);
        assert_eq!((catalog.ptr.as_ptr() as usize) % PAGE_SIZE, 0);

        assert_eq!(catalog.get_bytes(0), Some(b"healthz".as_slice()));
        assert_eq!(catalog.get_bytes(3), Some(b"checkout".as_slice()));
        assert_eq!(catalog.get_bytes(4), None);
    }

    #[test]
    fn multi_page() {
        let routes: Vec<String> = (0..250)
            .map(|i| format!("route-very-long-service-name-prefix-and-suffix-{i}"))
            .collect();
        let catalog = RouteCatalog::build(&routes);

        assert_eq!(catalog.entry_count, 250);
        assert!(catalog.capacity >= PAGE_SIZE * 2);
        assert_eq!(catalog.capacity % PAGE_SIZE, 0);
        assert_eq!((catalog.ptr.as_ptr() as usize) % PAGE_SIZE, 0);

        for (i, name) in routes.iter().enumerate() {
            assert_eq!(catalog.get_bytes(i as u16), Some(name.as_bytes()));
        }
    }

    #[test]
    fn global_access() {
        set_global_route_catalog(RouteCatalog::build(["root", "api-users", "checkout"]));

        with_route_bytes(0, |bytes| assert_eq!(bytes, b"root"));
        with_route_bytes(1, |bytes| assert_eq!(bytes, b"api-users"));
        with_route_bytes(2, |bytes| assert_eq!(bytes, b"checkout"));
        with_route_bytes(velda_core::UNMATCHED_ROUTE_ID, |bytes| {
            assert_eq!(bytes, b"unmatched")
        });
        with_route_bytes(999, |bytes| assert_eq!(bytes, b"unmatched"));
    }
}
