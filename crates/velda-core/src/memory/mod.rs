pub mod arena;
pub mod header;
pub mod ops;
pub mod page;

pub use arena::{
    ArenaConfig, ArenaStats, FLAG_DEMAND_ZERO, FLAG_LOCAL, FLAG_SHARED, GIGANTIC_PAGE_SIZE,
    HUGE_PAGE_SIZE, LaneEpochs, MAX_ARENA_BYTES, MAX_OWNER_ID, MemoryArena, OWNER_FREE,
    OWNER_READY, OwnerId, PAGE_SIZE, PAGES_PER_HUGE_PAGE, PageMeta, ReadEpochGuard, ShrinkerFn,
    acquire_or_dedicated, global_memory_arena, init_global_memory_arena, register_global_owner,
};
pub use ops::{
    ArenaBackingKind, copy_non_temporal, prefetch_l2_range, prefetch_l3_range, prefetch_nta_range,
    zero_non_temporal,
};
pub use page::ArenaRegion;
