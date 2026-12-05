use velda_core::UNASSIGNED_UPSTREAM_ID;

pub const TARGET_UNASSIGNED: u16 = UNASSIGNED_UPSTREAM_ID;

pub const TARGETS_CANCELLED: u32 = u32::MAX;

#[inline(always)]
pub const fn target_init(primary_id: u16) -> u32 {
    ((TARGET_UNASSIGNED as u32) << 16) | (primary_id as u32)
}

#[inline(always)]
pub const fn target_pair(primary_id: u16, mirror_id: u16) -> u32 {
    ((mirror_id as u32) << 16) | (primary_id as u32)
}

#[inline(always)]
pub const fn target_primary(targets: u32) -> Option<u16> {
    let id = (targets & 0xFFFF) as u16;
    if id == TARGET_UNASSIGNED {
        None
    } else {
        Some(id)
    }
}

#[inline(always)]
pub const fn target_mirror(targets: u32) -> Option<u16> {
    let id = (targets >> 16) as u16;
    if id == TARGET_UNASSIGNED {
        None
    } else {
        Some(id)
    }
}

#[inline(always)]
pub fn target_set_primary(targets: &mut u32, primary_id: u16) {
    *targets = (*targets & 0xFFFF_0000) | (primary_id as u32);
}

#[inline(always)]
pub fn target_set_mirror(targets: &mut u32, mirror_id: u16) {
    *targets = (*targets & 0x0000_FFFF) | ((mirror_id as u32) << 16);
}

#[inline(always)]
pub fn target_cancel_all(targets: &mut u32) {
    *targets = TARGETS_CANCELLED;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_packed_u32_targets_preserve_independent_halves() {
        let mut t = target_init(0);
        assert_eq!(target_primary(t), Some(0));
        assert_eq!(target_mirror(t), None);

        target_set_mirror(&mut t, 7);
        assert_eq!(target_primary(t), Some(0));
        assert_eq!(target_mirror(t), Some(7));

        target_set_primary(&mut t, 2);
        assert_eq!(target_primary(t), Some(2));
        assert_eq!(target_mirror(t), Some(7));

        target_cancel_all(&mut t);
        assert_eq!(t, TARGETS_CANCELLED);
        assert_eq!(target_primary(t), None);
        assert_eq!(target_mirror(t), None);
    }
}
