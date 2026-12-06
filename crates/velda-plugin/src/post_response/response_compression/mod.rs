pub mod config;
pub mod dictionary;
pub mod engine;
pub mod negotiation;
pub mod plugin;
pub(crate) mod streaming_copy;
pub mod validation;

pub use config::ResponseCompressionConfig;
pub use dictionary::{BUILTIN_COMMON_JSON_REST_DICT, BuiltinDictionary, ZstdDictionaryConfig};
pub use engine::{
    compress_payload_with_dict, encode_brotli, encode_deflate, encode_gzip, encode_zstd,
    encode_zstd_with_dict,
};
pub use negotiation::{CompressionAlgorithm, is_identity_acceptable, negotiate_algorithm};
pub use plugin::ResponseCompressionPlugin;
