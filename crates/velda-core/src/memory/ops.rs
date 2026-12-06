const NON_TEMPORAL_THRESHOLD: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArenaBackingKind {
    HugePages,
    ContiguousMmap,
    Heap,
}

#[inline(always)]
pub fn prefetch_l2_range(ptr: *const u8, len: usize) {
    if ptr.is_null() || len == 0 {
        return;
    }
    let limit = len.min(256);
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::{_MM_HINT_T1, _mm_prefetch};
        let mut i = 0;
        while i < limit {
            // SAFETY: Hardware prefetch is a non-faulting hint; `wrapping_add` avoids UB on pointer arithmetic.
            unsafe {
                _mm_prefetch(ptr.wrapping_add(i) as *const i8, _MM_HINT_T1);
            }
            i += 64;
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        let mut i = 0;
        while i < limit {
            // SAFETY: `prfm` is a non-faulting hardware prefetch hint.
            unsafe {
                std::arch::asm!(
                    "prfm pldl2keep, [{0}]",
                    in(reg) ptr.wrapping_add(i),
                    options(nostack, preserves_flags, readonly)
                );
            }
            i += 64;
        }
    }
}

#[inline(always)]
pub fn prefetch_l3_range(ptr: *const u8, len: usize) {
    if ptr.is_null() || len == 0 {
        return;
    }
    let limit = len.min(256);
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::{_MM_HINT_T2, _mm_prefetch};
        let mut i = 0;
        while i < limit {
            // SAFETY: Hardware prefetch is a non-faulting hint.
            unsafe {
                _mm_prefetch(ptr.wrapping_add(i) as *const i8, _MM_HINT_T2);
            }
            i += 64;
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        let mut i = 0;
        while i < limit {
            // SAFETY: `prfm` is a non-faulting hardware prefetch hint.
            unsafe {
                std::arch::asm!(
                    "prfm pldl3keep, [{0}]",
                    in(reg) ptr.wrapping_add(i),
                    options(nostack, preserves_flags, readonly)
                );
            }
            i += 64;
        }
    }
}

#[inline(always)]
pub fn prefetch_nta_range(ptr: *const u8, len: usize) {
    if ptr.is_null() || len == 0 {
        return;
    }
    let limit = len.min(256);
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::{_MM_HINT_NTA, _mm_prefetch};
        let mut i = 0;
        while i < limit {
            // SAFETY: Hardware prefetch is a non-faulting hint.
            unsafe {
                _mm_prefetch(ptr.wrapping_add(i) as *const i8, _MM_HINT_NTA);
            }
            i += 64;
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        let mut i = 0;
        while i < limit {
            // SAFETY: `prfm` is a non-faulting hardware prefetch hint.
            unsafe {
                std::arch::asm!(
                    "prfm pldl1strm, [{0}]",
                    in(reg) ptr.wrapping_add(i),
                    options(nostack, preserves_flags, readonly)
                );
            }
            i += 64;
        }
    }
}

#[inline]
pub fn copy_non_temporal(src: &[u8], dst: &mut [u8]) {
    let len = src.len().min(dst.len());
    if len < NON_TEMPORAL_THRESHOLD {
        dst[..len].copy_from_slice(&src[..len]);
        return;
    }
    #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
    {
        #[target_feature(enable = "avx2")]
        #[allow(clippy::cast_ptr_alignment)]
        unsafe fn stream_avx2(src: &[u8], dst: &mut [u8], len: usize) {
            use std::arch::x86_64::*;
            let dst_addr = dst.as_mut_ptr() as usize;
            let lead = (32usize.wrapping_sub(dst_addr & 31)) & 31;
            if lead > 0 {
                dst[..lead].copy_from_slice(&src[..lead]);
            }
            let stream_bytes = ((len - lead) / 32) * 32;
            let end_stream = lead + stream_bytes;
            let mut offset = lead;
            while offset < end_stream {
                // SAFETY: `offset + 32 <= len <= src.len().min(dst.len())` and `dst + offset` is 32-byte aligned.
                unsafe {
                    let v = _mm256_loadu_si256(src.as_ptr().add(offset) as *const __m256i);
                    _mm256_stream_si256(dst.as_mut_ptr().add(offset) as *mut __m256i, v);
                }
                offset += 32;
            }
            if end_stream < len {
                dst[end_stream..len].copy_from_slice(&src[end_stream..len]);
            }
            _mm_sfence();
        }
        // SAFETY: `target_feature = "avx2"` is enabled at compile time and `len <= src.len().min(dst.len())`.
        unsafe {
            stream_avx2(src, dst, len);
        }
    }

    #[cfg(all(target_arch = "x86_64", not(target_feature = "avx2")))]
    {
        #[target_feature(enable = "sse2")]
        #[allow(clippy::cast_ptr_alignment)]
        unsafe fn stream_sse2(src: &[u8], dst: &mut [u8], len: usize) {
            use std::arch::x86_64::*;
            let dst_addr = dst.as_mut_ptr() as usize;
            let lead = (16usize.wrapping_sub(dst_addr & 15)) & 15;
            if lead > 0 {
                dst[..lead].copy_from_slice(&src[..lead]);
            }
            let stream_bytes = ((len - lead) / 16) * 16;
            let end_stream = lead + stream_bytes;
            let mut offset = lead;
            while offset < end_stream {
                // SAFETY: `offset + 16 <= len <= src.len().min(dst.len())` and `dst + offset` is 16-byte aligned.
                unsafe {
                    let v = _mm_loadu_si128(src.as_ptr().add(offset) as *const __m128i);
                    _mm_stream_si128(dst.as_mut_ptr().add(offset) as *mut __m128i, v);
                }
                offset += 16;
            }
            if end_stream < len {
                dst[end_stream..len].copy_from_slice(&src[end_stream..len]);
            }
            _mm_sfence();
        }
        // SAFETY: SSE2 is baseline on x86_64 and `len <= src.len().min(dst.len())`.
        unsafe {
            stream_sse2(src, dst, len);
        }
    }

    #[cfg(not(target_arch = "x86_64"))]
    {
        let mut i = 0;
        while i + 16 <= len {
            // SAFETY: `i + 16 <= len <= src.len().min(dst.len())` and reads/writes are unaligned.
            unsafe {
                let w0 = std::ptr::read_unaligned(src.as_ptr().add(i) as *const u64);
                let w1 = std::ptr::read_unaligned(src.as_ptr().add(i + 8) as *const u64);
                std::ptr::write_unaligned(dst.as_mut_ptr().add(i) as *mut u64, w0);
                std::ptr::write_unaligned(dst.as_mut_ptr().add(i + 8) as *mut u64, w1);
            }
            i += 16;
        }
        if i < len {
            dst[i..len].copy_from_slice(&src[i..len]);
        }
    }
}

