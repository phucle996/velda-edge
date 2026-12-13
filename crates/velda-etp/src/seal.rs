use std::sync::atomic::{Ordering, compiler_fence};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::hmac;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};

use crate::config::EtpPoolSettings;
use crate::connect::EtpTlsConfig;
use crate::error::EtpError;

pub const EDGE_ENC_PREFIX: &str = "edge:v1:";
pub const ETP_ENC_PREFIX: &str = "etp:v1:";
const EDGE_SEAL_LABEL: &[u8] = b"velda:edge-seal:v1";
const EDGE_AAD_PREFIX: &str = "velda:edge-secret:v1:";
const ETP_BLOB_KEY_LABEL: &[u8] = b"velda:etp-blob-key:v1";
const ETP_BLOB_AAD_PREFIX: &str = "velda:etp-blob:v1:";
const ETP_WRAP_NAME_PREFIX: &str = "etp:";
const NONCE_LEN: usize = 12;

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct UnsealedEtpPayload {
    #[serde(default)]
    pub pool: EtpPoolSettings,
    #[serde(default)]
    pub tls: Option<EtpTlsConfig>,
    #[serde(default = "default_settings")]
    pub settings: serde_json::Value,
}

fn default_settings() -> serde_json::Value {
    serde_json::Value::Object(serde_json::Map::new())
}

#[inline(never)]
pub fn wipe_bytes(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        // SAFETY: `b` is a valid mutable reference inside `buf`.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    compiler_fence(Ordering::SeqCst);
}

fn derive_aead_key(secret: &[u8], label: &[u8]) -> Result<LessSafeKey, EtpError> {
    if secret.is_empty() {
        return Err(EtpError::Config("empty seal key material".into()));
    }
    let signing_key = hmac::Key::new(hmac::HMAC_SHA256, secret);
    let mut subkey = hmac::sign(&signing_key, label).as_ref().to_vec();
    let unbound = UnboundKey::new(&AES_256_GCM, &subkey)
        .map_err(|_| EtpError::Config("invalid AES-256-GCM key material".into()));
    wipe_bytes(&mut subkey);
    Ok(LessSafeKey::new(unbound?))
}

pub fn unwrap_etp_secret(
    edge_seal_key: Option<&str>,
    etp_id: &str,
    connection_key: &str,
    wrapped: &str,
) -> Result<Vec<u8>, EtpError> {
    let Some(encoded) = wrapped.strip_prefix(EDGE_ENC_PREFIX) else {
        return Err(EtpError::Config(format!(
            "ETP '{etp_id}' edge_wrapped_secret missing '{EDGE_ENC_PREFIX}' prefix"
        )));
    };
    let raw_key = edge_seal_key.map(str::trim).unwrap_or("");
    if raw_key.is_empty() {
        return Err(EtpError::Config(format!(
            "VELDA_EDGE_SEAL_KEY is required to unwrap sealed ETP '{etp_id}'"
        )));
    }
    let key = derive_aead_key(raw_key.as_bytes(), EDGE_SEAL_LABEL)?;
    let mut wire = URL_SAFE_NO_PAD
        .decode(encoded)
        .map_err(|e| EtpError::Config(format!("invalid base64 in wrapped ETP '{etp_id}': {e}")))?;
    if wire.len() < NONCE_LEN + AES_256_GCM.tag_len() {
        wipe_bytes(&mut wire);
        return Err(EtpError::Config(format!(
            "corrupted edge_wrapped_secret for ETP '{etp_id}'"
        )));
    }
    let mut nonce_bytes = [0u8; NONCE_LEN];
    nonce_bytes.copy_from_slice(&wire[..NONCE_LEN]);
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);
    let aad = format!("{EDGE_AAD_PREFIX}{ETP_WRAP_NAME_PREFIX}{etp_id}:{connection_key}");
    let plain_len =
        match key.open_in_place(nonce, Aad::from(aad.as_bytes()), &mut wire[NONCE_LEN..]) {
            Ok(p) => p.len(),
            Err(_) => {
                wipe_bytes(&mut wire);
                return Err(EtpError::Config(format!(
                    "failed to unwrap ETP '{etp_id}' secret with VELDA_EDGE_SEAL_KEY"
                )));
            }
        };
    let out = wire[NONCE_LEN..NONCE_LEN + plain_len].to_vec();
    wipe_bytes(&mut wire);
    Ok(out)
}

