use std::collections::BTreeMap;
use std::sync::atomic::{Ordering, compiler_fence};

use crate::error::ContainerError;

#[inline(never)]
pub fn wipe_bytes(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        // SAFETY: `b` is a valid mutable reference to an element in `buf`.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    compiler_fence(Ordering::SeqCst);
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
        keyring: Option<&velda_seal::SealKeyring>,
        aad: &[u8],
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
                v.as_bytes().to_vec()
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
    use super::*;

    #[test]
    fn baked_env_table_layout() {
        let mut env = BTreeMap::new();
        env.insert("APP_ENV".to_string(), "prod".to_string());
        env.insert("API_KEY".to_string(), "s3cr3t".to_string());

        let table = BakedEnvTable::build(&env, None, b"").unwrap();
        let raw = table.as_bytes();
        assert_eq!(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]), 2);
        assert!(raw.windows(4).any(|w| w == b"prod"));
        assert!(raw.windows(6).any(|w| w == b"s3cr3t"));
    }
}
