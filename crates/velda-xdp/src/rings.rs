use std::sync::atomic::{Ordering, fence};

use crate::error::{Result, XdpError};
use crate::ffi::{XDP_RING_NEED_WAKEUP, xdp_desc, xdp_mmap_offsets};

#[inline]
unsafe fn write_ring_wrapped<T: Copy>(ring: *mut T, size: usize, start: usize, src: &[T]) {
    let first = (size - start).min(src.len());
    let second = src.len() - first;
    // SAFETY: Caller guarantees `ring` points to `size` writable slots and `start < size`.
    unsafe {
        let dst = ring.add(start);
        for (i, &item) in src[..first].iter().enumerate() {
            std::ptr::write_volatile(dst.add(i), item);
        }
        for (i, &item) in src[first..first + second].iter().enumerate() {
            std::ptr::write_volatile(ring.add(i), item);
        }
    }
}

#[inline]
unsafe fn read_ring_wrapped<T: Copy>(ring: *const T, size: usize, start: usize, dst: &mut [T]) {
    let first = (size - start).min(dst.len());
    let second = dst.len() - first;
    // SAFETY: Caller guarantees `ring` points to `size` readable slots and `start < size`.
    unsafe {
        let src = ring.add(start);
        for (i, slot) in dst[..first].iter_mut().enumerate() {
            *slot = std::ptr::read_volatile(src.add(i));
        }
        for (i, slot) in dst[first..first + second].iter_mut().enumerate() {
            *slot = std::ptr::read_volatile(ring.add(i));
        }
    }
}

pub struct FillRing {
    producer: *mut u32,
    consumer: *const u32,
    ring: *mut u64,
    flags: *const u32,
    size: u32,
    mask: u32,
    cached_prod: u32,
    cached_cons: u32,
}

// SAFETY: SPSC mmap ring pointers are pinned for the socket lifetime and mutated only via `&mut self`.
unsafe impl Send for FillRing {}
// SAFETY: `&self` only reads volatile `flags`; all mutations require `&mut self`.
unsafe impl Sync for FillRing {}

impl FillRing {
    /// # Safety
    /// All pointers must remain valid for the socket lifetime, `size` must be a power of two, and `ring` must cover `size` entries.
    pub unsafe fn from_raw(
        producer: *mut u32,
        consumer: *const u32,
        ring: *mut u64,
        flags: *const u32,
        size: u32,
    ) -> Self {
        let mask = size.saturating_sub(1);
        // SAFETY: Precondition guarantees `producer` and `consumer` are valid aligned pointers.
        let cached_prod = unsafe { *producer };
        let cached_cons = unsafe { *consumer };
        Self {
            producer,
            consumer,
            ring,
            flags,
            size,
            mask,
            cached_prod,
            cached_cons,
        }
    }

    #[inline]
    pub fn available(&mut self) -> u32 {
        let entries = self.cached_prod.wrapping_sub(self.cached_cons);
        let free = self.size.saturating_sub(entries);
        if free != 0 {
            return free;
        }
        // SAFETY: `consumer` is a valid kernel-updated mmap index pointer.
        self.cached_cons = unsafe { std::ptr::read_volatile(self.consumer) };
        let entries = self.cached_prod.wrapping_sub(self.cached_cons);
        self.size.saturating_sub(entries)
    }

    pub fn enqueue_batch(&mut self, addrs: &[u64]) -> usize {
        let count = (addrs.len() as u32).min(self.available()) as usize;
        if count == 0 {
            return 0;
        }

        let start = (self.cached_prod & self.mask) as usize;
        // SAFETY: `ring` holds `self.size` slots and `count <= self.size`.
        unsafe {
            write_ring_wrapped(self.ring, self.size as usize, start, &addrs[..count]);
        }

        // Release: ensure descriptor writes are visible before publishing producer index to kernel.
        fence(Ordering::Release);
        self.cached_prod = self.cached_prod.wrapping_add(count as u32);
        // SAFETY: `producer` is a valid user-owned mmap index pointer.
        unsafe {
            std::ptr::write_volatile(self.producer, self.cached_prod);
        }

        count
    }

    #[inline]
    pub fn needs_wakeup(&self) -> bool {
        if self.flags.is_null() {
            return false;
        }
        // SAFETY: `flags` is non-null and points to kernel-updated mmap ring flags.
        (unsafe { std::ptr::read_volatile(self.flags) } & XDP_RING_NEED_WAKEUP) != 0
    }
}

