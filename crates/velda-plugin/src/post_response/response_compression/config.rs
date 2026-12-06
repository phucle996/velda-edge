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
