use bytes::Bytes;
use std::cell::RefCell;
use std::io::Write;

use super::negotiation::CompressionAlgorithm;
use super::streaming_copy::streaming_to_bytes;

thread_local! {
    static SCRATCH_BUF: RefCell<Vec<u8>> = RefCell::new(Vec::with_capacity(64 * 1024));

    static ZSTD_COMPRESSOR: RefCell<Option<(i32, zstd::bulk::Compressor<'static>)>> = const { RefCell::new(None) };
}

pub fn encode_gzip(data: &[u8], level: u32) -> std::io::Result<Bytes> {
    let compression = flate2::Compression::new(level.clamp(1, 9));
    SCRATCH_BUF.with(|buf| {
        let mut scratch = buf.borrow_mut();
        scratch.clear();
        {
            let mut encoder = flate2::write::GzEncoder::new(&mut *scratch, compression);
            encoder.write_all(data)?;
            encoder.finish()?;
        }
        Ok(streaming_to_bytes(&scratch))
    })
}

pub fn encode_deflate(data: &[u8], level: u32) -> std::io::Result<Bytes> {
    let compression = flate2::Compression::new(level.clamp(1, 9));
    SCRATCH_BUF.with(|buf| {
        let mut scratch = buf.borrow_mut();
        scratch.clear();
        {
            let mut encoder = flate2::write::DeflateEncoder::new(&mut *scratch, compression);
            encoder.write_all(data)?;
            encoder.finish()?;
        }
        Ok(streaming_to_bytes(&scratch))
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

pub fn encode_zstd(data: &[u8], level: i32) -> std::io::Result<Bytes> {
    let level = level.clamp(1, 22);

    ZSTD_COMPRESSOR.with(|c_cell| {
        let mut c_opt = c_cell.borrow_mut();
        let needs_rebuild = !matches!(&*c_opt, Some((cached_lvl, _)) if *cached_lvl == level);
        if needs_rebuild {
            *c_opt = zstd::bulk::Compressor::new(level).ok().map(|c| (level, c));
        }

        if let Some((_, compressor)) = c_opt.as_mut() {
            let max_dest_len = zstd::zstd_safe::compress_bound(data.len());
            SCRATCH_BUF.with(|buf| {
                let mut scratch = buf.borrow_mut();
                if scratch.len() < max_dest_len {
                    scratch.resize(max_dest_len, 0);
                }
                match compressor
                    .compress_to_buffer(data, scratch.get_mut(..max_dest_len).unwrap_or_default())
                {
                    Ok(written) => Ok(streaming_to_bytes(
                        scratch.get(..written).unwrap_or_default(),
                    )),
                    Err(_) => {
                        let compressed = zstd::encode_all(data, level)?;
                        Ok(streaming_to_bytes(&compressed))
                    }
                }
            })
        } else {
            let compressed = zstd::encode_all(data, level)?;
            Ok(streaming_to_bytes(&compressed))
        }
    })
}

pub fn encode_zstd_with_dict(
    data: &[u8],
    level: i32,
    dict: Option<&[u8]>,
) -> std::io::Result<Bytes> {
    let level = level.clamp(1, 22);
    match dict {
        Some(d) if !d.is_empty() => SCRATCH_BUF.with(|buf| {
            let mut scratch = buf.borrow_mut();
            scratch.clear();
            {
                let mut encoder = zstd::stream::Encoder::with_dictionary(&mut *scratch, level, d)?;
                encoder.write_all(data)?;
                encoder.finish()?;
            }
            Ok(streaming_to_bytes(&scratch))
        }),
        _ => encode_zstd(data, level),
    }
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
