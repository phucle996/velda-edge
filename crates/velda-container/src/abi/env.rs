use std::collections::BTreeMap;
use std::sync::atomic::{Ordering, compiler_fence};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::hmac;

use crate::error::ContainerError;

pub const EDGE_ENC_PREFIX: &str = "edge:v1:";
const EDGE_SEAL_LABEL: &[u8] = b"velda:edge-seal:v1";
const EDGE_AAD_PREFIX: &str = "velda:edge-secret:v1:";
const NONCE_LEN: usize = 12;

#[inline(never)]
pub fn wipe_bytes(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        // SAFETY: `b` is a valid mutable reference to an element in `buf`.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    compiler_fence(Ordering::SeqCst);
}

fn derive_edge_key(raw_key: &str) -> Result<LessSafeKey, ContainerError> {
    let trimmed = raw_key.trim();
    if trimmed.is_empty() {
        return Err(ContainerError::Config(
            "VELDA_EDGE_SEAL_KEY is required to unseal edge:v1 container secrets".into(),
        ));
    }
    let signing_key = hmac::Key::new(hmac::HMAC_SHA256, trimmed.as_bytes());
    let mut subkey = hmac::sign(&signing_key, EDGE_SEAL_LABEL).as_ref().to_vec();
    let unbound = UnboundKey::new(&AES_256_GCM, &subkey)
        .map_err(|_| ContainerError::Config("invalid AES-256-GCM key material".into()));
    wipe_bytes(&mut subkey);
    Ok(LessSafeKey::new(unbound?))
}

pub fn unseal_edge_secret(
    raw_key: Option<&str>,
    name: &str,
    stored: &str,
) -> Result<Vec<u8>, ContainerError> {
    let Some(encoded) = stored.strip_prefix(EDGE_ENC_PREFIX) else {
        return Ok(stored.as_bytes().to_vec());
    };
    let key_str = raw_key.unwrap_or("");
    let key = derive_edge_key(key_str)?;
    let mut wire = URL_SAFE_NO_PAD
        .decode(encoded)
        .map_err(|e| ContainerError::Config(format!("invalid base64 in secret '{name}': {e}")))?;
    if wire.len() < NONCE_LEN + AES_256_GCM.tag_len() {
        wipe_bytes(&mut wire);
        return Err(ContainerError::Config(format!(
            "corrupted edge-sealed secret '{name}'"
        )));
    }
    let mut nonce_bytes = [0u8; NONCE_LEN];
    nonce_bytes.copy_from_slice(&wire[..NONCE_LEN]);
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);
    let aad_str = format!("{EDGE_AAD_PREFIX}{name}");
    let open_res = key.open_in_place(nonce, Aad::from(aad_str.as_bytes()), &mut wire[NONCE_LEN..]);
    let plain_len = match open_res {
        Ok(plain) => plain.len(),
        Err(_) => {
            wipe_bytes(&mut wire);
            return Err(ContainerError::Config(format!(
                "failed to authenticate edge-sealed secret '{name}' with VELDA_EDGE_SEAL_KEY"
            )));
        }
    };
    let out = wire[NONCE_LEN..NONCE_LEN + plain_len].to_vec();
    wipe_bytes(&mut wire);
    Ok(out)
}

pub struct BakedEnvTable {
    bytes: Vec<u8>,
}

impl BakedEnvTable {
    pub fn empty() -> Self {
        Self { bytes: Vec::new() }
    }

    pub fn build(
        env: &BTreeMap<String, String>,
        edge_seal_key: Option<&str>,
    ) -> Result<Self, ContainerError> {
        Self::build_with_keyring(env, None, b"", edge_seal_key)
    }

