use std::cell::Cell;
use std::io::IoSlice;
use std::marker::PhantomData;
use std::sync::Arc;

use super::arena::{FLAG_LOCAL, MemoryArena, OwnerId, PAGE_SIZE};
use super::ops::copy_non_temporal;

pub struct LocalPage {
    arena: Arc<MemoryArena>,
    page_idx: u32,
    owner: OwnerId,
    generation: u32,
    _not_sync: PhantomData<Cell<()>>,
}

impl LocalPage {
    #[inline(always)]
    pub(super) fn new(
        arena: Arc<MemoryArena>,
        page_idx: u32,
        owner: OwnerId,
        generation: u32,
    ) -> Self {
        Self {
            arena,
            page_idx,
            owner,
            generation,
            _not_sync: PhantomData,
        }
    }

    #[inline(always)]
    pub fn page_idx(&self) -> u32 {
        self.page_idx
    }

    #[inline(always)]
    pub fn generation(&self) -> u32 {
        self.generation
    }

    #[inline(always)]
    pub fn owner(&self) -> OwnerId {
        self.owner
    }

    #[inline(always)]
    pub fn as_ptr(&self) -> *const u8 {
        self.arena.page_ptr(self.page_idx)
    }

    #[inline(always)]
    pub fn as_mut_ptr(&mut self) -> *mut u8 {
        self.arena.page_ptr(self.page_idx)
    }

    #[inline(always)]
    pub fn as_slice(&self) -> &[u8] {
        // SAFETY: `LocalPage` uniquely owns `PAGE_SIZE` committed bytes at `page_idx`.
        unsafe { std::slice::from_raw_parts(self.arena.page_ptr(self.page_idx), PAGE_SIZE) }
    }

    #[inline(always)]
    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        // SAFETY: `&mut self` guarantees exclusive mutable access to `PAGE_SIZE` bytes at `page_idx`.
        unsafe { std::slice::from_raw_parts_mut(self.arena.page_ptr(self.page_idx), PAGE_SIZE) }
    }

    #[inline(always)]
    pub(super) fn into_raw_parts(self) -> (u32, u32) {
        let parts = (self.page_idx, self.generation);
        std::mem::forget(self);
        parts
    }
}

impl Drop for LocalPage {
    #[inline]
    fn drop(&mut self) {
        self.arena
            .release_local_page(self.page_idx, self.owner, self.generation);
    }
}

pub struct SharedPage {
    arena: Arc<MemoryArena>,
    page_idx: u32,
    owner: OwnerId,
    generation: u32,
    written: usize,
    _not_sync: PhantomData<Cell<()>>,
}

impl SharedPage {
    #[inline(always)]
    pub(super) fn new(
        arena: Arc<MemoryArena>,
        page_idx: u32,
        owner: OwnerId,
        generation: u32,
    ) -> Self {
        Self {
            arena,
            page_idx,
            owner,
            generation,
            written: 0,
            _not_sync: PhantomData,
        }
    }

    #[inline(always)]
    pub fn remaining(&self) -> usize {
        PAGE_SIZE - self.written
    }

    #[inline(always)]
    pub fn len(&self) -> usize {
        self.written
    }

    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.written == 0
    }

    #[inline(always)]
    pub fn as_mut_full_slice(&mut self) -> &mut [u8] {
        // SAFETY: All `PAGE_SIZE` bytes were zero-committed on page allocation and `&mut self` has exclusive access.
        unsafe { std::slice::from_raw_parts_mut(self.arena.page_ptr(self.page_idx), PAGE_SIZE) }
    }

    #[inline(always)]
    pub fn set_len(&mut self, len: usize) {
        assert!(len <= PAGE_SIZE);
        self.written = len;
    }

    #[inline]
    pub fn append(&mut self, src: &[u8]) -> usize {
        let to_copy = src.len().min(self.remaining());
        if to_copy == 0 {
            return 0;
        }
        // SAFETY: `written + to_copy <= PAGE_SIZE` and `&mut self` has exclusive write ownership before sealing.
        let dst = unsafe {
            std::slice::from_raw_parts_mut(
                self.arena.page_ptr(self.page_idx).add(self.written),
                to_copy,
            )
        };
        dst.copy_from_slice(&src[..to_copy]);
        self.written += to_copy;
        to_copy
    }

    #[inline]
    pub fn append_non_temporal(&mut self, src: &[u8]) -> usize {
        let to_copy = src.len().min(self.remaining());
        if to_copy == 0 {
            return 0;
        }
        // SAFETY: `written + to_copy <= PAGE_SIZE` and `&mut self` has exclusive write ownership before sealing.
        let dst = unsafe {
            std::slice::from_raw_parts_mut(
                self.arena.page_ptr(self.page_idx).add(self.written),
                to_copy,
            )
        };
        copy_non_temporal(&src[..to_copy], dst);
        self.written += to_copy;
        to_copy
    }

    #[inline]
    pub fn seal(self) -> SealedPage {
        let arena = Arc::clone(&self.arena);
        let page_idx = self.page_idx;
        let owner = self.owner;
        let generation = self.generation;
        let len = self.written;
        std::mem::forget(self);
        arena.seal_shared_page(page_idx, owner, generation);
        SealedPage {
            arena,
            page_idx,
            owner,
            generation,
            len,
        }
    }
}

