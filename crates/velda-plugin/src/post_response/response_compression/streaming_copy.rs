use bytes::Bytes;

#[cfg(any(not(target_arch = "x86_64"), test))]
fn scalar_streaming_copy(src: &[u8], dst: &mut [u8]) {
    dst.copy_from_slice(src);
}

#[cfg(all(target_arch = "x86_64", not(target_feature = "avx2")))]
#[target_feature(enable = "sse2")]
unsafe fn sse2_streaming_copy_impl(src: &[u8], dst: &mut [u8]) {
    use core::arch::x86_64::*;
    let len = src.len();
    if len == 0 {
        return;
    }

    // SAFETY: Caller guarantees src.len() == dst.len(), slices are non-overlapping,
    // and dst_ptr is aligned to 16 bytes before `_mm_stream_si128`.
    unsafe {
        let mut src_ptr = src.as_ptr();
        let mut dst_ptr = dst.as_mut_ptr();
        let mut remaining = len;

        let align_offset = (dst_ptr as usize) & 15;
        if align_offset != 0 {
            let lead = std::cmp::min(16 - align_offset, remaining);
            std::ptr::copy_nonoverlapping(src_ptr, dst_ptr, lead);
            src_ptr = src_ptr.add(lead);
            dst_ptr = dst_ptr.add(lead);
            remaining -= lead;
        }

        while remaining >= 16 {
            let v = _mm_loadu_si128(src_ptr as *const __m128i);
            _mm_stream_si128(dst_ptr as *mut __m128i, v);
            src_ptr = src_ptr.add(16);
            dst_ptr = dst_ptr.add(16);
            remaining -= 16;
        }

        if remaining > 0 {
            std::ptr::copy_nonoverlapping(src_ptr, dst_ptr, remaining);
        }

        // Drain write-combining buffers before readers observe dst.
        _mm_sfence();
    }
}

#[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
#[target_feature(enable = "avx2")]
unsafe fn avx2_streaming_copy_impl(src: &[u8], dst: &mut [u8]) {
    use core::arch::x86_64::*;
    let len = src.len();
    if len == 0 {
        return;
    }

    // SAFETY: Caller guarantees src.len() == dst.len(), slices are non-overlapping,
    // and dst_ptr is aligned to 32 bytes before `_mm256_stream_si256`.
    unsafe {
        let mut src_ptr = src.as_ptr();
        let mut dst_ptr = dst.as_mut_ptr();
        let mut remaining = len;

        let align_offset = (dst_ptr as usize) & 31;
        if align_offset != 0 {
            let lead = std::cmp::min(32 - align_offset, remaining);
            std::ptr::copy_nonoverlapping(src_ptr, dst_ptr, lead);
            src_ptr = src_ptr.add(lead);
            dst_ptr = dst_ptr.add(lead);
            remaining -= lead;
        }

        while remaining >= 32 {
            let v = _mm256_loadu_si256(src_ptr as *const __m256i);
            _mm256_stream_si256(dst_ptr as *mut __m256i, v);
            src_ptr = src_ptr.add(32);
            dst_ptr = dst_ptr.add(32);
            remaining -= 32;
        }

        if remaining > 0 {
            std::ptr::copy_nonoverlapping(src_ptr, dst_ptr, remaining);
        }

        // Drain write-combining buffers before readers observe dst.
        _mm_sfence();
    }
}

#[inline(always)]
pub(crate) fn streaming_copy(src: &[u8], dst: &mut [u8]) {
    assert_eq!(src.len(), dst.len());
    #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
    {
        // SAFETY: Target feature avx2 enabled at compile time; lengths equal per assert above.
        unsafe { avx2_streaming_copy_impl(src, dst) };
    }
    #[cfg(all(target_arch = "x86_64", not(target_feature = "avx2")))]
    {
        // SAFETY: SSE2 is baseline on x86_64; lengths equal per assert above.
        unsafe { sse2_streaming_copy_impl(src, dst) };
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        scalar_streaming_copy(src, dst);
    }
}

#[inline]
pub(crate) fn streaming_to_bytes(src: &[u8]) -> Bytes {
    if src.is_empty() {
        return Bytes::new();
    }
    let mut out = vec![0u8; src.len()];
    streaming_copy(src, &mut out);
    Bytes::from(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_bytes() {
        for size in [0, 1, 15, 16, 17, 31, 32, 33, 127, 4096] {
            let src: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
            let mut dst = vec![0u8; size];
            streaming_copy(&src, &mut dst);
            assert_eq!(src, dst);
            assert_eq!(&streaming_to_bytes(&src)[..], &src[..]);

            let mut scalar = vec![0u8; size];
            scalar_streaming_copy(&src, &mut scalar);
            assert_eq!(src, scalar);
        }
    }
}
