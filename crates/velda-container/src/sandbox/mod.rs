pub mod layout;
pub mod mmu;

pub use layout::{ArenaLayout, FIBER_STACK_BYTES, GUARD_PAGE_BYTES, MAX_FIBER_FRAME_BYTES};
pub use mmu::{GuardedArenaMap, GuardedCodeMap, GuardedFiberStack};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ContainerTrap;
    use crate::limits::ContainerLimits;

    #[cfg(target_os = "linux")]
    fn perms_for_addr(addr: usize) -> Option<String> {
        let maps = std::fs::read_to_string("/proc/self/maps").ok()?;
        for line in maps.lines() {
            let mut parts = line.split_whitespace();
            let range = parts.next()?;
            let perms = parts.next()?;
            let (lo_s, hi_s) = range.split_once('-')?;
            let lo = usize::from_str_radix(lo_s, 16).ok()?;
            let hi = usize::from_str_radix(hi_s, 16).ok()?;
            if addr >= lo && addr < hi {
                return Some(perms.to_string());
            }
        }
        None
    }

    #[test]
    fn sandbox_bounds_and_mmu() {
        let limits = ContainerLimits {
            max_memory_bytes: 131_072,
            max_log_bytes: 4096,
            ..ContainerLimits::default()
        };
        assert!(ArenaLayout::compute(1, 2, 70_000, &limits, 0, 0).is_err());

        let layout = ArenaLayout::compute(1, 2, 4096, &limits, 64, 32).unwrap();
        assert_eq!(layout.value_stack_off, layout.linear_len + GUARD_PAGE_BYTES);
        assert!(matches!(
            layout.check_read(layout.module_linear_len, 8, 0xFFFF_FFFC, 4, 0),
            Err(ContainerTrap::OutOfBoundsMemory {
                addr: 0x1_0000_0004,
                ..
            })
        ));
        assert!(matches!(
            layout.check_write(layout.module_linear_len, 0, 0, 4, 0),
            Err(ContainerTrap::ReadOnlyMemoryWrite { .. })
        ));
        assert!(matches!(
            layout.check_write(layout.module_linear_len, layout.env_buf_off as u32, 0, 4, 0),
            Err(ContainerTrap::OutOfBoundsMemory { .. })
        ));
        assert!(matches!(
            layout.check_read(
                layout.module_linear_len,
                layout.value_stack_off as u32,
                0,
                8,
                0
            ),
            Err(ContainerTrap::OutOfBoundsMemory { .. })
        ));

        let mut arena = GuardedArenaMap::allocate(layout).unwrap();
        arena.lock_readonly_regions().unwrap();
        let fiber = GuardedFiberStack::allocate().unwrap();
        let code = GuardedCodeMap::seal(&[0xC3]).unwrap();

        #[cfg(target_os = "linux")]
        {
            let base = arena.base_ptr() as usize;
            assert_eq!(
                perms_for_addr(base - GUARD_PAGE_BYTES).as_deref(),
                Some("---p")
            );
            assert_eq!(perms_for_addr(base).as_deref(), Some("r--p"));
            assert_eq!(perms_for_addr(base + 4096).as_deref(), Some("rw-p"));
            assert_eq!(
                perms_for_addr(base + layout.module_linear_len).as_deref(),
                Some("---p")
            );
            assert_eq!(
                perms_for_addr(base + layout.log_buf_off).as_deref(),
                Some("rw-p")
            );
            assert_eq!(
                perms_for_addr(base + layout.env_buf_off).as_deref(),
                Some("r--p")
            );
            assert_eq!(
                perms_for_addr(base + layout.middle_guard_off).as_deref(),
                Some("---p")
            );
            assert_eq!(
                perms_for_addr(base + layout.value_stack_off).as_deref(),
                Some("rw-p")
            );
            assert_eq!(
                perms_for_addr(base + layout.usable_bytes).as_deref(),
                Some("---p")
            );

            let ftop = fiber.top();
            assert_eq!(
                perms_for_addr(ftop - FIBER_STACK_BYTES - GUARD_PAGE_BYTES).as_deref(),
                Some("---p")
            );
            assert_eq!(perms_for_addr(ftop - 16).as_deref(), Some("rw-p"));
            assert_eq!(perms_for_addr(ftop).as_deref(), Some("---p"));

            let cptr = code.as_ptr() as usize;
            assert_eq!(
                perms_for_addr(cptr - GUARD_PAGE_BYTES).as_deref(),
                Some("---p")
            );
            assert_eq!(perms_for_addr(cptr).as_deref(), Some("r-xp"));
            assert_eq!(
                perms_for_addr(cptr + code.byte_len()).as_deref(),
                Some("---p")
            );
        }

        // Verify grow unlocks growth gap to rw-p and relock returns it to ---p.
        arena
            .unlock_growth_range(layout.module_linear_len, layout.max_linear_len)
            .unwrap();
        #[cfg(target_os = "linux")]
        assert_eq!(
            perms_for_addr(arena.base_ptr() as usize + layout.module_linear_len).as_deref(),
            Some("rw-p")
        );
        arena.relock_growth_gap(layout.max_linear_len);
        #[cfg(target_os = "linux")]
        assert_eq!(
            perms_for_addr(arena.base_ptr() as usize + layout.module_linear_len).as_deref(),
            Some("---p")
        );
    }
}