impl Drop for SharedPage {
    #[inline]
    fn drop(&mut self) {
        self.arena
            .retire_shared_page(self.page_idx, self.owner, self.generation);
    }
}

pub struct SealedPage {
    arena: Arc<MemoryArena>,
    page_idx: u32,
    owner: OwnerId,
    generation: u32,
    len: usize,
}

// SAFETY: `SealedPage` is strictly read-only after `SharedPage::seal`; drop retires via QSBR epochs.
unsafe impl Send for SealedPage {}
// SAFETY: Shared references only expose immutable bytes backed by the arena until drop.
unsafe impl Sync for SealedPage {}

impl SealedPage {
    #[inline(always)]
    pub fn len(&self) -> usize {
        self.len
    }

    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[inline(always)]
    pub fn owner(&self) -> OwnerId {
        self.owner
    }

    #[inline(always)]
    pub fn as_slice(&self) -> &[u8] {
        // SAFETY: `len <= PAGE_SIZE` bytes were initialized before sealing and remain immutable until Drop.
        unsafe { std::slice::from_raw_parts(self.arena.page_ptr(self.page_idx), self.len) }
    }
}

impl Drop for SealedPage {
    #[inline]
    fn drop(&mut self) {
        self.arena
            .retire_shared_page(self.page_idx, self.owner, self.generation);
    }
}

pub struct PageChain {
    pages: Vec<SealedPage>,
    total_len: usize,
}

impl PageChain {
    pub fn from_slice(arena: &Arc<MemoryArena>, owner: OwnerId, data: &[u8]) -> Option<Self> {
        if data.is_empty() {
            return Some(Self {
                pages: Vec::new(),
                total_len: 0,
            });
        }
        let num_pages = data.len().div_ceil(PAGE_SIZE);
        let mut pages = Vec::with_capacity(num_pages);
        let mut offset = 0usize;
        while offset < data.len() {
            let mut page = arena.alloc_page_shared(owner)?;
            let n = page.append_non_temporal(&data[offset..]);
            offset += n;
            pages.push(page.seal());
        }
        Some(Self {
            pages,
            total_len: data.len(),
        })
    }

    #[inline(always)]
    pub fn len(&self) -> usize {
        self.total_len
    }

    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.total_len == 0
    }

    #[inline(always)]
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    #[inline]
    pub fn fill_io_slices<'a>(&'a self, out: &mut Vec<IoSlice<'a>>) {
        out.clear();
        out.reserve(self.pages.len());
        for page in &self.pages {
            out.push(IoSlice::new(page.as_slice()));
        }
    }

    pub fn copy_to_vec(&self) -> Vec<u8> {
        let mut buf = Vec::with_capacity(self.total_len);
        for page in &self.pages {
            buf.extend_from_slice(page.as_slice());
        }
        buf
    }
}

pub struct ContiguousRegion {
    arena: Arc<MemoryArena>,
    start_page: u32,
    num_pages: u32,
    owner: OwnerId,
    generation: u32,
}

impl std::fmt::Debug for ContiguousRegion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContiguousRegion")
            .field("start_page", &self.start_page)
            .field("num_pages", &self.num_pages)
            .field("owner", &self.owner)
            .field("generation", &self.generation)
            .finish()
    }
}

// SAFETY: `ContiguousRegion` uniquely owns `[start_page .. start_page + num_pages]` in `arena`.
unsafe impl Send for ContiguousRegion {}
// SAFETY: Shared references expose immutable bytes only; mutation requires `&mut self`.
unsafe impl Sync for ContiguousRegion {}

impl ContiguousRegion {
    #[inline(always)]
    pub(super) fn new(
        arena: Arc<MemoryArena>,
        start_page: u32,
        num_pages: u32,
        owner: OwnerId,
        generation: u32,
    ) -> Self {
        Self {
            arena,
            start_page,
            num_pages,
            owner,
            generation,
        }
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
        self.owner
    }

