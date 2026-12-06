use crate::error::PluginError;

pub(super) const API_KEY_PRODUCE: i16 = 0;
const API_KEY_METADATA: i16 = 3;

pub(super) const API_VERSION_PRODUCE: i16 = 7;
const API_VERSION_METADATA: i16 = 4;

#[inline]
pub(super) fn write_string(buf: &mut Vec<u8>, s: &str) {
    let len = s.len() as i16;
    buf.extend_from_slice(&len.to_be_bytes());
    buf.extend_from_slice(s.as_bytes());
}

#[inline]
pub(super) fn write_nullable_string(buf: &mut Vec<u8>, s: Option<&str>) {
    if let Some(str_val) = s {
        write_string(buf, str_val);
    } else {
        buf.extend_from_slice(&(-1i16).to_be_bytes());
    }
}

#[inline]
pub(super) fn write_bytes(buf: &mut Vec<u8>, bytes: &[u8]) {
    let len = bytes.len() as i32;
    buf.extend_from_slice(&len.to_be_bytes());
    buf.extend_from_slice(bytes);
}

#[inline]
fn write_request_header(
    buf: &mut Vec<u8>,
    api_key: i16,
    api_version: i16,
    correlation_id: i32,
    client_id: &str,
) {
    buf.extend_from_slice(&api_key.to_be_bytes());
    buf.extend_from_slice(&api_version.to_be_bytes());
    buf.extend_from_slice(&correlation_id.to_be_bytes());
    write_string(buf, client_id);
}

#[inline]
fn wrap_framed_request(mut body: Vec<u8>) -> Vec<u8> {
    let length = body.len() as i32;
    let mut frame = Vec::with_capacity(4 + body.len());
    frame.extend_from_slice(&length.to_be_bytes());
    frame.append(&mut body);
    frame
}

#[inline]
fn read_i16(cur: &mut &[u8]) -> Result<i16, PluginError> {
    if cur.len() < 2 {
        return Err(PluginError::Io(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "Unexpected end of Kafka wire buffer reading i16",
        )));
    }
    let val = i16::from_be_bytes([cur[0], cur[1]]);
    *cur = &cur[2..];
    Ok(val)
}

#[inline]
fn read_i32(cur: &mut &[u8]) -> Result<i32, PluginError> {
    if cur.len() < 4 {
        return Err(PluginError::Io(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "Unexpected end of Kafka wire buffer reading i32",
        )));
    }
    let val = i32::from_be_bytes([cur[0], cur[1], cur[2], cur[3]]);
    *cur = &cur[4..];
    Ok(val)
}

#[inline]
fn read_i64(cur: &mut &[u8]) -> Result<i64, PluginError> {
    if cur.len() < 8 {
        return Err(PluginError::Io(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "Unexpected end of Kafka wire buffer reading i64",
        )));
    }
    let val = i64::from_be_bytes([
        cur[0], cur[1], cur[2], cur[3], cur[4], cur[5], cur[6], cur[7],
    ]);
    *cur = &cur[8..];
    Ok(val)
}

#[inline]
fn read_u8(cur: &mut &[u8]) -> Result<u8, PluginError> {
    if cur.is_empty() {
        return Err(PluginError::Io(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "Unexpected end of Kafka wire buffer reading u8",
        )));
    }
    let val = cur[0];
    *cur = &cur[1..];
    Ok(val)
}

#[inline]
fn skip_string(cur: &mut &[u8]) -> Result<(), PluginError> {
    let len = read_i16(cur)?;
    if len < 0 {
        return Err(PluginError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Unexpected negative string length in Kafka wire protocol",
        )));
    }
    let usize_len = len as usize;
    if cur.len() < usize_len {
        return Err(PluginError::Io(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "Unexpected end of Kafka wire buffer reading string",
        )));
    }
    *cur = &cur[usize_len..];
    Ok(())
}

