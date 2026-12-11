use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::super::page::ArenaRegion;
use super::*;

#[test]
fn acquire_local_single_and_owner_isolation() {
    let arena = MemoryArena::new(ArenaConfig {
        max_bytes: 4 * 1024 * 1024,
        num_lanes: 2,
        ready_low_watermark_pages: 16,
        commit_stride_pages: 16,
    });
    let io_owner = arena.register_owner("io_burst");
    let wrong_owner = arena.register_owner("other");
    assert_ne!(io_owner, wrong_owner);
    assert_eq!(arena.owner_label(io_owner), Some("io_burst"));

    let (reaped, committed) = arena.maintain_ready_reserve();
    assert_eq!(reaped, 0);
    assert!(committed >= 16);
    assert_eq!(arena.owner_pages(OWNER_READY), committed as u32);

    let mut p = arena.acquire(io_owner, 1, FLAG_LOCAL).unwrap();
    p[..4].copy_from_slice(b"veld");
    assert_eq!(&p[..4], b"veld");
    assert_eq!(arena.owner_pages(io_owner), 1);

    assert!(!arena.release_region(p.start_page(), 1, wrong_owner, p.generation()));
    assert_eq!(arena.owner_pages(io_owner), 1);

    drop(p);
    assert_eq!(arena.owner_pages(io_owner), 0);
    assert_eq!(arena.owner_pages(OWNER_READY), committed as u32);
}

#[test]
fn qsbr_epoch_reclaim_single_and_multi() {
    let arena = MemoryArena::new(ArenaConfig {
        max_bytes: 2 * 1024 * 1024,
        num_lanes: 2,
        ready_low_watermark_pages: 4,
        commit_stride_pages: 4,
    });
    let owner = arena.register_owner("http_cache");

    let mut single = arena.acquire(owner, 1, FLAG_SHARED).unwrap();
    single[..11].copy_from_slice(b"hello-cache");
    single.set_len(11);
    assert_eq!(single.as_slice(), b"hello-cache");

    let multi = arena.acquire(owner, 4, FLAG_SHARED).unwrap();
    assert_eq!(arena.owner_pages(owner), 5);

    let guard = arena.enter_read_epoch(0);
    drop(single);
    drop(multi);
    assert_eq!(arena.stats().draining_pages, 5);
    assert_eq!(arena.reap_draining(), 0);

    drop(guard);
    assert_eq!(arena.reap_draining(), 5);
    assert_eq!(arena.stats().draining_pages, 0);
    assert_eq!(arena.stats().top_free_pages, 4);
    assert_eq!(arena.owner_pages(owner), 0);
}

#[test]
fn owner_reclaim() {
    let arena = MemoryArena::new(ArenaConfig {
        max_bytes: HUGE_PAGE_SIZE,
        num_lanes: 1,
        ready_low_watermark_pages: 0,
        commit_stride_pages: PAGES_PER_HUGE_PAGE,
    });
    let cache_owner = arena.register_owner("http_cache");
    let other_owner = arena.register_owner("io_burst");

    let cache_held: Arc<Mutex<Vec<ArenaRegion>>> = Arc::new(Mutex::new(Vec::new()));
    for _ in 0..PAGES_PER_HUGE_PAGE {
        cache_held
            .lock()
            .unwrap()
            .push(arena.acquire(cache_owner, 1, FLAG_LOCAL).unwrap());
    }

    let shrink_calls = Arc::new(AtomicUsize::new(0));
    let held_ref = Arc::clone(&cache_held);
    let calls_ref = Arc::clone(&shrink_calls);
    arena.register_shrinker(
        cache_owner,
        Arc::new(move |need| {
            calls_ref.fetch_add(1, Ordering::Relaxed);
            let mut g = held_ref.lock().unwrap();
            let mut freed = 0;
            while freed < need {
                if g.pop().is_some() {
                    freed += 1;
                } else {
                    break;
                }
            }
            freed
        }),
    );

    assert!(arena.acquire(other_owner, 1, FLAG_LOCAL).is_none());
    assert_eq!(shrink_calls.load(Ordering::Relaxed), 0);

    let same_owner = arena.acquire(cache_owner, 1, FLAG_LOCAL);
    assert!(same_owner.is_some());
    assert_eq!(shrink_calls.load(Ordering::Relaxed), 1);
    assert_eq!(arena.owner_pages(cache_owner), PAGES_PER_HUGE_PAGE as u32);
}

#[test]
fn top_down_contiguous_coalesce() {
    let arena = MemoryArena::new(ArenaConfig {
        max_bytes: 2 * 1024 * 1024,
        num_lanes: 1,
        ready_low_watermark_pages: 0,
        commit_stride_pages: 16,
    });
    let owner = arena.register_owner("plugin_arena");

    let mut r1 = arena.acquire(owner, 8, FLAG_LOCAL).unwrap();
    let r2 = arena.acquire(owner, 8, FLAG_LOCAL).unwrap();
    r1[0] = 0xAA;
    assert_eq!(r1.len_bytes(), 8 * PAGE_SIZE);
    assert_eq!(arena.owner_pages(owner), 16);

    drop(r1);
    drop(r2);
    assert_eq!(arena.owner_pages(owner), 0);
    assert_eq!(arena.stats().top_free_pages, 16);

    let r3 = arena.acquire(owner, 16, FLAG_LOCAL).unwrap();
    assert_eq!(r3.num_pages(), 16);
    assert_eq!(arena.stats().top_free_pages, 0);
}

