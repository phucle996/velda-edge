pub mod decimal;
pub mod ip;
pub mod method;
pub mod pipe;
pub mod protocol;
pub mod state_machine;
pub mod user_agent;

pub use ip::{
    encode_ip_u128, encode_ipv4_u128, encode_upstream_ip_u32, fast_write_ip, format_ip_bytes,
    is_ipv4_mapped_u128, parse_ip_u128, parse_ipv4_bytes, parse_ipv6_u128,
};
pub use method::{HTTP_METHOD_NAMES, HttpMethod};
pub use pipe::{PIPE_NAMES, PipeKind};
pub use protocol::{WIRE_PROTOCOL_FAMILIES, WIRE_PROTOCOL_NAMES, WireProtocol};
pub use state_machine::{REASON_NAMES, REASON_SPECS, Reason, ReasonSpec};
pub use user_agent::{UA_FAMILY_NAMES, UA_OS_NAMES, UaFamily, UaOs, classify_user_agent};

const _: () = assert!(std::mem::size_of::<PipeKind>() == 1);
const _: () = assert!(std::mem::size_of::<HttpMethod>() == 1);
const _: () = assert!(std::mem::size_of::<WireProtocol>() == 1);
const _: () = assert!(std::mem::size_of::<Reason>() == 1);
const _: () = assert!(std::mem::size_of::<UaFamily>() == 1);
const _: () = assert!(std::mem::size_of::<UaOs>() == 1);

const TOTAL_LUT_BYTES: usize = (PipeKind::COUNT
    + HttpMethod::COUNT
    + WireProtocol::COUNT
    + Reason::COUNT
    + UaFamily::COUNT
    + UaOs::COUNT)
    * std::mem::size_of::<&str>();

const _: () = assert!(TOTAL_LUT_BYTES < 4096);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l1_footprint() {
        assert_eq!(
            TOTAL_LUT_BYTES,
            (PipeKind::COUNT
                + HttpMethod::COUNT
                + WireProtocol::COUNT
                + Reason::COUNT
                + UaFamily::COUNT
                + UaOs::COUNT)
                * 16
        );
    }
}