#[inline]
pub fn zero_non_temporal(dst: &mut [u8]) {
    let len = dst.len();
    if len < NON_TEMPORAL_THRESHOLD {
        dst.fill(0);
        return;
    }
    #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
    {
        #[target_feature(enable = "avx2")]
        #[allow(clippy::cast_ptr_alignment)]
        unsafe fn zero_avx2(dst: &mut [u8], len: usize) {
            use std::arch::x86_64::*;
            let dst_addr = dst.as_mut_ptr() as usize;
            let lead = (32usize.wrapping_sub(dst_addr & 31)) & 31;
            if lead > 0 {
                dst[..lead].fill(0);
            }
            let stream_bytes = ((len - lead) / 32) * 32;
            let end_stream = lead + stream_bytes;
            // SAFETY: `offset + 32 <= len == dst.len()` and `dst + offset` is 32-byte aligned.
            unsafe {
                let zero = _mm256_setzero_si256();
                let mut offset = lead;
                while offset < end_stream {
                    _mm256_stream_si256(dst.as_mut_ptr().add(offset) as *mut __m256i, zero);
                    offset += 32;
                }
            }
            if end_stream < len {
                dst[end_stream..len].fill(0);
            }
            _mm_sfence();
        }
        // SAFETY: `target_feature = "avx2"` is enabled at compile time and `len == dst.len()`.
        unsafe {
            zero_avx2(dst, len);
        }
    }

    #[cfg(all(target_arch = "x86_64", not(target_feature = "avx2")))]
    {
        #[target_feature(enable = "sse2")]
        #[allow(clippy::cast_ptr_alignment)]
        unsafe fn zero_sse2(dst: &mut [u8], len: usize) {
            use std::arch::x86_64::*;
            let dst_addr = dst.as_mut_ptr() as usize;
            let lead = (16usize.wrapping_sub(dst_addr & 15)) & 15;
            if lead > 0 {
                dst[..lead].fill(0);
            }
            let stream_bytes = ((len - lead) / 16) * 16;
            let end_stream = lead + stream_bytes;
            // SAFETY: `offset + 16 <= len == dst.len()` and `dst + offset` is 16-byte aligned.
            unsafe {
                let zero = _mm_setzero_si128();
                let mut offset = lead;
                while offset < end_stream {
                    _mm_stream_si128(dst.as_mut_ptr().add(offset) as *mut __m128i, zero);
                    offset += 16;
                }
            }
            if end_stream < len {
                dst[end_stream..len].fill(0);
            }
            _mm_sfence();
        }
        // SAFETY: SSE2 is baseline on x86_64 and `len == dst.len()`.
        unsafe {
            zero_sse2(dst, len);
        }
    }

    #[cfg(not(target_arch = "x86_64"))]
    {
        let mut i = 0;
        while i + 16 <= len {
            // SAFETY: `i + 16 <= len == dst.len()` and writes are unaligned.
            unsafe {
                std::ptr::write_unaligned(dst.as_mut_ptr().add(i) as *mut u64, 0);
                std::ptr::write_unaligned(dst.as_mut_ptr().add(i + 8) as *mut u64, 0);
            }
            i += 16;
        }
        if i < len {
            dst[i..len].fill(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_temporal_copy_and_zero() {
        let src: Vec<u8> = (0..1024).map(|i| (i % 251) as u8).collect();
        let mut dst = vec![0u8; 1024];
        copy_non_temporal(&src, &mut dst);
        assert_eq!(dst, src);

        zero_non_temporal(&mut dst);
        assert!(dst.iter().all(|&b| b == 0));
    }
}