    #[inline(always)]
    pub fn as_ptr(&self) -> *const u8 {
        self.arena.page_ptr(self.start_page)
    }

    #[inline(always)]
    pub fn as_mut_ptr(&mut self) -> *mut u8 {
        self.arena.page_ptr(self.start_page)
    }

    #[inline(always)]
    pub fn as_slice(&self) -> &[u8] {
        // SAFETY: `ContiguousRegion` owns `len_bytes()` committed contiguous bytes from `start_page`.
        unsafe { std::slice::from_raw_parts(self.as_ptr(), self.len_bytes()) }
    }

    #[inline(always)]
    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        // SAFETY: `&mut self` has exclusive access to `len_bytes()` committed bytes from `start_page`.
        unsafe { std::slice::from_raw_parts_mut(self.as_mut_ptr(), self.len_bytes()) }
    }
}

impl Drop for ContiguousRegion {
    fn drop(&mut self) {
        self.arena
            .release_contiguous(self.start_page, self.num_pages, self.owner, self.generation);
    }
}

pub struct LocalPageCache {
    arena: Arc<MemoryArena>,
    owner: OwnerId,
    batch_size: usize,
    max_cached: usize,
    cached: Vec<(u32, u32)>,
    _not_sync: PhantomData<Cell<()>>,
}

impl LocalPageCache {
    pub fn new(
        arena: Arc<MemoryArena>,
        owner: OwnerId,
        batch_size: usize,
        max_cached: usize,
    ) -> Self {
        let batch = batch_size.max(1);
        let cap = max_cached.max(batch * 2);
        Self {
            arena,
            owner,
            batch_size: batch,
            max_cached: cap,
            cached: Vec::with_capacity(cap),
            _not_sync: PhantomData,
        }
    }

    #[inline(always)]
    pub fn cached_len(&self) -> usize {
        self.cached.len()
    }

    #[inline]
    pub fn alloc(&mut self) -> Option<LocalPage> {
        if self.cached.is_empty() {
            self.arena
                .alloc_raw_pages(self.owner, FLAG_LOCAL, self.batch_size, &mut self.cached);
        }
        let (page_idx, generation) = self.cached.pop()?;
        Some(LocalPage::new(
            Arc::clone(&self.arena),
            page_idx,
            self.owner,
            generation,
        ))
    }

    #[inline]
    pub fn free(&mut self, page: LocalPage) {
        debug_assert_eq!(page.owner, self.owner);
        let pair = page.into_raw_parts();
        self.cached.push(pair);
        if self.cached.len() >= self.max_cached {
            let drain_start = self.cached.len() - self.batch_size;
            self.arena
                .release_local_pages_batch(self.owner, &self.cached[drain_start..]);
            self.cached.truncate(drain_start);
        }
    }
}

impl Drop for LocalPageCache {
    fn drop(&mut self) {
        if !self.cached.is_empty() {
            self.arena
                .release_local_pages_batch(self.owner, &self.cached);
            self.cached.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::arena::ArenaConfig;

    #[test]
    fn page_chain_scatter_gather() {
        let arena = MemoryArena::new(ArenaConfig {
            max_bytes: 2 * 1024 * 1024,
            num_lanes: 1,
            ready_low_watermark_pages: 8,
            commit_stride_pages: 8,
        });
        let owner = arena.register_owner("http_cache");

        let payload: Vec<u8> = (0..(PAGE_SIZE * 2 + 137))
            .map(|i| (i % 251) as u8)
            .collect();
        let chain = PageChain::from_slice(&arena, owner, &payload).unwrap();
        assert_eq!(chain.page_count(), 3);
        assert_eq!(chain.len(), payload.len());

        let mut slices = Vec::new();
        chain.fill_io_slices(&mut slices);
        assert_eq!(slices.len(), 3);
        assert_eq!(chain.copy_to_vec(), payload);
    }

    #[test]
    fn local_page_cache() {
        let arena = MemoryArena::new(ArenaConfig {
            max_bytes: 2 * 1024 * 1024,
            num_lanes: 1,
            ready_low_watermark_pages: 16,
            commit_stride_pages: 16,
        });
        let owner = arena.register_owner("io_burst");

        let mut pcp = LocalPageCache::new(Arc::clone(&arena), owner, 4, 8);
        let p1 = pcp.alloc().unwrap();
        assert_eq!(pcp.cached_len(), 3);
        assert_eq!(arena.owner_pages(owner), 4);

        pcp.free(p1);
        assert_eq!(pcp.cached_len(), 4);

        drop(pcp);
        assert_eq!(arena.owner_pages(owner), 0);
    }
}
