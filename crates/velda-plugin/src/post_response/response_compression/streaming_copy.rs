use bytes::Bytes;

const NT_COPY_THRESHOLD: usize = 256 * 1024;

#[cfg(all(target_arch = "x86_64", not(target_feature = "avx2")))]
#[target_feature(enable = "sse2")]
unsafe fn sse2_streaming_copy_raw(mut src_ptr: *const u8, mut dst_ptr: *mut u8, len: usize) {
    use core::arch::x86_64::*;
    if len == 0 {
        return;
    }

    // SAFETY: Caller guarantees src..src+len and dst..dst+len are valid and non-overlapping,
    // and dst_ptr is aligned to 16 bytes before `_mm_stream_si128`.
    unsafe {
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
unsafe fn avx2_streaming_copy_raw(mut src_ptr: *const u8, mut dst_ptr: *mut u8, len: usize) {
    use core::arch::x86_64::*;
    if len == 0 {
        return;
    }

    // SAFETY: Caller guarantees src..src+len and dst..dst+len are valid and non-overlapping,
    // and dst_ptr is aligned to 32 bytes before `_mm256_stream_si256`.
    unsafe {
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
unsafe fn streaming_copy_raw(src: *const u8, dst: *mut u8, len: usize) {
    #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
    {
        // SAFETY: Target feature avx2 enabled at compile time; caller guarantees valid non-overlapping ranges.
        unsafe { avx2_streaming_copy_raw(src, dst, len) };
    }
    #[cfg(all(target_arch = "x86_64", not(target_feature = "avx2")))]
    {
        // SAFETY: SSE2 is baseline on x86_64; caller guarantees valid non-overlapping ranges.
        unsafe { sse2_streaming_copy_raw(src, dst, len) };
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        // SAFETY: Caller guarantees valid non-overlapping ranges of length `len`.
        unsafe { std::ptr::copy_nonoverlapping(src, dst, len) };
    }
}

#[cold]
#[inline(never)]
fn streaming_to_bytes_nt(src: &[u8]) -> Bytes {
    let len = src.len();
    let mut out = Vec::<u8>::with_capacity(len);
    // SAFETY: `out` has capacity >= `len` and does not overlap `src`; `streaming_copy_raw` initializes all `len` bytes.
    unsafe {
        streaming_copy_raw(src.as_ptr(), out.as_mut_ptr(), len);
        out.set_len(len);
    }
    Bytes::from(out)
}

#[inline]
pub(crate) fn streaming_to_bytes(src: &[u8]) -> Bytes {
    if src.is_empty() {
        return Bytes::new();
    }
    if src.len() >= NT_COPY_THRESHOLD {
        return streaming_to_bytes_nt(src);
    }
    Bytes::copy_from_slice(src)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaming_copy_roundtrip() {
        for len in [
            0,
            1,
            7,
            15,
            16,
            31,
            32,
            33,
            64,
            1000,
            NT_COPY_THRESHOLD + 37,
        ] {
            let src: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
            assert_eq!(&streaming_to_bytes(&src)[..], &src[..]);
            if len > 0 {
                assert_eq!(&streaming_to_bytes_nt(&src)[..], &src[..]);
            }
        }
    }
}
