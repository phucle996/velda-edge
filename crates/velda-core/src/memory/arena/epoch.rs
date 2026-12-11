use std::sync::atomic::{AtomicU64, Ordering};

const EPOCH_INACTIVE: u64 = u64::MAX;

#[repr(align(64))]
struct CachePaddedEpoch(AtomicU64);

pub struct LaneEpochs {
    global: CachePaddedEpoch,
    lanes: Box<[CachePaddedEpoch]>,
}

impl LaneEpochs {
    pub fn new(num_lanes: usize) -> Self {
        let count = num_lanes.max(1);
        let lanes = (0..count)
            .map(|_| CachePaddedEpoch(AtomicU64::new(EPOCH_INACTIVE)))
            .collect::<Vec<_>>()
            .into_boxed_slice();
        Self {
            global: CachePaddedEpoch(AtomicU64::new(1)),
            lanes,
        }
    }

    #[inline(always)]
    pub fn enter(&self, lane: usize) -> ReadEpochGuard<'_> {
        let idx = lane % self.lanes.len();
        let epoch = self.global.0.load(Ordering::Acquire);
        self.lanes[idx].0.store(epoch, Ordering::Release);
        ReadEpochGuard { epochs: self, idx }
    }

    #[inline(always)]
    pub fn advance(&self) -> u64 {
        self.global.0.fetch_add(1, Ordering::AcqRel) + 1
    }

    #[inline]
    pub fn min_active_epoch(&self) -> u64 {
        let mut min_epoch = EPOCH_INACTIVE;
        for lane in &self.lanes {
            let e = lane.0.load(Ordering::Acquire);
            if e < min_epoch {
                min_epoch = e;
            }
        }
        min_epoch
    }
}

pub struct ReadEpochGuard<'a> {
    epochs: &'a LaneEpochs,
    idx: usize,
}

impl Drop for ReadEpochGuard<'_> {
    #[inline(always)]
    fn drop(&mut self) {
        self.epochs.lanes[self.idx]
            .0
            .store(EPOCH_INACTIVE, Ordering::Release);
    }
}
