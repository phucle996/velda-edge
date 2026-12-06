use std::sync::Arc;

use arc_swap::ArcSwapOption;
use velda_core::memory::{
    ArenaRegion, FLAG_LOCAL, PAGE_SIZE, acquire_or_dedicated, register_global_owner,
};

static GLOBAL_ROUTE_CATALOG: ArcSwapOption<RouteCatalog> = ArcSwapOption::const_empty();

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
    region: ArenaRegion,
    entry_count: usize,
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
        let owner = register_global_owner("router_catalog");
        let mut region = acquire_or_dedicated(owner, pages, FLAG_LOCAL);
        let buf = region.as_mut_slice();
        buf[..total_required].fill(0);

        let mut current_data_offset = data_start;
        for (i, name) in names_vec.iter().enumerate() {
            let name_bytes = name.as_bytes();
            let name_len = name_bytes.len();
            let slot_offset = i * 4;
            buf[slot_offset..slot_offset + 2]
                .copy_from_slice(&(current_data_offset as u16).to_ne_bytes());
            buf[slot_offset + 2..slot_offset + 4].copy_from_slice(&(name_len as u16).to_ne_bytes());
            buf[current_data_offset..current_data_offset + name_len].copy_from_slice(name_bytes);
            current_data_offset += name_len;
        }

        Self {
            region,
            entry_count: count,
        }
    }

    #[inline(always)]
    pub fn get_bytes(&self, id: u16) -> Option<&[u8]> {
        let idx = id as usize;
        if idx >= self.entry_count {
            return None;
        }

        let slice = self.region.as_slice();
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
        assert_eq!(catalog.region.len_bytes(), PAGE_SIZE);
        assert_eq!((catalog.region.as_ptr() as usize) % PAGE_SIZE, 0);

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
        assert!(catalog.region.len_bytes() >= PAGE_SIZE * 2);
        assert_eq!(catalog.region.len_bytes() % PAGE_SIZE, 0);
        assert_eq!((catalog.region.as_ptr() as usize) % PAGE_SIZE, 0);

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
