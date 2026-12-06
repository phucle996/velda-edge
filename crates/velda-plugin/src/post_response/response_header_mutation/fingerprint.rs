use http::header::HeaderName;

#[inline(always)]
pub(super) fn compute_header_fingerprint(name: &HeaderName) -> u8 {
    let bytes = name.as_str().as_bytes();
    match (bytes.first(), bytes.last()) {
        (Some(&first), Some(&last)) => (bytes.len() as u8).wrapping_mul(37) ^ first ^ last,
        _ => 0,
    }
}

#[inline(always)]
pub(super) fn fingerprint_matches_simd(fingerprints: &[u8; 32], fp_len: usize, target: u8) -> bool {
    let limit = fp_len.min(32);
    fingerprints
        .get(..limit)
        .is_some_and(|slice| slice.contains(&target))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_match() {
        let h1 = compute_header_fingerprint(&HeaderName::from_static("server"));
        let h2 = compute_header_fingerprint(&HeaderName::from_static("x-powered-by"));
        assert_ne!(h1, h2);

        let mut fps = [0u8; 32];
        fps[0] = h1;
        fps[1] = h2;
        assert!(fingerprint_matches_simd(&fps, 2, h1));
        assert!(fingerprint_matches_simd(&fps, 2, h2));
        assert!(!fingerprint_matches_simd(&fps, 2, h1 ^ h2 ^ 0x5A));
    }
}