    pub fn build_with_keyring(
        env: &BTreeMap<String, String>,
        keyring: Option<&velda_seal::SealKeyring>,
        aad: &[u8],
        edge_seal_key: Option<&str>,
    ) -> Result<Self, ContainerError> {
        let total_entries = env.len();
        if total_entries == 0 {
            return Ok(Self::empty());
        }

        let mut resolved: Vec<(&str, Vec<u8>)> = Vec::with_capacity(total_entries);
        let mut pool_bytes = 0usize;

        for (k, v) in env {
            if k.is_empty() || k.len() > u16::MAX as usize {
                return Err(ContainerError::Config(format!("invalid env key '{k}'")));
            }
            let plain = if velda_seal::is_sealed(v) {
                let ring = keyring.ok_or_else(|| {
                    ContainerError::Config(format!(
                        "VELDA_DP_SEAL_KEY_FILE is required to unseal vseal:v1 env secret '{k}'"
                    ))
                })?;
                ring.unseal(v, aad).map_err(|e| {
                    ContainerError::Config(format!("failed to unseal vseal:v1 env '{k}': {e}"))
                })?
            } else {
                unseal_edge_secret(edge_seal_key, k, v)?
            };
            pool_bytes += k.len() + plain.len();
            resolved.push((k.as_str(), plain));
        }

        let header_bytes = 4 + total_entries * 16;
        let mut bytes = vec![0u8; header_bytes + pool_bytes];
        bytes[0..4].copy_from_slice(&(total_entries as u32).to_le_bytes());

        let mut cursor = header_bytes;
        for (idx, (k, mut val)) in resolved.into_iter().enumerate() {
            let kb = k.as_bytes();
            let name_off = cursor as u32;
            bytes[cursor..cursor + kb.len()].copy_from_slice(kb);
            cursor += kb.len();

            let val_off = cursor as u32;
            bytes[cursor..cursor + val.len()].copy_from_slice(&val);
            cursor += val.len();

            let entry_off = 4 + idx * 16;
            bytes[entry_off..entry_off + 4].copy_from_slice(&(kb.len() as u32).to_le_bytes());
            bytes[entry_off + 4..entry_off + 8].copy_from_slice(&(val.len() as u32).to_le_bytes());
            bytes[entry_off + 8..entry_off + 12].copy_from_slice(&name_off.to_le_bytes());
            bytes[entry_off + 12..entry_off + 16].copy_from_slice(&val_off.to_le_bytes());

            wipe_bytes(&mut val);
        }

        Ok(Self { bytes })
    }

    #[inline(always)]
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }
}

impl Drop for BakedEnvTable {
    fn drop(&mut self) {
        wipe_bytes(&mut self.bytes);
    }
}

#[cfg(test)]
mod tests {
    use ring::rand::{SecureRandom, SystemRandom};

    use super::*;

    fn seal_edge_secret(raw_key: &str, name: &str, plain: &[u8]) -> Result<String, ContainerError> {
        let key = derive_edge_key(raw_key)?;
        let mut nonce_bytes = [0u8; NONCE_LEN];
        SystemRandom::new()
            .fill(&mut nonce_bytes)
            .map_err(|_| ContainerError::Config("CSPRNG failure sealing edge secret".into()))?;
        let nonce = Nonce::assume_unique_for_key(nonce_bytes);
        let aad_str = format!("{EDGE_AAD_PREFIX}{name}");
        let mut in_out = plain.to_vec();
        key.seal_in_place_append_tag(nonce, Aad::from(aad_str.as_bytes()), &mut in_out)
            .map_err(|_| ContainerError::Config("AES-256-GCM seal failed".into()))?;
        let mut wire = Vec::with_capacity(NONCE_LEN + in_out.len());
        wire.extend_from_slice(&nonce_bytes);
        wire.extend_from_slice(&in_out);
        Ok(format!("{EDGE_ENC_PREFIX}{}", URL_SAFE_NO_PAD.encode(wire)))
    }

    #[test]
    fn seal_roundtrip_and_aad() {
        let key = "edge-seal-master-key";
        let sealed = seal_edge_secret(key, "STRIPE_KEY", b"sk_live_12345").unwrap();
        assert!(sealed.starts_with(EDGE_ENC_PREFIX));

        let plain = unseal_edge_secret(Some(key), "STRIPE_KEY", &sealed).unwrap();
        assert_eq!(plain, b"sk_live_12345");

        assert!(unseal_edge_secret(Some(key), "OTHER_KEY", &sealed).is_err());
        assert!(unseal_edge_secret(None, "STRIPE_KEY", &sealed).is_err());
    }

    #[test]
    fn baked_env_table_layout() {
        let mut env = BTreeMap::new();
        env.insert("APP_ENV".to_string(), "prod".to_string());
        let sealed = seal_edge_secret("k", "API_KEY", b"s3cr3t").unwrap();
        env.insert("API_KEY".to_string(), sealed);

        let table = BakedEnvTable::build(&env, Some("k")).unwrap();
        let raw = table.as_bytes();
        assert_eq!(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]), 2);
        assert!(raw.windows(4).any(|w| w == b"prod"));
        assert!(raw.windows(6).any(|w| w == b"s3cr3t"));
    }
}
