use super::dictionary::ZstdDictionaryConfig;
use super::negotiation::CompressionAlgorithm;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResponseCompressionConfig {
    pub algorithms: Vec<CompressionAlgorithm>,
    pub min_length: usize,
    pub gzip_level: u32,
    pub brotli_level: u32,
    pub zstd_level: i32,
    pub zstd_dict: ZstdDictionaryConfig,
    pub content_types: Vec<String>,
}

impl Default for ResponseCompressionConfig {
    fn default() -> Self {
        Self {
            algorithms: Vec::new(),
            min_length: 256,
            gzip_level: 1,
            brotli_level: 2,
            zstd_level: 1,
            zstd_dict: ZstdDictionaryConfig::None,
            content_types: Vec::new(),
        }
    }
}

impl ResponseCompressionConfig {
    #[inline]
    pub fn zstd_dict_bytes(&self) -> Option<&[u8]> {
        self.zstd_dict.as_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_config_defaults() {
        let cfg = ResponseCompressionConfig::default();
        assert_eq!(cfg.min_length, 256);
        assert_eq!(cfg.gzip_level, 1);
        assert_eq!(cfg.brotli_level, 2);
        assert_eq!(cfg.zstd_level, 1);
        assert_eq!(cfg.zstd_dict, ZstdDictionaryConfig::None);
        assert!(cfg.algorithms.is_empty());
        assert!(cfg.content_types.is_empty());
    }
}