pub struct RxRing {
    producer: *const u32,
    consumer: *mut u32,
    ring: *const xdp_desc,
    flags: *const u32,
    size: u32,
    mask: u32,
    cached_prod: u32,
    cached_cons: u32,
}

// SAFETY: SPSC mmap ring pointers are pinned for the socket lifetime and mutated only via `&mut self`.
unsafe impl Send for RxRing {}
// SAFETY: `&self` only reads immutable size and volatile `flags`; all mutations require `&mut self`.
unsafe impl Sync for RxRing {}

impl RxRing {
    /// # Safety
    /// All pointers must remain valid for the socket lifetime, `size` must be a power of two, and `ring` must cover `size` descriptors.
    pub unsafe fn from_raw(
        producer: *const u32,
        consumer: *mut u32,
        ring: *const xdp_desc,
        flags: *const u32,
        size: u32,
    ) -> Self {
        let mask = size.saturating_sub(1);
        // SAFETY: Precondition guarantees `producer` and `consumer` are valid aligned pointers.
        let cached_prod = unsafe { *producer };
        let cached_cons = unsafe { *consumer };
        Self {
            producer,
            consumer,
            ring,
            flags,
            size,
            mask,
            cached_prod,
            cached_cons,
        }
    }

    #[inline]
    pub fn size(&self) -> u32 {
        self.size
    }

    #[inline]
    pub fn ready_count(&mut self) -> u32 {
        let entries = self.cached_prod.wrapping_sub(self.cached_cons);
        if entries != 0 {
            return entries;
        }
        // SAFETY: `producer` is a valid kernel-updated mmap index pointer.
        self.cached_prod = unsafe { std::ptr::read_volatile(self.producer) };
        self.cached_prod.wrapping_sub(self.cached_cons)
    }

    pub fn dequeue_batch(&mut self, out: &mut [xdp_desc]) -> usize {
        let ready = self.ready_count();
        let count = (out.len() as u32).min(ready) as usize;
        if count == 0 {
            return 0;
        }

        // Acquire: pair with kernel Release before reading descriptors published by producer index.
        fence(Ordering::Acquire);

        let start = (self.cached_cons & self.mask) as usize;
        // SAFETY: `ring` holds `self.size` slots and `count <= ready <= self.size`.
        unsafe {
            read_ring_wrapped(self.ring, self.size as usize, start, &mut out[..count]);
        }

        // Release: ensure descriptor reads complete before advancing consumer index for kernel.
        fence(Ordering::Release);
        self.cached_cons = self.cached_cons.wrapping_add(count as u32);
        // SAFETY: `consumer` is a valid user-owned mmap index pointer.
        unsafe {
            std::ptr::write_volatile(self.consumer, self.cached_cons);
        }

        count
    }

    #[inline]
    pub fn needs_wakeup(&self) -> bool {
        if self.flags.is_null() {
            return false;
        }
        // SAFETY: `flags` is non-null and points to kernel-updated mmap ring flags.
        (unsafe { std::ptr::read_volatile(self.flags) } & XDP_RING_NEED_WAKEUP) != 0
    }
}

pub struct TxRing {
    producer: *mut u32,
    consumer: *const u32,
    ring: *mut xdp_desc,
    flags: *const u32,
    size: u32,
    mask: u32,
    cached_prod: u32,
    cached_cons: u32,
}

// SAFETY: SPSC mmap ring pointers are pinned for the socket lifetime and mutated only via `&mut self`.
unsafe impl Send for TxRing {}
// SAFETY: `&self` only reads volatile `flags`; all mutations require `&mut self`.
unsafe impl Sync for TxRing {}

impl TxRing {
    /// # Safety
    /// All pointers must remain valid for the socket lifetime, `size` must be a power of two, and `ring` must cover `size` descriptors.
    pub unsafe fn from_raw(
        producer: *mut u32,
        consumer: *const u32,
        ring: *mut xdp_desc,
        flags: *const u32,
        size: u32,
    ) -> Self {
        let mask = size.saturating_sub(1);
        // SAFETY: Precondition guarantees `producer` and `consumer` are valid aligned pointers.
        let cached_prod = unsafe { *producer };
        let cached_cons = unsafe { *consumer };
        Self {
            producer,
            consumer,
            ring,
            flags,
            size,
            mask,
            cached_prod,
            cached_cons,
        }
    }

