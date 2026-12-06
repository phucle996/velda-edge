use serde::{Deserialize, Serialize};
use velda_core::ja4_fingerprint_id;

use crate::error::PluginError;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Ja4FilterConfig {
    #[serde(default)]
    pub deny: Vec<String>,
}

pub(crate) fn parse_ja4_entry(raw: &str) -> Result<u64, PluginError> {
    let s = raw.trim();
    if s.is_empty() {
        return Err(PluginError::Config(
            "ja4_filter 'deny' entries must not be empty".to_string(),
        ));
    }

    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        if hex.is_empty() || hex.len() > 16 {
            return Err(PluginError::Config(format!(
                "ja4_filter invalid 64-bit hex fingerprint '{s}'"
            )));
        }
        let val = u64::from_str_radix(hex, 16).map_err(|_| {
            PluginError::Config(format!("ja4_filter invalid 64-bit hex fingerprint '{s}'"))
        })?;
        if val == 0 {
            return Err(PluginError::Config(
                "ja4_filter fingerprint ID cannot be 0 (reserved sentinel)".to_string(),
            ));
        }
        return Ok(val);
    }

    let bytes = s.as_bytes();
    if bytes.len() != 36 || bytes[10] != b'_' || bytes[23] != b'_' {
        return Err(PluginError::Config(format!(
            "ja4_filter invalid JA4 string '{s}': expected 36-char '<ja4_a>_<ja4_b>_<ja4_c>' or '0x<hex>'"
        )));
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
    {
        return Err(PluginError::Config(format!(
            "ja4_filter invalid characters in JA4 string '{s}'"
        )));
    }

    Ok(ja4_fingerprint_id(s))
}

impl Ja4FilterConfig {
    pub(super) fn compile_deny_ids(&self) -> Result<Box<[u64]>, PluginError> {
        let mut ids = Vec::with_capacity(self.deny.len());
        for entry in &self.deny {
            ids.push(parse_ja4_entry(entry)?);
        }
        ids.sort_unstable();
        ids.dedup();
        Ok(ids.into_boxed_slice())
    }
}
