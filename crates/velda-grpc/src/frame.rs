use bytes::{Buf, BufMut, Bytes, BytesMut};

use crate::outcome::GrpcOutcome;

pub struct GrpcFrame;

impl GrpcFrame {
    pub const FLAG_SIZE: usize = 1;

    pub const LENGTH_SIZE: usize = 4;

    pub const HEADER_SIZE: usize = Self::FLAG_SIZE + Self::LENGTH_SIZE;

    pub const FLAG_UNCOMPRESSED: u8 = 0;

    pub const FLAG_COMPRESSED: u8 = 1;
}

pub fn encode_grpc_frame(data: &[u8], compressed: bool, dst: &mut BytesMut) {
    dst.reserve(GrpcFrame::HEADER_SIZE + data.len());
    dst.put_u8(if compressed {
        GrpcFrame::FLAG_COMPRESSED
    } else {
        GrpcFrame::FLAG_UNCOMPRESSED
    });
    dst.put_u32(data.len() as u32);
    dst.put_slice(data);
}

pub fn decode_grpc_frame(src: &mut BytesMut) -> Result<Option<(bool, Bytes)>, GrpcOutcome> {
    if src.len() < GrpcFrame::HEADER_SIZE {
        return Ok(None);
    }

    let flag = src[0];
    let compressed = match flag {
        GrpcFrame::FLAG_UNCOMPRESSED => false,
        GrpcFrame::FLAG_COMPRESSED => true,
        _ => {
            return Err(GrpcOutcome::Protocol(format!(
                "invalid gRPC compression flag: {flag}; must be 0 or 1 per RFC"
            )));
        }
    };

    let length = u32::from_be_bytes([
        src[GrpcFrame::FLAG_SIZE],
        src[GrpcFrame::FLAG_SIZE + 1],
        src[GrpcFrame::FLAG_SIZE + 2],
        src[GrpcFrame::FLAG_SIZE + 3],
    ]) as usize;

    let Some(total) = GrpcFrame::HEADER_SIZE.checked_add(length) else {
        return Err(GrpcOutcome::PayloadTooLarge(length));
    };
    if src.len() < total {
        return Ok(None);
    }

    src.advance(GrpcFrame::HEADER_SIZE);
    let payload = src.split_to(length).freeze();

    Ok(Some((compressed, payload)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_codec() {
        let mut buf = BytesMut::new();
        let payload = b"hello grpc world";
        encode_grpc_frame(payload, false, &mut buf);
        assert_eq!(buf.len(), GrpcFrame::HEADER_SIZE + payload.len());
        assert_eq!(
            decode_grpc_frame(&mut buf).unwrap(),
            Some((false, Bytes::from_static(payload)))
        );
        assert!(buf.is_empty());

        let mut partial = BytesMut::from(&[0, 0, 0, 0, 10, 1, 2][..]);
        assert_eq!(decode_grpc_frame(&mut partial).unwrap(), None);

        let mut invalid = BytesMut::from(&[2, 0, 0, 0, 4, 1, 2, 3, 4][..]);
        assert!(matches!(
            decode_grpc_frame(&mut invalid),
            Err(GrpcOutcome::Protocol(_))
        ));
    }
}