    #[inline]
    pub fn available(&mut self) -> u32 {
        let entries = self.cached_prod.wrapping_sub(self.cached_cons);
        let free = self.size.saturating_sub(entries);
        if free != 0 {
            return free;
        }
        // SAFETY: `consumer` is a valid kernel-updated mmap index pointer.
        self.cached_cons = unsafe { std::ptr::read_volatile(self.consumer) };
        let entries = self.cached_prod.wrapping_sub(self.cached_cons);
        self.size.saturating_sub(entries)
    }

    pub fn enqueue_batch(&mut self, descs: &[xdp_desc]) -> usize {
        let count = (descs.len() as u32).min(self.available()) as usize;
        if count == 0 {
            return 0;
        }

        let start = (self.cached_prod & self.mask) as usize;
        // SAFETY: `ring` holds `self.size` slots and `count <= self.size`.
        unsafe {
            write_ring_wrapped(self.ring, self.size as usize, start, &descs[..count]);
        }

        // Release: ensure TX descriptor writes are visible before publishing producer index to kernel.
        fence(Ordering::Release);
        self.cached_prod = self.cached_prod.wrapping_add(count as u32);
        // SAFETY: `producer` is a valid user-owned mmap index pointer.
        unsafe {
            std::ptr::write_volatile(self.producer, self.cached_prod);
        }

        count
    }

    #[inline]
    pub fn needs_wakeup(&self) -> bool {
        if self.flags.is_null() {
            return false;
        }
        // SAFETY: `flags` is non-null and points to kernel-updated mmap ring flags.
        (unsafe { std::ptr::read_volatile(self.flags) } & XDP_RING_NEED_WAKEUP) != 0
    }
}

pub struct CompletionRing {
    producer: *const u32,
    consumer: *mut u32,
    ring: *const u64,
    flags: *const u32,
    size: u32,
    mask: u32,
    cached_prod: u32,
    cached_cons: u32,
}

// SAFETY: SPSC mmap ring pointers are pinned for the socket lifetime and mutated only via `&mut self`.
unsafe impl Send for CompletionRing {}
// SAFETY: `&self` only reads immutable size and volatile `flags`; all mutations require `&mut self`.
unsafe impl Sync for CompletionRing {}

impl CompletionRing {
    /// # Safety
    /// All pointers must remain valid for the socket lifetime, `size` must be a power of two, and `ring` must cover `size` entries.
    pub unsafe fn from_raw(
        producer: *const u32,
        consumer: *mut u32,
        ring: *const u64,
        flags: *const u32,
        size: u32,
    ) -> Self {
        let mask = size.saturating_sub(1);
        // SAFETY: Precondition guarantees `producer` and `consumer` are valid aligned pointers.
        let cached_prod = unsafe { *producer };
        let cached_cons = unsafe { *consumer };
        Self {
            producer,
            consumer,
            ring,
            flags,
            size,
            mask,
            cached_prod,
            cached_cons,
        }
    }

    #[inline]
    pub fn size(&self) -> u32 {
        self.size
    }

    #[inline]
    pub fn ready_count(&mut self) -> u32 {
        let entries = self.cached_prod.wrapping_sub(self.cached_cons);
        if entries != 0 {
            return entries;
        }
        // SAFETY: `producer` is a valid kernel-updated mmap index pointer.
        self.cached_prod = unsafe { std::ptr::read_volatile(self.producer) };
        self.cached_prod.wrapping_sub(self.cached_cons)
    }

    pub fn dequeue_batch(&mut self, out: &mut [u64]) -> usize {
        let ready = self.ready_count();
        let count = (out.len() as u32).min(ready) as usize;
        if count == 0 {
            return 0;
        }

        // Acquire: pair with kernel Release before reading completed UMEM addresses.
        fence(Ordering::Acquire);

        let start = (self.cached_cons & self.mask) as usize;
        // SAFETY: `ring` holds `self.size` slots and `count <= ready <= self.size`.
        unsafe {
            read_ring_wrapped(self.ring, self.size as usize, start, &mut out[..count]);
        }

        // Release: ensure reads complete before publishing consumer index to kernel.
        fence(Ordering::Release);
        self.cached_cons = self.cached_cons.wrapping_add(count as u32);
        // SAFETY: `consumer` is a valid user-owned mmap index pointer.
        unsafe {
            std::ptr::write_volatile(self.consumer, self.cached_cons);
        }

        count
    }

    #[inline]
    pub fn needs_wakeup(&self) -> bool {
        if self.flags.is_null() {
            return false;
        }
        // SAFETY: `flags` is non-null and points to kernel-updated mmap ring flags.
        (unsafe { std::ptr::read_volatile(self.flags) } & XDP_RING_NEED_WAKEUP) != 0
    }
}

