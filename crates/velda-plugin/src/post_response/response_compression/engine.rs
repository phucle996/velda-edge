use bytes::Bytes;
use std::cell::RefCell;
use std::io::Write;

use super::dictionary::BUILTIN_COMMON_JSON_REST_DICT;
use super::negotiation::CompressionAlgorithm;
use super::streaming_copy::streaming_to_bytes;

struct CachedZstdDict {
    level: i32,
    is_builtin_json: bool,
    dict_bytes: Vec<u8>,
    compressor: zstd::bulk::Compressor<'static>,
}

thread_local! {
    static SCRATCH_BUF: RefCell<Vec<u8>> = RefCell::new(Vec::with_capacity(64 * 1024));
    static GZIP_COMPRESSOR: RefCell<Option<(u32, flate2::Compress)>> = const { RefCell::new(None) };
    static DEFLATE_COMPRESSOR: RefCell<Option<(u32, flate2::Compress)>> = const { RefCell::new(None) };
    static ZSTD_COMPRESSOR: RefCell<Option<(i32, zstd::bulk::Compressor<'static>)>> = const { RefCell::new(None) };
    static ZSTD_DICT_COMPRESSOR: RefCell<Option<CachedZstdDict>> = const { RefCell::new(None) };
}

fn compress_flate(
    compressor: &mut flate2::Compress,
    data: &[u8],
    scratch: &mut Vec<u8>,
) -> std::io::Result<()> {
    compressor.reset();
    scratch.clear();
    let initial_cap = data
        .len()
        .saturating_add(data.len() >> 3)
        .saturating_add(64);
    scratch.reserve(initial_cap);

    loop {
        let consumed = compressor.total_in() as usize;
        let status = compressor
            .compress_vec(&data[consumed..], scratch, flate2::FlushCompress::Finish)
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        match status {
            flate2::Status::StreamEnd => return Ok(()),
            flate2::Status::Ok | flate2::Status::BufError => {
                if scratch.capacity() - scratch.len() < 1024 {
                    scratch.reserve(scratch.len().max(4096));
                }
            }
        }
    }
}

pub fn encode_gzip(data: &[u8], level: u32) -> std::io::Result<Bytes> {
    let level = level.clamp(1, 9);
    GZIP_COMPRESSOR.with(|c_cell| {
        let mut c_opt = c_cell.borrow_mut();
        if !matches!(&*c_opt, Some((cached_lvl, _)) if *cached_lvl == level) {
            *c_opt = Some((
                level,
                flate2::Compress::new_gzip(flate2::Compression::new(level), 15),
            ));
        }
        let (_, compressor) = c_opt.as_mut().unwrap();
        SCRATCH_BUF.with(|buf| {
            let mut scratch = buf.borrow_mut();
            compress_flate(compressor, data, &mut scratch)?;
            Ok(streaming_to_bytes(&scratch))
        })
    })
}

pub fn encode_deflate(data: &[u8], level: u32) -> std::io::Result<Bytes> {
    let level = level.clamp(1, 9);
    DEFLATE_COMPRESSOR.with(|c_cell| {
        let mut c_opt = c_cell.borrow_mut();
        if !matches!(&*c_opt, Some((cached_lvl, _)) if *cached_lvl == level) {
            *c_opt = Some((
                level,
                flate2::Compress::new(flate2::Compression::new(level), false),
            ));
        }
        let (_, compressor) = c_opt.as_mut().unwrap();
        SCRATCH_BUF.with(|buf| {
            let mut scratch = buf.borrow_mut();
            compress_flate(compressor, data, &mut scratch)?;
            Ok(streaming_to_bytes(&scratch))
        })
    })
}

pub fn encode_brotli(data: &[u8], level: u32) -> std::io::Result<Bytes> {
    let quality = level.clamp(0, 11);
    SCRATCH_BUF.with(|buf| {
        let mut scratch = buf.borrow_mut();
        scratch.clear();
        {
            let mut compressor = brotli::CompressorWriter::new(&mut *scratch, 4096, quality, 22);
            compressor.write_all(data)?;
            compressor.flush()?;
        }
        Ok(streaming_to_bytes(&scratch))
    })
}

#[cold]
#[inline(never)]
fn encode_zstd_fallback(data: &[u8], level: i32) -> std::io::Result<Bytes> {
    let compressed = zstd::encode_all(data, level)?;
    Ok(Bytes::from(compressed))
}

pub fn encode_zstd(data: &[u8], level: i32) -> std::io::Result<Bytes> {
    let level = level.clamp(1, 22);

    ZSTD_COMPRESSOR.with(|c_cell| {
        let mut c_opt = c_cell.borrow_mut();
        if !matches!(&*c_opt, Some((cached_lvl, _)) if *cached_lvl == level) {
            *c_opt = zstd::bulk::Compressor::new(level).ok().map(|c| (level, c));
        }

        let Some((_, compressor)) = c_opt.as_mut() else {
            return encode_zstd_fallback(data, level);
        };

        let max_dest_len = zstd::zstd_safe::compress_bound(data.len());
        SCRATCH_BUF.with(|buf| {
            let mut scratch = buf.borrow_mut();
            scratch.clear();
            scratch.reserve(max_dest_len);
            let res = match compressor.compress_to_buffer(data, &mut *scratch) {
                Ok(_) => Ok(streaming_to_bytes(&scratch)),
                Err(_) => encode_zstd_fallback(data, level),
            };
            if scratch.capacity() > 262_144 {
                scratch.clear();
                scratch.shrink_to(65_536);
            }
            res
        })
    })
}

pub fn encode_zstd_with_dict(
    data: &[u8],
    level: i32,
    dict: Option<&[u8]>,
) -> std::io::Result<Bytes> {
    let Some(dict) = dict.filter(|d| !d.is_empty()) else {
        return encode_zstd(data, level);
    };

    let level = level.clamp(1, 22);
    let is_builtin = std::ptr::eq(dict.as_ptr(), BUILTIN_COMMON_JSON_REST_DICT.as_ptr())
        && dict.len() == BUILTIN_COMMON_JSON_REST_DICT.len();

    ZSTD_DICT_COMPRESSOR.with(|c_cell| {
        let mut c_opt = c_cell.borrow_mut();
        let hit = match c_opt.as_ref() {
            Some(c) if c.level == level => {
                if is_builtin {
                    c.is_builtin_json
                } else {
                    !c.is_builtin_json && c.dict_bytes.as_slice() == dict
                }
            }
            _ => false,
        };

        if !hit {
            if let Some(cached) = c_opt.as_mut() {
                cached.compressor.set_dictionary(level, dict)?;
                cached.level = level;
                cached.is_builtin_json = is_builtin;
                if is_builtin {
                    cached.dict_bytes.clear();
                } else {
                    cached.dict_bytes.clear();
                    cached.dict_bytes.extend_from_slice(dict);
                }
            } else {
                let compressor = zstd::bulk::Compressor::with_dictionary(level, dict)?;
                *c_opt = Some(CachedZstdDict {
                    level,
                    is_builtin_json: is_builtin,
                    dict_bytes: if is_builtin {
                        Vec::new()
                    } else {
                        dict.to_vec()
                    },
                    compressor,
                });
            }
        }

        let compressor = &mut c_opt.as_mut().unwrap().compressor;
        let max_dest_len = zstd::zstd_safe::compress_bound(data.len());
        SCRATCH_BUF.with(|buf| {
            let mut scratch = buf.borrow_mut();
            scratch.clear();
            scratch.reserve(max_dest_len);
            compressor.compress_to_buffer(data, &mut *scratch)?;
            Ok(streaming_to_bytes(&scratch))
        })
    })
}

pub fn compress_payload_with_dict(
    data: &[u8],
    algo: CompressionAlgorithm,
    gzip_level: u32,
    brotli_level: u32,
    zstd_level: i32,
    zstd_dict: Option<&[u8]>,
) -> std::io::Result<Bytes> {
    match algo {
        CompressionAlgorithm::Zstd => encode_zstd_with_dict(data, zstd_level, zstd_dict),
        CompressionAlgorithm::Brotli => encode_brotli(data, brotli_level),
        CompressionAlgorithm::Gzip => encode_gzip(data, gzip_level),
        CompressionAlgorithm::Deflate => encode_deflate(data, gzip_level),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn compress_roundtrip() {
        let original =
            b"{\"user_id\":1001,\"message\":\"velda-edge post_response compression\"}".repeat(25);

        let gz = encode_gzip(&original, 6).unwrap();
        assert!(gz.len() < original.len());
        let mut out = Vec::new();
        flate2::read::GzDecoder::new(&gz[..])
            .read_to_end(&mut out)
            .unwrap();
        assert_eq!(out, original);

        let df = encode_deflate(&original, 6).unwrap();
        assert!(df.len() < original.len());
        out.clear();
        flate2::read::DeflateDecoder::new(&df[..])
            .read_to_end(&mut out)
            .unwrap();
        assert_eq!(out, original);

        let br = encode_brotli(&original, 4).unwrap();
        assert!(br.len() < original.len());
        out.clear();
        brotli::Decompressor::new(&br[..], 4096)
            .read_to_end(&mut out)
            .unwrap();
        assert_eq!(out, original);

        let zs = encode_zstd(&original, 3).unwrap();
        assert!(zs.len() < original.len());
        assert_eq!(zstd::decode_all(&zs[..]).unwrap(), original);

        let dict = b"{\"user_id\":1001,\"message\":\"velda-edge";
        let zsd = encode_zstd_with_dict(&original, 1, Some(dict)).unwrap();
        assert!(zsd.len() < original.len());
        out.clear();
        zstd::stream::Decoder::with_dictionary(&zsd[..], dict)
            .unwrap()
            .read_to_end(&mut out)
            .unwrap();
        assert_eq!(out, original);
    }
}
