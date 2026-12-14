use super::L2HotMeta;

#[derive(Debug, Clone)]
pub struct QuantizedVec {
    pub scale: f32,
    pub data: Box<[i8]>,
}

#[inline]
pub(super) fn scan_l2_slab<const PREFETCH_HINT: i32>(
    vecs: &[i8],
    hot: &[L2HotMeta],
    dim: usize,
    query: &QuantizedVec,
    threshold: f32,
    now_sec: u64,
) -> Option<(usize, f32)> {
    let count = hot.len();
    let q_scale = query.scale;
    let q_slice = &query.data;
    let mut best_sim = threshold;
    let mut best_idx: Option<usize> = None;

    for (idx, meta) in hot.iter().enumerate() {
        if idx + 1 < count {
            #[cfg(target_arch = "x86_64")]
            {
                let base = (idx + 1) * dim;
                let mut cl = 0usize;
                while cl < dim {
                    // SAFETY: base + cl < vecs.len(); _mm_prefetch is a non-faulting hint.
                    unsafe {
                        std::arch::x86_64::_mm_prefetch(
                            vecs.as_ptr().add(base + cl),
                            PREFETCH_HINT,
                        );
                    }
                    cl += 64;
                }
            }
        }
        if meta.expires_at_sec <= now_sec {
            continue;
        }
        let off = idx * dim;
        let raw = dot_i8(&vecs[off..off + dim], q_slice);
        let sim = (raw as f32) * (meta.scale * q_scale);
        if sim >= best_sim {
            best_sim = sim;
            best_idx = Some(idx);
        }
    }

    best_idx.map(|i| (i, best_sim))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn dot_i8_avx2(a: &[i8], b: &[i8]) -> i32 {
    use std::arch::x86_64::*;

    let n = a.len().min(b.len());
    let pa = a.as_ptr();
    let pb = b.as_ptr();
    let mut v0 = _mm256_setzero_si256();
    let mut v1 = _mm256_setzero_si256();
    let mut v2 = _mm256_setzero_si256();
    let mut v3 = _mm256_setzero_si256();
    let mut i = 0usize;

    while i + 64 <= n {
        // SAFETY: i + 64 <= n <= min(a.len(), b.len()); four 16-byte unaligned loads stay in bounds.
        unsafe {
            let a0 = _mm256_cvtepi8_epi16(_mm_loadu_si128(pa.add(i) as *const __m128i));
            let b0 = _mm256_cvtepi8_epi16(_mm_loadu_si128(pb.add(i) as *const __m128i));
            v0 = _mm256_add_epi32(v0, _mm256_madd_epi16(a0, b0));

            let a1 = _mm256_cvtepi8_epi16(_mm_loadu_si128(pa.add(i + 16) as *const __m128i));
            let b1 = _mm256_cvtepi8_epi16(_mm_loadu_si128(pb.add(i + 16) as *const __m128i));
            v1 = _mm256_add_epi32(v1, _mm256_madd_epi16(a1, b1));

            let a2 = _mm256_cvtepi8_epi16(_mm_loadu_si128(pa.add(i + 32) as *const __m128i));
            let b2 = _mm256_cvtepi8_epi16(_mm_loadu_si128(pb.add(i + 32) as *const __m128i));
            v2 = _mm256_add_epi32(v2, _mm256_madd_epi16(a2, b2));

            let a3 = _mm256_cvtepi8_epi16(_mm_loadu_si128(pa.add(i + 48) as *const __m128i));
            let b3 = _mm256_cvtepi8_epi16(_mm_loadu_si128(pb.add(i + 48) as *const __m128i));
            v3 = _mm256_add_epi32(v3, _mm256_madd_epi16(a3, b3));
        }
        i += 64;
    }

    let mut acc = _mm256_add_epi32(_mm256_add_epi32(v0, v1), _mm256_add_epi32(v2, v3));
    while i + 16 <= n {
        // SAFETY: i + 16 <= n <= min(a.len(), b.len()).
        unsafe {
            let av = _mm256_cvtepi8_epi16(_mm_loadu_si128(pa.add(i) as *const __m128i));
            let bv = _mm256_cvtepi8_epi16(_mm_loadu_si128(pb.add(i) as *const __m128i));
            acc = _mm256_add_epi32(acc, _mm256_madd_epi16(av, bv));
        }
        i += 16;
    }

    let hi = _mm256_extracti128_si256::<1>(acc);
    let lo = _mm256_castsi256_si128(acc);
    let sum128 = _mm_add_epi32(lo, hi);
    let shuf1 = _mm_shuffle_epi32::<0x4e>(sum128);
    let sum64 = _mm_add_epi32(sum128, shuf1);
    let shuf2 = _mm_shuffle_epi32::<0xb1>(sum64);
    let mut sum = _mm_cvtsi128_si32(_mm_add_epi32(sum64, shuf2));

    while i < n {
        // SAFETY: i < n <= min(a.len(), b.len()).
        sum += unsafe { (*pa.add(i) as i32) * (*pb.add(i) as i32) };
        i += 1;
    }
    sum
}

#[cfg(not(all(target_arch = "x86_64", target_feature = "avx2")))]
#[inline]
fn dot_i8_scalar(a: &[i8], b: &[i8]) -> i32 {
    let n = a.len().min(b.len());
    let mut s0 = 0i32;
    let mut s1 = 0i32;
    let mut s2 = 0i32;
    let mut s3 = 0i32;
    let mut i = 0usize;
    while i + 4 <= n {
        s0 += (a[i] as i32) * (b[i] as i32);
        s1 += (a[i + 1] as i32) * (b[i + 1] as i32);
        s2 += (a[i + 2] as i32) * (b[i + 2] as i32);
        s3 += (a[i + 3] as i32) * (b[i + 3] as i32);
        i += 4;
    }
    let mut sum = (s0 + s1) + (s2 + s3);
    while i < n {
        sum += (a[i] as i32) * (b[i] as i32);
        i += 1;
    }
    sum
}

#[inline]
pub fn dot_i8(a: &[i8], b: &[i8]) -> i32 {
    #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
    {
        // SAFETY: compile-time target_feature guarantees AVX2 support.
        unsafe { dot_i8_avx2(a, b) }
    }
    #[cfg(all(target_arch = "x86_64", not(target_feature = "avx2")))]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: runtime CPUID check confirmed AVX2 support.
            return unsafe { dot_i8_avx2(a, b) };
        }
        dot_i8_scalar(a, b)
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        dot_i8_scalar(a, b)
    }
}

