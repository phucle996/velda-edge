use bytes::Bytes;

// SAFETY: `src..src+len` and `dst..dst+len` must be valid, non-overlapping ranges on x86_64.
#[cfg(all(target_arch = "x86_64", not(target_feature = "avx2")))]
unsafe fn stream_payload_sse2_dispatched(dst: *mut u8, src: *const u8, len: usize) {
    if len >= 32 {
        // SAFETY: Preconditions forwarded from caller; SSE2 is baseline on x86_64.
        unsafe {
            stream_payload_sse2(dst, src, len);
        }
    } else {
        // SAFETY: Preconditions forwarded from caller.
        unsafe {
            std::ptr::copy_nonoverlapping(src, dst, len);
        }
    }
}

// SAFETY: `src..src+len` and `dst..dst+len` must be valid, non-overlapping ranges on x86_64 with `avx2`.
#[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
unsafe fn stream_payload_avx2_dispatched(dst: *mut u8, src: *const u8, len: usize) {
    if len >= 64 {
        // SAFETY: Preconditions forwarded from caller; `avx2` is enabled by cfg gate.
        unsafe {
            stream_payload_avx2(dst, src, len);
        }
    } else if len >= 32 {
        // SAFETY: Preconditions forwarded from caller; SSE2 is baseline on x86_64.
        unsafe {
            stream_payload_sse2(dst, src, len);
        }
    } else {
        // SAFETY: Preconditions forwarded from caller.
        unsafe {
            std::ptr::copy_nonoverlapping(src, dst, len);
        }
    }
}

/// # Safety
/// `src..src+len` must be valid for reads, `dst..dst+len` valid for writes, and non-overlapping.
#[inline(always)]
pub unsafe fn stream_payload_to_dram(dst: *mut u8, src: *const u8, len: usize) {
    #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
    {
        // SAFETY: Preconditions forwarded from caller; `avx2` is enabled by cfg gate.
        unsafe {
            stream_payload_avx2_dispatched(dst, src, len);
        }
    }
    #[cfg(all(target_arch = "x86_64", not(target_feature = "avx2")))]
    {
        // SAFETY: Preconditions forwarded from caller; SSE2 is baseline on x86_64.
        unsafe {
            stream_payload_sse2_dispatched(dst, src, len);
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        // SAFETY: Preconditions forwarded from caller.
        unsafe {
            std::ptr::copy_nonoverlapping(src, dst, len);
        }
    }
}

// SAFETY: `src..src+len` and `dst..dst+len` must be valid, non-overlapping ranges; `avx2` must be enabled.
#[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
#[target_feature(enable = "avx2")]
unsafe fn stream_payload_avx2(dst: *mut u8, src: *const u8, len: usize) {
    use core::arch::x86_64::*;

    // SAFETY: `head` aligns `dst + head` to 32 bytes; every 32-byte store stays within `len`,
    // followed by `_mm_sfence` to order non-temporal stores before tail copy returns.
    unsafe {
        let dst_addr = dst as usize;
        let head = (32 - (dst_addr & 31)) & 31;
        if head > 0 && head <= len {
            std::ptr::copy_nonoverlapping(src, dst, head);
        }

        let mut offset = head;
        while offset + 32 <= len {
            let v = _mm256_loadu_si256(src.add(offset) as *const __m256i);
            _mm256_stream_si256(dst.add(offset) as *mut __m256i, v);
            offset += 32;
        }

        _mm_sfence();

        if offset < len {
            std::ptr::copy_nonoverlapping(src.add(offset), dst.add(offset), len - offset);
        }
    }
}

// SAFETY: `src..src+len` and `dst..dst+len` must be valid, non-overlapping ranges on x86_64.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse2")]
unsafe fn stream_payload_sse2(dst: *mut u8, src: *const u8, len: usize) {
    use core::arch::x86_64::*;

    // SAFETY: `head` aligns `dst + head` to 16 bytes; every 16-byte store stays within `len`,
    // followed by `_mm_sfence` to order non-temporal stores before tail copy returns.
    unsafe {
        let dst_addr = dst as usize;
        let head = (16 - (dst_addr & 15)) & 15;
        if head > 0 && head <= len {
            std::ptr::copy_nonoverlapping(src, dst, head);
        }

        let mut offset = head;
        while offset + 16 <= len {
            let v = _mm_loadu_si128(src.add(offset) as *const __m128i);
            _mm_stream_si128(dst.add(offset) as *mut __m128i, v);
            offset += 16;
        }

        _mm_sfence();

        if offset < len {
            std::ptr::copy_nonoverlapping(src.add(offset), dst.add(offset), len - offset);
        }
    }
}

pub fn create_dram_confined_bytes(src: &[u8]) -> Bytes {
    if src.len() < 256 {
        return Bytes::copy_from_slice(src);
    }
    let mut vec = vec![0u8; src.len()];
    // SAFETY: `vec` is freshly allocated with length `src.len()`, disjoint from `src`.
    unsafe {
        stream_payload_to_dram(vec.as_mut_ptr(), src.as_ptr(), src.len());
    }
    Bytes::from(vec)
}
