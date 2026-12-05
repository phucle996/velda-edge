use std::ops::{Deref, DerefMut};

use crate::error::{Result, XdpError};
use crate::pool::XdpSlabLease;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UdpHeader {
    pub src_port: u16,
    pub dst_port: u16,
    pub length: u16,
    pub checksum: u16,
}

pub struct XdpDatagram {
    pub src_ip: u128,
    pub src_port_be: u16,
    pub dst_ip: u128,
    pub dst_port_be: u16,
    pub lease: XdpSlabLease,
    pub payload_offset: usize,
    pub payload_len: usize,
}

impl XdpDatagram {
    pub fn new(
        src_ip: u128,
        src_port_be: u16,
        dst_ip: u128,
        dst_port_be: u16,
        lease: XdpSlabLease,
        payload_offset: usize,
        payload_len: usize,
    ) -> Self {
        Self {
            src_ip,
            src_port_be,
            dst_ip,
            dst_port_be,
            lease,
            payload_offset,
            payload_len,
        }
    }

    #[inline]
    pub fn payload(&self) -> &[u8] {
        &self.lease.payload()[self.payload_offset..self.payload_offset + self.payload_len]
    }

    #[inline]
    pub fn payload_mut(&mut self) -> &mut [u8] {
        &mut self.lease.payload_mut()[self.payload_offset..self.payload_offset + self.payload_len]
    }
}

impl Deref for XdpDatagram {
    type Target = [u8];

    #[inline]
    fn deref(&self) -> &Self::Target {
        self.payload()
    }
}

impl DerefMut for XdpDatagram {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.payload_mut()
    }
}

pub fn parse_udp_header(data: &[u8]) -> Result<(UdpHeader, &[u8])> {
    if data.len() < 8 {
        return Err(XdpError::PacketTruncated {
            protocol: "UDP",
            len: data.len(),
            min_expected: 8,
        });
    }

    let length = u16::from_be_bytes([data[4], data[5]]);
    if (length as usize) < 8 {
        return Err(XdpError::PacketTruncated {
            protocol: "UDP (Length field < 8 bytes)",
            len: length as usize,
            min_expected: 8,
        });
    }

    let header = UdpHeader {
        src_port: u16::from_be_bytes([data[0], data[1]]),
        dst_port: u16::from_be_bytes([data[2], data[3]]),
        length,
        checksum: u16::from_be_bytes([data[6], data[7]]),
    };

    let payload_len = ((length as usize) - 8).min(data.len() - 8);
    Ok((header, &data[8..8 + payload_len]))
}

pub fn parse_inbound_datagram(
    src_ip: u128,
    dst_ip: u128,
    l3_offset: usize,
    mut lease: XdpSlabLease,
) -> Result<XdpDatagram> {
    let raw = lease.payload();
    if raw.len() < l3_offset + 8 {
        return Err(XdpError::PacketTruncated {
            protocol: "UDP Inbound",
            len: raw.len(),
            min_expected: l3_offset + 8,
        });
    }

    let (header, _) = parse_udp_header(&raw[l3_offset..])?;

    let payload_offset = l3_offset + 8;
    let payload_len = ((header.length as usize) - 8).min(raw.len() - payload_offset);

    lease.set_payload_len(payload_offset + payload_len);

    Ok(XdpDatagram::new(
        src_ip,
        header.src_port.to_be(),
        dst_ip,
        header.dst_port.to_be(),
        lease,
        payload_offset,
        payload_len,
    ))
}