pub fn unseal_etp_blob(
    etp_id: &str,
    connection_key: &str,
    connection_secret: &[u8],
    sealed: &str,
) -> Result<UnsealedEtpPayload, EtpError> {
    let Some(encoded) = sealed.strip_prefix(ETP_ENC_PREFIX) else {
        return Err(EtpError::Config(format!(
            "ETP '{etp_id}' sealed_payload missing '{ETP_ENC_PREFIX}' prefix"
        )));
    };
    let key = derive_aead_key(connection_secret, ETP_BLOB_KEY_LABEL)?;
    let mut wire = URL_SAFE_NO_PAD
        .decode(encoded)
        .map_err(|e| EtpError::Config(format!("invalid base64 in ETP '{etp_id}' blob: {e}")))?;
    if wire.len() < NONCE_LEN + AES_256_GCM.tag_len() {
        wipe_bytes(&mut wire);
        return Err(EtpError::Config(format!(
            "corrupted sealed_payload for ETP '{etp_id}'"
        )));
    }
    let mut nonce_bytes = [0u8; NONCE_LEN];
    nonce_bytes.copy_from_slice(&wire[..NONCE_LEN]);
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);
    let aad = format!("{ETP_BLOB_AAD_PREFIX}{etp_id}:{connection_key}");
    let comp_len = match key.open_in_place(nonce, Aad::from(aad.as_bytes()), &mut wire[NONCE_LEN..])
    {
        Ok(p) => p.len(),
        Err(_) => {
            wipe_bytes(&mut wire);
            return Err(EtpError::Config(format!(
                "failed to authenticate sealed_payload for ETP '{etp_id}'"
            )));
        }
    };
    let decomp_res = zstd::stream::decode_all(&wire[NONCE_LEN..NONCE_LEN + comp_len]);
    wipe_bytes(&mut wire);
    let mut plain_json = decomp_res.map_err(|e| {
        EtpError::Config(format!(
            "failed to decompress sealed_payload for ETP '{etp_id}': {e}"
        ))
    })?;
    let parsed = serde_json::from_slice::<UnsealedEtpPayload>(&plain_json).map_err(|e| {
        EtpError::Config(format!(
            "failed to decode unsealed JSON for ETP '{etp_id}': {e}"
        ))
    });
    wipe_bytes(&mut plain_json);
    parsed
}

pub fn seal_etp_blob(
    etp_id: &str,
    connection_key: &str,
    connection_secret: &[u8],
    payload: &UnsealedEtpPayload,
) -> Result<String, EtpError> {
    let mut plain_json = serde_json::to_vec(payload)
        .map_err(|e| EtpError::Config(format!("serialize ETP payload: {e}")))?;
    let compressed = zstd::stream::encode_all(plain_json.as_slice(), 3)
        .map_err(|e| EtpError::Config(format!("compress ETP payload: {e}")))?;
    wipe_bytes(&mut plain_json);

    let key = derive_aead_key(connection_secret, ETP_BLOB_KEY_LABEL)?;
    let rng = SystemRandom::new();
    let mut nonce_bytes = [0u8; NONCE_LEN];
    rng.fill(&mut nonce_bytes)
        .map_err(|_| EtpError::Config("rng failure".into()))?;
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);
    let aad = format!("{ETP_BLOB_AAD_PREFIX}{etp_id}:{connection_key}");

    let mut wire = Vec::with_capacity(NONCE_LEN + compressed.len() + AES_256_GCM.tag_len());
    wire.extend_from_slice(&nonce_bytes);
    wire.extend_from_slice(&compressed);
    let tag = key
        .seal_in_place_separate_tag(nonce, Aad::from(aad.as_bytes()), &mut wire[NONCE_LEN..])
        .map_err(|_| EtpError::Config("seal ETP blob failed".into()))?;
    wire.extend_from_slice(tag.as_ref());
    Ok(format!("{ETP_ENC_PREFIX}{}", URL_SAFE_NO_PAD.encode(&wire)))
}

pub fn wrap_etp_secret(
    edge_seal_key: &str,
    etp_id: &str,
    connection_key: &str,
    connection_secret: &[u8],
) -> Result<String, EtpError> {
    let key = derive_aead_key(edge_seal_key.trim().as_bytes(), EDGE_SEAL_LABEL)?;
    let rng = SystemRandom::new();
    let mut nonce_bytes = [0u8; NONCE_LEN];
    rng.fill(&mut nonce_bytes)
        .map_err(|_| EtpError::Config("rng failure".into()))?;
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);
    let aad = format!("{EDGE_AAD_PREFIX}{ETP_WRAP_NAME_PREFIX}{etp_id}:{connection_key}");

    let mut wire = Vec::with_capacity(NONCE_LEN + connection_secret.len() + AES_256_GCM.tag_len());
    wire.extend_from_slice(&nonce_bytes);
    wire.extend_from_slice(connection_secret);
    let tag = key
        .seal_in_place_separate_tag(nonce, Aad::from(aad.as_bytes()), &mut wire[NONCE_LEN..])
        .map_err(|_| EtpError::Config("wrap ETP secret failed".into()))?;
    wire.extend_from_slice(tag.as_ref());
    Ok(format!(
        "{EDGE_ENC_PREFIX}{}",
        URL_SAFE_NO_PAD.encode(&wire)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_seal_roundtrip_and_aad_isolation() {
        let master = "test-edge-seal-key";
        let secret = b"ves_0123456789abcdef0123456789abcdef";
        let payload = UnsealedEtpPayload {
            pool: EtpPoolSettings::default(),
            tls: None,
            settings: serde_json::json!({"host": "10.0.0.5", "port": 5432, "password": "s3cr3t"}),
        };
        let blob = seal_etp_blob("users_pg", "vek_aaa", secret, &payload).unwrap();
        let wrapped = wrap_etp_secret(master, "users_pg", "vek_aaa", secret).unwrap();

        let unwrapped = unwrap_etp_secret(Some(master), "users_pg", "vek_aaa", &wrapped).unwrap();
        assert_eq!(unwrapped.as_slice(), secret);

        let opened = unseal_etp_blob("users_pg", "vek_aaa", &unwrapped, &blob).unwrap();
        assert_eq!(opened.settings["password"], "s3cr3t");

        // Swapped etp_id or connection_key must fail AEAD authentication.
        assert!(unseal_etp_blob("billing_pg", "vek_aaa", &unwrapped, &blob).is_err());
        assert!(unseal_etp_blob("users_pg", "vek_bbb", &unwrapped, &blob).is_err());
        assert!(unwrap_etp_secret(Some(master), "billing_pg", "vek_aaa", &wrapped).is_err());
    }
}
