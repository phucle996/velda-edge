mod bootstrap;
mod cache;
mod resolver;
mod server;
mod transport;

use std::borrow::Cow;

pub use bootstrap::{HostsFileSource, ResolvConfServerProvider};
pub use cache::{CacheLookup, DnsCache};
pub use resolver::{
    DnsAnswer, DnsResolverConfig, DnsResolverProvider, DnsTransport, SrvAnswer, SrvRecord,
};
pub use server::{DnsServer, DnsServerProvider, DnsServerTarget, StaticServerProvider};
pub use transport::{
    DEFAULT_DNS_PACKET_BUFFER_SIZE, SystemDnsTransport, UdpDnsTransport, build_query_packet,
    decode_name, parse_response_packet, parse_srv_response_packet, skip_name,
};

#[inline]
pub(crate) fn normalize_host<'a>(host: &'a str) -> Cow<'a, str> {
    if host.bytes().any(|b| b.is_ascii_uppercase()) {
        Cow::Owned(host.to_lowercase())
    } else {
        Cow::Borrowed(host)
    }
}