#[inline]
fn skip_nullable_string(cur: &mut &[u8]) -> Result<(), PluginError> {
    let len = read_i16(cur)?;
    if len < 0 {
        return Ok(());
    }
    let usize_len = len as usize;
    if cur.len() < usize_len {
        return Err(PluginError::Io(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "Unexpected end of Kafka wire buffer reading nullable string",
        )));
    }
    *cur = &cur[usize_len..];
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PartitionInfo {
    pub(super) partition_id: i32,
    pub(super) leader_id: i32,
    pub(super) error_code: i16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MetadataResponse {
    pub(super) broker_count: usize,
    pub(super) partitions: Vec<PartitionInfo>,
}

pub(super) fn encode_metadata_request(
    correlation_id: i32,
    client_id: &str,
    topic: &str,
) -> Vec<u8> {
    let mut body = Vec::with_capacity(64);
    write_request_header(
        &mut body,
        API_KEY_METADATA,
        API_VERSION_METADATA,
        correlation_id,
        client_id,
    );

    body.extend_from_slice(&1i32.to_be_bytes());
    write_string(&mut body, topic);

    body.push(0);

    wrap_framed_request(body)
}

pub(super) fn decode_metadata_response(mut buf: &[u8]) -> Result<MetadataResponse, PluginError> {
    let _correlation_id = read_i32(&mut buf)?;
    let _throttle_time = read_i32(&mut buf)?;

    let broker_count = read_i32(&mut buf)?;
    for _ in 0..broker_count {
        let _node_id = read_i32(&mut buf)?;
        skip_string(&mut buf)?;
        let _port = read_i32(&mut buf)?;
        skip_nullable_string(&mut buf)?;
    }

    skip_nullable_string(&mut buf)?;
    let _controller_id = read_i32(&mut buf)?;

    let topic_count = read_i32(&mut buf)?;
    let mut partitions = Vec::new();

    for _ in 0..topic_count {
        let topic_error = read_i16(&mut buf)?;
        skip_string(&mut buf)?;
        let _is_internal = read_u8(&mut buf)?;

        let partition_count = read_i32(&mut buf)?;
        for _ in 0..partition_count {
            let part_error = read_i16(&mut buf)?;
            let partition_index = read_i32(&mut buf)?;
            let leader_id = read_i32(&mut buf)?;

            let replica_count = read_i32(&mut buf)?;
            for _ in 0..replica_count {
                let _ = read_i32(&mut buf)?;
            }

            let isr_count = read_i32(&mut buf)?;
            for _ in 0..isr_count {
                let _ = read_i32(&mut buf)?;
            }

            partitions.push(PartitionInfo {
                partition_id: partition_index,
                leader_id,
                error_code: if topic_error != 0 {
                    topic_error
                } else {
                    part_error
                },
            });
        }
    }

    Ok(MetadataResponse {
        broker_count: broker_count.max(0) as usize,
        partitions,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PartitionProduceResponse {
    pub(super) partition_id: i32,
    pub(super) error_code: i16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ProduceResponse {
    pub(super) partitions: Vec<PartitionProduceResponse>,
}

pub(super) fn decode_produce_response(
    mut buf: &[u8],
    api_version: i16,
) -> Result<ProduceResponse, PluginError> {
    let _correlation_id = read_i32(&mut buf)?;

    let topic_count = read_i32(&mut buf)?;
    let mut partitions = Vec::new();

    for _ in 0..topic_count {
        skip_string(&mut buf)?;
        let partition_count = read_i32(&mut buf)?;

        for _ in 0..partition_count {
            let partition_id = read_i32(&mut buf)?;
            let error_code = read_i16(&mut buf)?;
            let _base_offset = read_i64(&mut buf)?;
            if api_version >= 2 {
                let _log_append_time = read_i64(&mut buf)?;
            }
            if api_version >= 5 {
                let _log_start_offset = read_i64(&mut buf)?;
            }
            if api_version >= 8 {
                let rec_err_count = read_i32(&mut buf)?;
                for _ in 0..rec_err_count {
                    let _batch_index = read_i32(&mut buf)?;
                    skip_nullable_string(&mut buf)?;
                }
                skip_nullable_string(&mut buf)?;
            }

            partitions.push(PartitionProduceResponse {
                partition_id,
                error_code,
            });
        }
    }

    Ok(ProduceResponse { partitions })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_framing() {
        let req = encode_metadata_request(42, "velda-test", "test-topic");
        assert!(req.len() > 4);
        let frame_len = i32::from_be_bytes([req[0], req[1], req[2], req[3]]) as usize;
        assert_eq!(frame_len, req.len() - 4);

        let mut resp = Vec::new();
        resp.extend_from_slice(&42i32.to_be_bytes());
        resp.extend_from_slice(&1i32.to_be_bytes());
        write_string(&mut resp, "test-topic");
        resp.extend_from_slice(&1i32.to_be_bytes());
        resp.extend_from_slice(&3i32.to_be_bytes());
        resp.extend_from_slice(&0i16.to_be_bytes());
        resp.extend_from_slice(&100i64.to_be_bytes());
        resp.extend_from_slice(&(-1i64).to_be_bytes());
        resp.extend_from_slice(&0i64.to_be_bytes());
        resp.extend_from_slice(&0i32.to_be_bytes());

        let decoded = decode_produce_response(&resp, API_VERSION_PRODUCE).unwrap();
        assert_eq!(decoded.partitions.len(), 1);
        assert_eq!(decoded.partitions[0].partition_id, 3);
        assert_eq!(decoded.partitions[0].error_code, 0);
    }
}
