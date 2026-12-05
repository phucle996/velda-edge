use http::header::HeaderName;

use crate::http_cache::slab::SLAB_SIZE;

pub const X_CACHE: HeaderName = HeaderName::from_static("x-cache");

pub const CACHE_MEMORY_CEILING_PERCENT: usize = 50;

const MIN_CACHE_BYTES: usize = SLAB_SIZE * 2;

#[inline]
pub const fn max_cache_memory_bytes_for(total_memory_bytes: usize) -> usize {
    let pct_cap = (total_memory_bytes.saturating_mul(CACHE_MEMORY_CEILING_PERCENT)) / 100;
    if pct_cap < MIN_CACHE_BYTES {
        MIN_CACHE_BYTES
    } else {
        pct_cap
    }
}

#[inline]
pub const fn max_cache_memory_mb_for(total_memory_bytes: usize) -> usize {
    max_cache_memory_bytes_for(total_memory_bytes) / (1024 * 1024)
}

#[inline]
pub fn max_cache_memory_bytes() -> usize {
    max_cache_memory_bytes_for(velda_core::hardware::global_hardware_topology().memory_bytes())
}

#[inline]
pub fn max_cache_memory_mb() -> usize {
    max_cache_memory_mb_for(velda_core::hardware::global_hardware_topology().memory_bytes())
}

pub fn is_valid_header_name(h: &str) -> bool {
    let trimmed = h.trim();
    if trimmed.is_empty() {
        return false;
    }
    trimmed.bytes().all(|b| {
        b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'!' | b'#'
                    | b'$'
                    | b'%'
                    | b'&'
                    | b'\''
                    | b'*'
                    | b'+'
                    | b'-'
                    | b'.'
                    | b'^'
                    | b'_'
                    | b'`'
                    | b'|'
                    | b'~'
            )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cache_memory_ceiling_scales_with_core_memory() {
        assert_eq!(max_cache_memory_mb_for(1024 * 1024 * 1024), 512);
        assert_eq!(max_cache_memory_mb_for(4 * 1024 * 1024 * 1024), 2048);
        assert_eq!(max_cache_memory_mb_for(2 * 1024 * 1024), 4);
        assert_eq!(
            max_cache_memory_mb(),
            max_cache_memory_mb_for(
                velda_core::hardware::global_hardware_topology().memory_bytes()
            )
        );
    }
}