pub fn quantize_unit_vec(unit: &[f32]) -> Option<QuantizedVec> {
    if unit.is_empty() {
        return None;
    }
    let mut max_abs = 0.0f32;
    for &x in unit {
        let a = x.abs();
        if a > max_abs {
            max_abs = a;
        }
    }
    if !max_abs.is_finite() || max_abs <= 1e-12 {
        return None;
    }
    let scale = max_abs / 127.0f32;
    let inv_scale = 127.0f32 / max_abs;
    let mut data = Vec::with_capacity(unit.len());
    for &x in unit {
        data.push((x * inv_scale).round().clamp(-127.0, 127.0) as i8);
    }
    Some(QuantizedVec {
        scale,
        data: data.into_boxed_slice(),
    })
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn dot_f32_avx2_fma(a: &[f32], b: &[f32]) -> f32 {
    use std::arch::x86_64::*;

    let n = a.len().min(b.len());
    let pa = a.as_ptr();
    let pb = b.as_ptr();
    let mut v0 = _mm256_setzero_ps();
    let mut v1 = _mm256_setzero_ps();
    let mut v2 = _mm256_setzero_ps();
    let mut v3 = _mm256_setzero_ps();
    let mut i = 0usize;

    while i + 32 <= n {
        // SAFETY: i + 32 <= n <= min(a.len(), b.len()), so all four 8-float unaligned loads are in bounds.
        unsafe {
            v0 = _mm256_fmadd_ps(_mm256_loadu_ps(pa.add(i)), _mm256_loadu_ps(pb.add(i)), v0);
            v1 = _mm256_fmadd_ps(
                _mm256_loadu_ps(pa.add(i + 8)),
                _mm256_loadu_ps(pb.add(i + 8)),
                v1,
            );
            v2 = _mm256_fmadd_ps(
                _mm256_loadu_ps(pa.add(i + 16)),
                _mm256_loadu_ps(pb.add(i + 16)),
                v2,
            );
            v3 = _mm256_fmadd_ps(
                _mm256_loadu_ps(pa.add(i + 24)),
                _mm256_loadu_ps(pb.add(i + 24)),
                v3,
            );
        }
        i += 32;
    }

    let mut acc = _mm256_add_ps(_mm256_add_ps(v0, v1), _mm256_add_ps(v2, v3));
    while i + 8 <= n {
        // SAFETY: i + 8 <= n <= min(a.len(), b.len()).
        unsafe {
            acc = _mm256_fmadd_ps(_mm256_loadu_ps(pa.add(i)), _mm256_loadu_ps(pb.add(i)), acc);
        }
        i += 8;
    }

    let hi = _mm256_extractf128_ps::<1>(acc);
    let lo = _mm256_castps256_ps128(acc);
    let sum128 = _mm_add_ps(lo, hi);
    let shuf = _mm_movehl_ps(sum128, sum128);
    let sum64 = _mm_add_ps(sum128, shuf);
    let shuf2 = _mm_shuffle_ps::<0x55>(sum64, sum64);
    let mut sum = _mm_cvtss_f32(_mm_add_ss(sum64, shuf2));

    while i < n {
        // SAFETY: i < n <= min(a.len(), b.len()).
        sum += unsafe { *pa.add(i) * *pb.add(i) };
        i += 1;
    }
    sum
}

#[cfg(not(all(
    target_arch = "x86_64",
    target_feature = "avx2",
    target_feature = "fma"
)))]
#[inline]
fn dot_f32_scalar(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    let mut s0 = 0.0f32;
    let mut s1 = 0.0f32;
    let mut s2 = 0.0f32;
    let mut s3 = 0.0f32;
    let mut i = 0usize;
    while i + 4 <= n {
        s0 += a[i] * b[i];
        s1 += a[i + 1] * b[i + 1];
        s2 += a[i + 2] * b[i + 2];
        s3 += a[i + 3] * b[i + 3];
        i += 4;
    }
    let mut sum = (s0 + s1) + (s2 + s3);
    while i < n {
        sum += a[i] * b[i];
        i += 1;
    }
    sum
}

#[inline]
pub fn dot_f32(a: &[f32], b: &[f32]) -> f32 {
    #[cfg(all(
        target_arch = "x86_64",
        target_feature = "avx2",
        target_feature = "fma"
    ))]
    {
        // SAFETY: compile-time target_feature guarantees AVX2 and FMA support.
        unsafe { dot_f32_avx2_fma(a, b) }
    }
    #[cfg(all(
        target_arch = "x86_64",
        not(all(target_feature = "avx2", target_feature = "fma"))
    ))]
    {
        if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma")
        {
            // SAFETY: runtime CPUID check confirmed AVX2 and FMA support.
            return unsafe { dot_f32_avx2_fma(a, b) };
        }
        dot_f32_scalar(a, b)
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        dot_f32_scalar(a, b)
    }
}

pub fn normalize_unit_vec(vec: &mut [f32]) -> bool {
    let norm_sq = dot_f32(vec, vec);
    if !norm_sq.is_finite() || norm_sq <= 1e-12 {
        return false;
    }
    let inv = 1.0f32 / norm_sq.sqrt();
    for x in vec.iter_mut() {
        *x *= inv;
    }
    true
}
