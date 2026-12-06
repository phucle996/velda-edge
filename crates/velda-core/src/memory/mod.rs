pub mod arena;
pub mod header;
pub mod ops;
pub mod page;

pub use arena::{
    ArenaConfig, ArenaStats, GIGANTIC_PAGE_SIZE, HUGE_PAGE_SIZE, LaneEpochs, MAX_OWNER_ID,
    MemoryArena, OWNER_FREE, OWNER_READY, OwnerId, PAGE_SIZE, PAGES_PER_HUGE_PAGE, PageMeta,
    ReadEpochGuard, ShrinkerFn, alloc_contiguous_or_dedicated, global_memory_arena,
    init_global_memory_arena, register_global_owner,
};
pub use ops::{
    ArenaBackingKind, copy_non_temporal, prefetch_l2_range, prefetch_l3_range, prefetch_nta_range,
    zero_non_temporal,
};
pub use page::{ContiguousRegion, LocalPage, LocalPageCache, PageChain, SealedPage, SharedPage};
