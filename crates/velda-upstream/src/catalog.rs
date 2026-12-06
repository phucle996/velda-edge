use std::sync::Arc;

use arc_swap::ArcSwapOption;
use velda_core::memory::{
    ArenaRegion, FLAG_LOCAL, PAGE_SIZE, acquire_or_dedicated, register_global_owner,
};

static GLOBAL_UPSTREAM_CATALOG: ArcSwapOption<UpstreamCatalog> = ArcSwapOption::const_empty();

pub fn set_global_upstream_catalog(catalog: UpstreamCatalog) {
    GLOBAL_UPSTREAM_CATALOG.store(Some(Arc::new(catalog)));
}

pub fn with_upstream_bytes<R>(id: u16, f: impl FnOnce(&[u8]) -> R) -> R {
    if id == velda_core::UNASSIGNED_UPSTREAM_ID {
        return f(b"unmatched");
    }
    let guard = GLOBAL_UPSTREAM_CATALOG.load();
    if let Some(cat) = guard.as_ref()
        && let Some(bytes) = cat.get_bytes(id)
    {
        return f(bytes);
    }
    f(b"unmatched")
}

#[derive(Debug)]
pub struct UpstreamCatalog {
    region: ArenaRegion,
    entry_count: usize,
}

impl Default for UpstreamCatalog {
    fn default() -> Self {
        Self::build(std::iter::empty::<&str>())
    }
}

impl UpstreamCatalog {
    pub fn build(names: impl IntoIterator<Item = impl AsRef<str>>) -> Self {
        let names_vec: Vec<String> = names.into_iter().map(|n| n.as_ref().to_string()).collect();
        let count = names_vec.len();

        let data_start = count * 4;
        let total_name_bytes: usize = names_vec.iter().map(|n| n.len()).sum();
        let total_required = data_start + total_name_bytes;
        assert!(
            total_required <= u16::MAX as usize,
            "UpstreamCatalog size exceeds u16 offset table"
        );

        let pages = total_required.div_ceil(PAGE_SIZE).max(1);
        let owner = register_global_owner("upstream_catalog");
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
        let catalog = UpstreamCatalog::build(["grpc-payment", "http-catalog", "ws-chat", "ai"]);

        assert_eq!(catalog.entry_count, 4);
        assert_eq!(catalog.region.len_bytes(), PAGE_SIZE);
        assert_eq!((catalog.region.as_ptr() as usize) % PAGE_SIZE, 0);

        assert_eq!(catalog.get_bytes(0), Some(b"grpc-payment".as_slice()));
        assert_eq!(catalog.get_bytes(3), Some(b"ai".as_slice()));
        assert_eq!(catalog.get_bytes(4), None);
    }

    #[test]
    fn global_access() {
        set_global_upstream_catalog(UpstreamCatalog::build(["root", "auth-svc", "payment-svc"]));

        with_upstream_bytes(0, |bytes| assert_eq!(bytes, b"root"));
        with_upstream_bytes(1, |bytes| assert_eq!(bytes, b"auth-svc"));
        with_upstream_bytes(2, |bytes| assert_eq!(bytes, b"payment-svc"));
        with_upstream_bytes(velda_core::UNASSIGNED_UPSTREAM_ID, |bytes| {
            assert_eq!(bytes, b"unmatched")
        });
        with_upstream_bytes(999, |bytes| assert_eq!(bytes, b"unmatched"));
    }
}