#[test]
fn batch_shrink_and_recommit() {
    let arena = MemoryArena::new(ArenaConfig {
        max_bytes: 4 * 1024 * 1024,
        num_lanes: 1,
        ready_low_watermark_pages: 16,
        commit_stride_pages: 16,
    });
    let owner = arena.register_owner("spike_io");

    let mut single_spike: Vec<_> = (0..160)
        .map(|_| arena.acquire(owner, 1, FLAG_LOCAL).unwrap())
        .collect();
    let live_in_block0 = single_spike.remove(0);
    let top_spike: Vec<_> = (0..10)
        .map(|_| arena.acquire(owner, 16, FLAG_LOCAL).unwrap())
        .collect();
    let top_pinned = arena.acquire(owner, 8, FLAG_LOCAL).unwrap();
    drop(single_spike);
    drop(top_spike);

    let before = arena.stats();
    assert!(before.low_committed_pages >= 160);
    assert!(before.high_committed_pages >= 168);

    arena.maintain_ready_reserve_at(100);
    assert_eq!(
        arena.stats().low_committed_pages,
        before.low_committed_pages
    );

    let blip = arena.acquire(owner, 1, FLAG_LOCAL).unwrap();
    drop(blip);
    arena.maintain_ready_reserve_at(129);
    assert_eq!(
        arena.stats().low_committed_pages,
        before.low_committed_pages
    );
    assert_eq!(
        arena.stats().high_committed_pages,
        before.high_committed_pages
    );

    arena.maintain_ready_reserve_at(130);

    let after = arena.stats();
    assert!(after.low_committed_pages < before.low_committed_pages);
    assert!(after.low_committed_pages >= 16);
    assert_eq!(after.high_committed_pages, 8);
    assert_eq!(after.top_free_pages, 0);

    drop(live_in_block0);
    drop(top_pinned);
    arena.maintain_ready_reserve_at(165);

    let mut recommitted_low = arena.acquire(owner, 1, FLAG_LOCAL).unwrap();
    recommitted_low[0] = 0x5A;
    assert_eq!(recommitted_low[0], 0x5A);

    let mut recommitted_high = arena.acquire(owner, 64, FLAG_LOCAL).unwrap();
    recommitted_high[PAGE_SIZE] = 0x7E;
    assert_eq!(recommitted_high[PAGE_SIZE], 0x7E);
}

#[test]
fn demand_zero_lifecycle() {
    let arena = MemoryArena::new(ArenaConfig {
        max_bytes: 2 * 1024 * 1024,
        num_lanes: 1,
        ready_low_watermark_pages: 0,
        commit_stride_pages: 16,
    });
    let io_owner = arena.register_owner("io");
    let ctr_owner = arena.register_owner("container");

    assert!(
        arena
            .acquire(ctr_owner, 16, FLAG_SHARED | FLAG_DEMAND_ZERO)
            .is_none()
    );

    let mut reg = arena
        .acquire(ctr_owner, 256, FLAG_LOCAL | FLAG_DEMAND_ZERO)
        .unwrap();

    #[cfg(target_os = "linux")]
    {
        let mut vec = vec![0u8; 256];
        // SAFETY: `reg` owns 256 contiguous pages (`256 * PAGE_SIZE` bytes).
        let rc = unsafe {
            libc::mincore(
                reg.as_mut_ptr() as *mut libc::c_void,
                256 * PAGE_SIZE,
                vec.as_mut_ptr(),
            )
        };
        assert_eq!(rc, 0);
        assert_eq!(vec.iter().filter(|&&b| (b & 1) != 0).count(), 0);

        reg[PAGE_SIZE * 5] = 0xAB;
        // SAFETY: `reg` owns 256 contiguous pages.
        let rc = unsafe {
            libc::mincore(
                reg.as_mut_ptr() as *mut libc::c_void,
                256 * PAGE_SIZE,
                vec.as_mut_ptr(),
            )
        };
        assert_eq!(rc, 0);
        assert_eq!(vec.iter().filter(|&&b| (b & 1) != 0).count(), 1);
        assert_eq!(reg[PAGE_SIZE * 5], 0xAB);
        assert_eq!(reg[PAGE_SIZE * 6], 0);
    }

    drop(reg);
    let st = arena.stats();
    assert_eq!(st.high_committed_pages, 0);
    assert_eq!(st.top_free_pages, 0);
    assert_eq!(arena.owner_pages(ctr_owner), 0);

    let mut dirty = arena.acquire(io_owner, 512, FLAG_LOCAL).unwrap();
    dirty.as_mut_slice().fill(0xFE);
    drop(dirty);
    assert_eq!(arena.stats().top_free_pages, 512);

    let clean = arena
        .acquire(ctr_owner, 512, FLAG_LOCAL | FLAG_DEMAND_ZERO)
        .unwrap();
    assert_eq!(clean[0], 0);
    assert_eq!(clean[PAGE_SIZE * 255], 0);
    assert_eq!(clean[PAGE_SIZE * 511], 0);
}
