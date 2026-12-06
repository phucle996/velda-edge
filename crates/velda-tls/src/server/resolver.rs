use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;

use crate::error::TlsError;

#[derive(Debug, Clone, Copy, Default)]
struct FastBuildHasher;

impl std::hash::BuildHasher for FastBuildHasher {
    type Hasher = FastHasher;

    #[inline(always)]
    fn build_hasher(&self) -> Self::Hasher {
        FastHasher {
            state: 0xcbf29ce484222325,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct FastHasher {
    state: u64,
}

impl std::hash::Hasher for FastHasher {
    #[inline(always)]
    fn finish(&self) -> u64 {
        let mut z = self.state.wrapping_add(0x9e3779b97f4a7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }

    #[inline(always)]
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.state = (self.state ^ (byte as u64)).wrapping_mul(0x100000001b3);
        }
    }

    #[inline(always)]
    fn write_u8(&mut self, i: u8) {
        self.state = (self.state ^ (i as u64)).wrapping_mul(0x100000001b3);
    }

    #[inline(always)]
    fn write_u16(&mut self, i: u16) {
        self.state = (self.state ^ (i as u64)).wrapping_mul(0x100000001b3);
    }

    #[inline(always)]
    fn write_u32(&mut self, i: u32) {
        self.state = (self.state ^ (i as u64)).wrapping_mul(0x100000001b3);
    }

    #[inline(always)]
    fn write_u64(&mut self, i: u64) {
        self.state = (self.state ^ i).wrapping_mul(0x100000001b3);
    }

    #[inline(always)]
    fn write_usize(&mut self, i: usize) {
        self.state = (self.state ^ (i as u64)).wrapping_mul(0x100000001b3);
    }
}

pub const WILDCARD_PREFIX: &str = "*.";

pub struct SniResolver {
    exact_matches: HashMap<String, Arc<CertifiedKey>, FastBuildHasher>,
    wildcard_matches: HashMap<String, Arc<CertifiedKey>, FastBuildHasher>,
    default_key: Option<Arc<CertifiedKey>>,
}

impl fmt::Debug for SniResolver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SniResolver")
            .field("exact_count", &self.exact_matches.len())
            .field("wildcard_count", &self.wildcard_matches.len())
            .field("has_default", &self.default_key.is_some())
            .finish()
    }
}

impl Default for SniResolver {
    fn default() -> Self {
        Self::new()
    }
}

impl SniResolver {
    pub fn new() -> Self {
        Self {
            exact_matches: HashMap::with_hasher(FastBuildHasher),
            wildcard_matches: HashMap::with_hasher(FastBuildHasher),
            default_key: None,
        }
    }

    pub fn add_certificate(
        &mut self,
        snis: &[String],
        certs: Vec<CertificateDer<'static>>,
        key: PrivateKeyDer<'static>,
    ) -> Result<(), TlsError> {
        let signing_key = rustls::crypto::aws_lc_rs::sign::any_supported_type(&key)
            .map_err(|e| TlsError::InvalidPrivateKey(e.to_string()))?;

        let certified_key = Arc::new(CertifiedKey::new(certs, signing_key));
        if self.default_key.is_none() {
            self.default_key = Some(certified_key.clone());
        }

        for sni in snis {
            let s = sni.trim();
            if s.is_empty() {
                continue;
            }
            if let Some(suffix) = s.strip_prefix(WILDCARD_PREFIX) {
                self.wildcard_matches
                    .insert(suffix.to_string(), certified_key.clone());
            } else {
                self.exact_matches
                    .insert(s.to_string(), certified_key.clone());
            }
        }

        Ok(())
    }

    pub fn lookup(&self, sni: &str) -> Option<Arc<CertifiedKey>> {
        let trimmed = sni.trim();
        if let Some(key) = self.exact_matches.get(trimmed) {
            return Some(key.clone());
        }
        let idx = trimmed.as_bytes().iter().position(|&b| b == b'.')?;
        self.wildcard_matches.get(&trimmed[idx + 1..]).cloned()
    }

    pub fn exact_len(&self) -> usize {
        self.exact_matches.len()
    }

    pub fn wildcard_len(&self) -> usize {
        self.wildcard_matches.len()
    }
}

impl ResolvesServerCert for SniResolver {
    fn resolve(&self, client_hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        match client_hello.server_name() {
            Some(server_name) => self.lookup(server_name),
            None => self.default_key.clone(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct SniConfigResolver {
    exact_configs: HashMap<String, Arc<rustls::ServerConfig>, FastBuildHasher>,
    wildcard_configs: HashMap<String, Arc<rustls::ServerConfig>, FastBuildHasher>,
    pub default_config: Arc<rustls::ServerConfig>,
}

impl SniConfigResolver {
    pub fn new(default_config: Arc<rustls::ServerConfig>) -> Self {
        Self {
            exact_configs: HashMap::with_hasher(FastBuildHasher),
            wildcard_configs: HashMap::with_hasher(FastBuildHasher),
            default_config,
        }
    }

    pub fn add_config(&mut self, snis: &[String], config: Arc<rustls::ServerConfig>) {
        for sni in snis {
            let s = sni.trim();
            if s.is_empty() {
                continue;
            }
            if let Some(suffix) = s.strip_prefix(WILDCARD_PREFIX) {
                self.wildcard_configs
                    .insert(suffix.to_string(), config.clone());
            } else {
                self.exact_configs.insert(s.to_string(), config.clone());
            }
        }
    }

    pub fn lookup(&self, sni: &str) -> Option<&Arc<rustls::ServerConfig>> {
        let trimmed = sni.trim();
        if let Some(cfg) = self.exact_configs.get(trimmed) {
            return Some(cfg);
        }
        let idx = trimmed.as_bytes().iter().position(|&b| b == b'.')?;
        self.wildcard_configs.get(&trimmed[idx + 1..])
    }

    pub fn resolve(&self, sni: Option<&str>) -> Arc<rustls::ServerConfig> {
        sni.and_then(|s| self.lookup(s))
            .unwrap_or(&self.default_config)
            .clone()
    }

    pub fn exact_len(&self) -> usize {
        self.exact_configs.len()
    }

    pub fn wildcard_len(&self) -> usize {
        self.wildcard_configs.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_config() -> Arc<rustls::ServerConfig> {
        Arc::new(
            rustls::ServerConfig::builder_with_provider(crate::version::hardware_crypto_provider())
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_cert_resolver(Arc::new(SniResolver::new())),
        )
    }

    #[test]
    fn config_resolver_case_sensitive() {
        let default_cfg = dummy_config();
        let mut resolver = SniConfigResolver::new(default_cfg.clone());

        let cfg1 = dummy_config();
        resolver.add_config(&["Api.Example.Com".to_string()], cfg1.clone());

        assert!(resolver.lookup("Api.Example.Com").is_some());
        assert!(resolver.lookup("api.example.com").is_none());
        assert!(resolver.lookup("API.EXAMPLE.COM").is_none());
        assert!(Arc::ptr_eq(
            &resolver.resolve(Some("Api.Example.Com")),
            &cfg1
        ));
        assert!(Arc::ptr_eq(
            &resolver.resolve(Some("api.example.com")),
            &default_cfg
        ));
    }
}