pub struct XdpRings {
    pub fill: FillRing,
    pub rx: RxRing,
    pub tx: TxRing,
    pub comp: CompletionRing,
}

impl XdpRings {
    /// # Safety
    /// `rx_tx_map` and `umem_map` must be valid AF_XDP mmap regions covering all kernel-reported `offsets` and ring sizes.
    pub unsafe fn new(
        rx_tx_map: *mut u8,
        umem_map: *mut u8,
        offsets: &xdp_mmap_offsets,
        rx_size: u32,
        tx_size: u32,
        fill_size: u32,
        comp_size: u32,
    ) -> Result<Self> {
        if rx_tx_map.is_null() || umem_map.is_null() {
            return Err(XdpError::UmemAllocation(
                "Kernel returned null mmap pointers, AF_XDP socket initialization incomplete"
                    .to_string(),
            ));
        }

        // SAFETY: Caller guarantees `umem_map` and `rx_tx_map` cover all kernel-reported `offsets`.
        let fill = unsafe {
            FillRing::from_raw(
                umem_map.add(offsets.fr.producer as usize) as *mut u32,
                umem_map.add(offsets.fr.consumer as usize) as *const u32,
                umem_map.add(offsets.fr.desc as usize) as *mut u64,
                if offsets.fr.flags != 0 {
                    umem_map.add(offsets.fr.flags as usize) as *const u32
                } else {
                    std::ptr::null()
                },
                fill_size,
            )
        };

        // SAFETY: Caller guarantees `rx_tx_map` covers all `offsets.rx` fields.
        let rx = unsafe {
            RxRing::from_raw(
                rx_tx_map.add(offsets.rx.producer as usize) as *const u32,
                rx_tx_map.add(offsets.rx.consumer as usize) as *mut u32,
                rx_tx_map.add(offsets.rx.desc as usize) as *const xdp_desc,
                if offsets.rx.flags != 0 {
                    rx_tx_map.add(offsets.rx.flags as usize) as *const u32
                } else {
                    std::ptr::null()
                },
                rx_size,
            )
        };

        // SAFETY: Caller guarantees `rx_tx_map` covers all `offsets.tx` fields.
        let tx = unsafe {
            TxRing::from_raw(
                rx_tx_map.add(offsets.tx.producer as usize) as *mut u32,
                rx_tx_map.add(offsets.tx.consumer as usize) as *const u32,
                rx_tx_map.add(offsets.tx.desc as usize) as *mut xdp_desc,
                if offsets.tx.flags != 0 {
                    rx_tx_map.add(offsets.tx.flags as usize) as *const u32
                } else {
                    std::ptr::null()
                },
                tx_size,
            )
        };

        // SAFETY: Caller guarantees `umem_map` covers all `offsets.cr` fields.
        let comp = unsafe {
            CompletionRing::from_raw(
                umem_map.add(offsets.cr.producer as usize) as *const u32,
                umem_map.add(offsets.cr.consumer as usize) as *mut u32,
                umem_map.add(offsets.cr.desc as usize) as *const u64,
                if offsets.cr.flags != 0 {
                    umem_map.add(offsets.cr.flags as usize) as *const u32
                } else {
                    std::ptr::null()
                },
                comp_size,
            )
        };

        Ok(Self { fill, rx, tx, comp })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_and_rx_basic() {
        let size = 16u32;
        let mut producer = 0u32;
        let consumer = 0u32;
        let mut storage = vec![0u64; size as usize];

        // SAFETY: Stack locals outlive `fill` and `storage` has `size` elements.
        let mut fill = unsafe {
            FillRing::from_raw(
                &mut producer,
                &consumer,
                storage.as_mut_ptr(),
                std::ptr::null(),
                size,
            )
        };
        assert_eq!(fill.available(), 16);
        assert_eq!(fill.enqueue_batch(&[4096, 8192, 12288, 16384]), 4);
        assert_eq!(producer, 4);
        assert_eq!(fill.available(), 12);
        assert_eq!(&storage[..4], &[4096, 8192, 12288, 16384]);

        let rx_size = 8u32;
        let rx_prod = 3u32;
        let mut rx_cons = 0u32;
        let mut descs = [xdp_desc::default(); 8];
        descs[0] = xdp_desc {
            addr: 100,
            len: 64,
            options: 0,
        };
        descs[1] = xdp_desc {
            addr: 200,
            len: 128,
            options: 0,
        };
        descs[2] = xdp_desc {
            addr: 300,
            len: 256,
            options: 0,
        };

        // SAFETY: Stack locals outlive `rx` and `descs` has `rx_size` elements.
        let mut rx = unsafe {
            RxRing::from_raw(
                &rx_prod,
                &mut rx_cons,
                descs.as_ptr(),
                std::ptr::null(),
                rx_size,
            )
        };
        assert_eq!(rx.ready_count(), 3);

        let mut out = [xdp_desc::default(); 2];
        assert_eq!(rx.dequeue_batch(&mut out), 2);
        assert_eq!(rx_cons, 2);
        assert_eq!((out[0].addr, out[0].len), (100, 64));
        assert_eq!((out[1].addr, out[1].len), (200, 128));
        assert_eq!(rx.dequeue_batch(&mut out), 1);
        assert_eq!(rx_cons, 3);
        assert_eq!(out[0].addr, 300);
    }

    #[test]
    fn ring_wrap_around() {
        let size = 4u32;

        let mut fill_prod = 3u32;
        let fill_cons = 3u32;
        let mut fill_storage = [0u64; 4];
        // SAFETY: Stack locals outlive `fill`.
        let mut fill = unsafe {
            FillRing::from_raw(
                &mut fill_prod,
                &fill_cons,
                fill_storage.as_mut_ptr(),
                std::ptr::null(),
                size,
            )
        };
        assert_eq!(fill.enqueue_batch(&[1000, 2000, 3000]), 3);
        assert_eq!(fill_prod, 6);
        assert_eq!(
            (fill_storage[3], fill_storage[0], fill_storage[1]),
            (1000, 2000, 3000)
        );

        let rx_prod = 6u32;
        let mut rx_cons = 3u32;
        let mut rx_storage = [xdp_desc::default(); 4];
        rx_storage[3] = xdp_desc {
            addr: 10,
            len: 1,
            options: 0,
        };
        rx_storage[0] = xdp_desc {
            addr: 20,
            len: 2,
            options: 0,
        };
        rx_storage[1] = xdp_desc {
            addr: 30,
            len: 3,
            options: 0,
        };
        // SAFETY: Stack locals outlive `rx`.
        let mut rx = unsafe {
            RxRing::from_raw(
                &rx_prod,
                &mut rx_cons,
                rx_storage.as_ptr(),
                std::ptr::null(),
                size,
            )
        };
        let mut rx_out = [xdp_desc::default(); 3];
        assert_eq!(rx.dequeue_batch(&mut rx_out), 3);
        assert_eq!(rx_cons, 6);
        assert_eq!(
            (rx_out[0].addr, rx_out[1].addr, rx_out[2].addr),
            (10, 20, 30)
        );

        let mut tx_prod = 3u32;
        let tx_cons = 3u32;
        let mut tx_storage = [xdp_desc::default(); 4];
        // SAFETY: Stack locals outlive `tx`.
        let mut tx = unsafe {
            TxRing::from_raw(
                &mut tx_prod,
                &tx_cons,
                tx_storage.as_mut_ptr(),
                std::ptr::null(),
                size,
            )
        };
        let tx_descs = [
            xdp_desc {
                addr: 100,
                len: 10,
                options: 0,
            },
            xdp_desc {
                addr: 200,
                len: 20,
                options: 0,
            },
            xdp_desc {
                addr: 300,
                len: 30,
                options: 0,
            },
        ];
        assert_eq!(tx.enqueue_batch(&tx_descs), 3);
        assert_eq!(tx_prod, 6);
        assert_eq!(
            (tx_storage[3].addr, tx_storage[0].addr, tx_storage[1].addr),
            (100, 200, 300)
        );

        let comp_prod = 6u32;
        let mut comp_cons = 3u32;
        let mut comp_storage = [0u64; 4];
        comp_storage[3] = 555;
        comp_storage[0] = 666;
        comp_storage[1] = 777;
        // SAFETY: Stack locals outlive `comp`.
        let mut comp = unsafe {
            CompletionRing::from_raw(
                &comp_prod,
                &mut comp_cons,
                comp_storage.as_ptr(),
                std::ptr::null(),
                size,
            )
        };
        let mut comp_out = [0u64; 3];
        assert_eq!(comp.dequeue_batch(&mut comp_out), 3);
        assert_eq!(comp_cons, 6);
        assert_eq!(comp_out, [555, 666, 777]);
        assert!(!comp.needs_wakeup());
    }
}
