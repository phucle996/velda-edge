use std::io::Read;
use std::path::Path;

use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use aws_lc_rs::agreement::{self, EphemeralPrivateKey, PrivateKey, UnparsedPublicKey, X25519};
use aws_lc_rs::digest::{SHA256, digest};
use aws_lc_rs::hkdf::{HKDF_SHA256, KeyType, Salt};
use aws_lc_rs::hmac;
use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD as B64_STD, URL_SAFE_NO_PAD as B64_URL};
use thiserror::Error;

pub const VSEAL_PREFIX: &str = "vseal:v1:";
pub const ENV_DP_SEAL_KEY_FILE: &str = "VELDA_DP_SEAL_KEY_FILE";
pub const ENV_DP_SEAL_KEY_PREV_FILES: &str = "VELDA_DP_SEAL_KEY_PREV_FILES";

const VSEAL_VERSION: u8 = 0x01;
const KEY_ID_LEN: usize = 8;
const X25519_KEY_LEN: usize = 32;
const NONCE_LEN: usize = 12;
const GCM_TAG_LEN: usize = 16;
const HEADER_LEN: usize = 1 + KEY_ID_LEN + X25519_KEY_LEN + NONCE_LEN;
const MIN_ENVELOPE_BYTES: usize = HEADER_LEN + GCM_TAG_LEN;
const MAX_DECOMPRESSED_BYTES: usize = 16 * 1024 * 1024;
const HKDF_INFO: &[u8] = b"velda:vseal:x25519-aes256gcm:v1";

const X25519_PKCS8_PREFIX: [u8; 16] = [
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x6e, 0x04, 0x22, 0x04, 0x20,
];
const X25519_SPKI_PREFIX: [u8; 12] = [
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x6e, 0x03, 0x21, 0x00,
];

#[derive(Debug, Error)]
pub enum SealError {
    #[error("invalid PEM encoding: {0}")]
    InvalidPem(String),
    #[error("invalid envelope: {0}")]
    InvalidEnvelope(String),
    #[error("key not found for key_id {0}")]
    KeyNotFound(String),
    #[error("crypto failure: {0}")]
    Crypto(String),
    #[error("io failure: {0}")]
    Io(#[from] std::io::Error),
}

struct Aes256KeyLen;
impl KeyType for Aes256KeyLen {
    fn len(&self) -> usize {
        32
    }
}

#[derive(Clone)]
pub struct PublicSealKey {
    pub raw: [u8; X25519_KEY_LEN],
    pub key_id: [u8; KEY_ID_LEN],
}

pub struct PrivateSealKey {
    private_key: PrivateKey,
    pub public_raw: [u8; X25519_KEY_LEN],
    pub key_id: [u8; KEY_ID_LEN],
}

pub struct SealKeyring {
    keys: Vec<PrivateSealKey>,
}

pub struct GeneratedKeypair {
    pub public_pem: String,
    pub private_pem: String,
    pub key_id_hex: String,
}

impl Drop for GeneratedKeypair {
    fn drop(&mut self) {
        // SAFETY: zeroize PEM private key bytes before drop.
        unsafe { wipe_bytes(self.private_pem.as_bytes_mut()) };
    }
}

#[inline]
pub fn is_sealed(value: &str) -> bool {
    value.starts_with(VSEAL_PREFIX)
}

#[inline]
pub fn aad_tls(id: &str) -> String {
    format!("velda:v1:tls:{id}")
}

#[inline]
pub fn aad_upstream(id: &str) -> String {
    format!("velda:v1:upstream:{id}")
}

#[inline]
pub fn aad_etp(id: &str) -> String {
    format!("velda:v1:etp:{id}")
}

#[inline]
pub fn aad_plugin(id: &str) -> String {
    format!("velda:v1:plugin:{id}")
}

#[inline]
pub fn aad_container(id: &str) -> String {
    format!("velda:v1:container:{id}")
}

#[inline]
pub fn aad_llm_upstream(id: &str) -> String {
    format!("velda:v1:llm_upstream:{id}")
}

pub fn wipe_bytes(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        // SAFETY: b points to valid, aligned, exclusively-owned memory within buf.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

pub fn key_id_for_public(pub_raw: &[u8; X25519_KEY_LEN]) -> [u8; KEY_ID_LEN] {
    let sum = digest(&SHA256, pub_raw);
    let mut id = [0u8; KEY_ID_LEN];
    id.copy_from_slice(&sum.as_ref()[..KEY_ID_LEN]);
    id
}

pub fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub fn hex_decode(hex: &str) -> Option<Vec<u8>> {
    let bytes = hex.as_bytes();
    let (pairs, rem) = bytes.as_chunks::<2>();
    if !rem.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(pairs.len());
    for pair in pairs {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Some(out)
}

#[inline]
fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn sign_vetp_hmac(
    secret: &[u8],
    version: u8,
    flags_le: &[u8; 2],
    conn_key: &[u8],
    ts_le: &[u8; 8],
    payload: &[u8],
) -> [u8; 32] {
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret);
    let mut ctx = hmac::Context::with_key(&key);
    ctx.update(&[version]);
    ctx.update(flags_le);
    ctx.update(&(conn_key.len() as u16).to_le_bytes());
    ctx.update(conn_key);
    ctx.update(ts_le);
    ctx.update(&(payload.len() as u32).to_le_bytes());
    ctx.update(payload);
    let tag = ctx.sign();
    let mut out = [0u8; 32];
    for (d, &s) in out.iter_mut().zip(tag.as_ref()) {
        *d = s;
    }
    out
}

pub fn verify_vetp_hmac(
    secret: &[u8],
    version: u8,
    flags_le: &[u8; 2],
    conn_key: &[u8],
    ts_le: &[u8; 8],
    payload: &[u8],
    sig: &[u8; 32],
) -> bool {
    let computed = sign_vetp_hmac(secret, version, flags_le, conn_key, ts_le, payload);
    let mut diff = 0u8;
    for i in 0..32 {
        diff |= computed[i] ^ sig[i];
    }
    diff == 0
}

pub fn generate_local_key_hex() -> Result<String, SealError> {
    let rng = SystemRandom::new();
    let mut raw = [0u8; 32];
    rng.fill(&mut raw)
        .map_err(|_| SealError::Crypto("failed to generate random local key".into()))?;
    let encoded = hex_encode(&raw);
    wipe_bytes(&mut raw);
    Ok(encoded)
}

pub fn generate_keypair_pem() -> Result<GeneratedKeypair, SealError> {
    let rng = SystemRandom::new();
    let mut seed = [0u8; X25519_KEY_LEN];
    rng.fill(&mut seed)
        .map_err(|_| SealError::Crypto("failed to generate X25519 seed".into()))?;
    let priv_key = PrivateKey::from_private_key(&X25519, &seed)
        .map_err(|_| SealError::Crypto("failed to init X25519 private key".into()))?;
    let pub_key = priv_key
        .compute_public_key()
        .map_err(|_| SealError::Crypto("failed to compute X25519 public key".into()))?;
    let mut pub_raw = [0u8; X25519_KEY_LEN];
    pub_raw.copy_from_slice(pub_key.as_ref());

    let mut pkcs8_der = Vec::with_capacity(X25519_PKCS8_PREFIX.len() + X25519_KEY_LEN);
    pkcs8_der.extend_from_slice(&X25519_PKCS8_PREFIX);
    pkcs8_der.extend_from_slice(&seed);
    wipe_bytes(&mut seed);
    let private_pem = encode_pem("PRIVATE KEY", &pkcs8_der);
    wipe_bytes(&mut pkcs8_der);

    let mut spki_der = Vec::with_capacity(X25519_SPKI_PREFIX.len() + X25519_KEY_LEN);
    spki_der.extend_from_slice(&X25519_SPKI_PREFIX);
    spki_der.extend_from_slice(&pub_raw);

    let key_id = key_id_for_public(&pub_raw);
    Ok(GeneratedKeypair {
        public_pem: encode_pem("PUBLIC KEY", &spki_der),
        private_pem,
        key_id_hex: hex_encode(&key_id),
    })
}

impl PublicSealKey {
    pub fn from_pem(pem: &str) -> Result<Self, SealError> {
        let der = decode_pem(pem, "PUBLIC KEY")?;
        if der.len() != X25519_SPKI_PREFIX.len() + X25519_KEY_LEN
            || der[..X25519_SPKI_PREFIX.len()] != X25519_SPKI_PREFIX
        {
            return Err(SealError::InvalidPem(
                "expected X25519 SPKI PUBLIC KEY PEM".into(),
            ));
        }
        let mut raw = [0u8; X25519_KEY_LEN];
        raw.copy_from_slice(&der[X25519_SPKI_PREFIX.len()..]);
        let key_id = key_id_for_public(&raw);
        Ok(Self { raw, key_id })
    }

    pub fn from_file(path: &Path) -> Result<Self, SealError> {
        let content = std::fs::read_to_string(path)?;
        Self::from_pem(&content)
    }

    pub fn seal(&self, plaintext: &[u8], aad: &[u8]) -> Result<String, SealError> {
        let rng = SystemRandom::new();
        let eph_priv = EphemeralPrivateKey::generate(&X25519, &rng)
            .map_err(|_| SealError::Crypto("failed to generate ephemeral X25519 key".into()))?;
        let eph_pub = eph_priv
            .compute_public_key()
            .map_err(|_| SealError::Crypto("failed to compute ephemeral public key".into()))?;
        let mut eph_pub_raw = [0u8; X25519_KEY_LEN];
        eph_pub_raw.copy_from_slice(eph_pub.as_ref());

        let peer = UnparsedPublicKey::new(&X25519, &self.raw);
        let mut aead_key = agreement::agree_ephemeral(
            eph_priv,
            peer,
            SealError::Crypto("X25519 key agreement failed".into()),
            |shared| derive_aead_key(shared, &eph_pub_raw, &self.raw),
        )?;

        let compressed = zstd::bulk::compress(plaintext, 3)
            .map_err(|e| SealError::Crypto(format!("zstd compress failed: {e}")))?;

        let mut nonce_bytes = [0u8; NONCE_LEN];
        if rng.fill(&mut nonce_bytes).is_err() {
            wipe_bytes(&mut aead_key);
            return Err(SealError::Crypto("failed to generate nonce".into()));
        }

        let unbound_res = UnboundKey::new(&AES_256_GCM, &aead_key);
        wipe_bytes(&mut aead_key);
        let unbound =
            unbound_res.map_err(|_| SealError::Crypto("failed to init AES-256-GCM key".into()))?;
        let key = LessSafeKey::new(unbound);

        let mut in_out = compressed;
        key.seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce_bytes),
            Aad::from(aad),
            &mut in_out,
        )
        .map_err(|_| SealError::Crypto("AES-256-GCM seal failed".into()))?;

        let mut wire = Vec::with_capacity(HEADER_LEN + in_out.len());
        wire.push(VSEAL_VERSION);
        wire.extend_from_slice(&self.key_id);
        wire.extend_from_slice(&eph_pub_raw);
        wire.extend_from_slice(&nonce_bytes);
        wire.extend_from_slice(&in_out);

        Ok(format!("{VSEAL_PREFIX}{}", B64_URL.encode(&wire)))
    }
}

impl PrivateSealKey {
    pub fn from_pem(pem: &str) -> Result<Self, SealError> {
        let mut der = decode_pem(pem, "PRIVATE KEY")?;
        let res = Self::from_pkcs8_der(&der);
        wipe_bytes(&mut der);
        res
    }

    pub fn from_pkcs8_der(der: &[u8]) -> Result<Self, SealError> {
        let priv_key = if der.len() == X25519_PKCS8_PREFIX.len() + X25519_KEY_LEN
            && der[..X25519_PKCS8_PREFIX.len()] == X25519_PKCS8_PREFIX
        {
            PrivateKey::from_private_key(&X25519, &der[X25519_PKCS8_PREFIX.len()..])
                .map_err(|_| SealError::InvalidPem("invalid X25519 private key bytes".into()))?
        } else {
            PrivateKey::from_private_key_der(&X25519, der).map_err(|_| {
                SealError::InvalidPem("expected X25519 PKCS#8 PRIVATE KEY PEM".into())
            })?
        };
        let pub_key = priv_key
            .compute_public_key()
            .map_err(|_| SealError::Crypto("failed to derive X25519 public key".into()))?;
        let mut public_raw = [0u8; X25519_KEY_LEN];
        public_raw.copy_from_slice(pub_key.as_ref());
        let key_id = key_id_for_public(&public_raw);
        Ok(Self {
            private_key: priv_key,
            public_raw,
            key_id,
        })
    }

    pub fn from_file(path: &Path) -> Result<Self, SealError> {
        let mut content = std::fs::read_to_string(path)?;
        let res = Self::from_pem(&content);
        // SAFETY: zeroize the raw PEM text buffer before freeing.
        unsafe { wipe_bytes(content.as_bytes_mut()) };
        res
    }

    pub fn public_key(&self) -> PublicSealKey {
        PublicSealKey {
            raw: self.public_raw,
            key_id: self.key_id,
        }
    }

    pub fn unseal(&self, envelope: &str, aad: &[u8]) -> Result<Vec<u8>, SealError> {
        let wire = decode_envelope_wire(envelope)?;
        let header_key_id = &wire[1..1 + KEY_ID_LEN];
        if header_key_id != self.key_id {
            return Err(SealError::KeyNotFound(hex_encode(header_key_id)));
        }
        self.unseal_wire(&wire, aad)
    }

    fn unseal_wire(&self, wire: &[u8], aad: &[u8]) -> Result<Vec<u8>, SealError> {
        let mut eph_pub_raw = [0u8; X25519_KEY_LEN];
        eph_pub_raw.copy_from_slice(&wire[1 + KEY_ID_LEN..1 + KEY_ID_LEN + X25519_KEY_LEN]);
        let mut nonce_bytes = [0u8; NONCE_LEN];
        nonce_bytes.copy_from_slice(&wire[1 + KEY_ID_LEN + X25519_KEY_LEN..HEADER_LEN]);

        let peer = UnparsedPublicKey::new(&X25519, &eph_pub_raw);
        let mut aead_key = agreement::agree(
            &self.private_key,
            peer,
            SealError::Crypto("X25519 key agreement failed".into()),
            |shared| derive_aead_key(shared, &eph_pub_raw, &self.public_raw),
        )?;

        let unbound_res = UnboundKey::new(&AES_256_GCM, &aead_key);
        wipe_bytes(&mut aead_key);
        let unbound =
            unbound_res.map_err(|_| SealError::Crypto("failed to init AES-256-GCM key".into()))?;
        let key = LessSafeKey::new(unbound);

        let mut buf = wire[HEADER_LEN..].to_vec();
        let dec_res = (|| -> Result<Vec<u8>, SealError> {
            let compressed: &[u8] = key
                .open_in_place(
                    Nonce::assume_unique_for_key(nonce_bytes),
                    Aad::from(aad),
                    &mut buf,
                )
                .map_err(|_| SealError::Crypto("AES-256-GCM authentication failed".into()))?;

            let mut decoder = zstd::stream::Decoder::new(compressed)
                .map_err(|e| SealError::InvalidEnvelope(format!("invalid zstd stream: {e}")))?;
            let mut plain = Vec::new();
            let mut limited = (&mut decoder).take((MAX_DECOMPRESSED_BYTES + 1) as u64);
            limited
                .read_to_end(&mut plain)
                .map_err(|e| SealError::InvalidEnvelope(format!("zstd decompress failed: {e}")))?;
            drop(decoder);
            if plain.len() > MAX_DECOMPRESSED_BYTES {
                wipe_bytes(&mut plain);
                return Err(SealError::InvalidEnvelope(
                    "decompressed payload exceeds 16 MiB limit".into(),
                ));
            }
            Ok(plain)
        })();
        wipe_bytes(&mut buf);
        dec_res
    }
}

impl SealKeyring {
    pub fn empty() -> Self {
        Self { keys: Vec::new() }
    }

    pub fn from_keys(keys: Vec<PrivateSealKey>) -> Self {
        Self { keys }
    }

    pub fn from_env() -> Result<Self, SealError> {
        let mut keys = Vec::new();
        if let Ok(primary) = std::env::var(ENV_DP_SEAL_KEY_FILE) {
            let trimmed = primary.trim();
            if !trimmed.is_empty() {
                keys.push(PrivateSealKey::from_file(Path::new(trimmed))?);
            }
        }
        if let Ok(prev_list) = std::env::var(ENV_DP_SEAL_KEY_PREV_FILES) {
            for part in prev_list.split(',') {
                let trimmed = part.trim();
                if !trimmed.is_empty() {
                    keys.push(PrivateSealKey::from_file(Path::new(trimmed))?);
                }
            }
        }
        Ok(Self { keys })
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn unseal(&self, envelope: &str, aad: &[u8]) -> Result<Vec<u8>, SealError> {
        let wire = decode_envelope_wire(envelope)?;
        let header_key_id = &wire[1..1 + KEY_ID_LEN];
        let Some(key) = self.keys.iter().find(|k| k.key_id == header_key_id) else {
            if self.keys.is_empty() {
                return Err(SealError::KeyNotFound(format!(
                    "{} (set {ENV_DP_SEAL_KEY_FILE})",
                    hex_encode(header_key_id)
                )));
            }
            return Err(SealError::KeyNotFound(hex_encode(header_key_id)));
        };
        key.unseal_wire(&wire, aad)
    }

    pub fn unseal_string(&self, value: &str, aad: &[u8]) -> Result<String, SealError> {
        if !is_sealed(value) {
            return Ok(value.to_string());
        }
        let plain = self.unseal(value, aad)?;
        match String::from_utf8(plain) {
            Ok(s) => Ok(s),
            Err(e) => {
                let mut bytes = e.into_bytes();
                wipe_bytes(&mut bytes);
                Err(SealError::InvalidEnvelope(
                    "unsealed payload is not valid UTF-8".into(),
                ))
            }
        }
    }

    pub fn unseal_json_in_place(
        &self,
        val: &mut serde_json::Value,
        aad: &[u8],
    ) -> Result<(), SealError> {
        match val {
            serde_json::Value::String(s) => {
                if is_sealed(s) {
                    *s = self.unseal_string(s, aad)?;
                }
            }
            serde_json::Value::Array(arr) => {
                for item in arr {
                    self.unseal_json_in_place(item, aad)?;
                }
            }
            serde_json::Value::Object(map) => {
                for (_, v) in map.iter_mut() {
                    self.unseal_json_in_place(v, aad)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

pub fn validate_envelope_format(envelope: &str) -> Result<[u8; KEY_ID_LEN], SealError> {
    let wire = decode_envelope_wire(envelope)?;
    let mut key_id = [0u8; KEY_ID_LEN];
    key_id.copy_from_slice(&wire[1..1 + KEY_ID_LEN]);
    Ok(key_id)
}

fn decode_envelope_wire(envelope: &str) -> Result<Vec<u8>, SealError> {
    let Some(encoded) = envelope.strip_prefix(VSEAL_PREFIX) else {
        return Err(SealError::InvalidEnvelope(format!(
            "missing '{VSEAL_PREFIX}' prefix"
        )));
    };
    let wire = B64_URL
        .decode(encoded.as_bytes())
        .map_err(|e| SealError::InvalidEnvelope(format!("invalid base64url: {e}")))?;
    if wire.len() < MIN_ENVELOPE_BYTES {
        return Err(SealError::InvalidEnvelope("envelope too short".into()));
    }
    if wire[0] != VSEAL_VERSION {
        return Err(SealError::InvalidEnvelope(format!(
            "unsupported envelope version {}",
            wire[0]
        )));
    }
    Ok(wire)
}

fn derive_aead_key(
    shared: &[u8],
    eph_pub: &[u8; X25519_KEY_LEN],
    recipient_pub: &[u8; X25519_KEY_LEN],
) -> Result<[u8; 32], SealError> {
    let mut salt_bytes = [0u8; X25519_KEY_LEN * 2];
    salt_bytes[..X25519_KEY_LEN].copy_from_slice(eph_pub);
    salt_bytes[X25519_KEY_LEN..].copy_from_slice(recipient_pub);
    let salt = Salt::new(HKDF_SHA256, &salt_bytes);
    let prk = salt.extract(shared);
    let info = [HKDF_INFO];
    let okm = prk
        .expand(&info, Aes256KeyLen)
        .map_err(|_| SealError::Crypto("HKDF expand failed".into()))?;
    let mut out = [0u8; 32];
    okm.fill(&mut out)
        .map_err(|_| SealError::Crypto("HKDF fill failed".into()))?;
    Ok(out)
}

fn encode_pem(label: &str, der: &[u8]) -> String {
    let b64 = B64_STD.encode(der);
    let mut out = String::with_capacity(b64.len() + label.len() * 2 + 48);
    out.push_str("-----BEGIN ");
    out.push_str(label);
    out.push_str("-----\n");
    for chunk in b64.as_bytes().chunks(64) {
        if let Ok(line) = std::str::from_utf8(chunk) {
            out.push_str(line);
            out.push('\n');
        }
    }
    out.push_str("-----END ");
    out.push_str(label);
    out.push_str("-----\n");
    out
}

fn decode_pem(pem: &str, expected_label: &str) -> Result<Vec<u8>, SealError> {
    let begin = format!("-----BEGIN {expected_label}-----");
    let end = format!("-----END {expected_label}-----");
    let mut in_block = false;
    let mut b64 = String::new();
    for raw_line in pem.lines() {
        let line = raw_line.trim();
        if line == begin {
            in_block = true;
            continue;
        }
        if line == end {
            if !in_block {
                // SAFETY: zeroize temporary base64 buffer on error path.
                unsafe { wipe_bytes(b64.as_bytes_mut()) };
                return Err(SealError::InvalidPem("unexpected END marker".into()));
            }
            let res = B64_STD
                .decode(b64.as_bytes())
                .map_err(|e| SealError::InvalidPem(format!("invalid PEM base64: {e}")));
            // SAFETY: zeroize temporary base64 buffer containing potential private key text.
            unsafe { wipe_bytes(b64.as_bytes_mut()) };
            return res;
        }
        if in_block {
            b64.push_str(line);
        }
    }
    // SAFETY: zeroize temporary base64 buffer on missing END marker.
    unsafe { wipe_bytes(b64.as_bytes_mut()) };
    Err(SealError::InvalidPem(format!(
        "missing PEM block for '{expected_label}'"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_unseal_roundtrip_and_rotation() {
        let kp1 = generate_keypair_pem().unwrap();
        let kp2 = generate_keypair_pem().unwrap();
        let pub1 = PublicSealKey::from_pem(&kp1.public_pem).unwrap();
        let priv1 = PrivateSealKey::from_pem(&kp1.private_pem).unwrap();
        let priv2 = PrivateSealKey::from_pem(&kp2.private_pem).unwrap();

        let aad = aad_etp("pg-prod");
        let sealed = pub1.seal(b"super-secret-password", aad.as_bytes()).unwrap();
        assert!(is_sealed(&sealed));
        assert_eq!(validate_envelope_format(&sealed).unwrap(), pub1.key_id);

        let ring = SealKeyring::from_keys(vec![priv2, priv1]);
        let opened = ring.unseal(&sealed, aad.as_bytes()).unwrap();
        assert_eq!(opened, b"super-secret-password");

        assert!(
            ring.unseal(&sealed, aad_etp("other-etp").as_bytes())
                .is_err()
        );

        let pub2 = PublicSealKey::from_pem(&kp2.public_pem).unwrap();
        let sealed2 = pub2
            .seal(b"new-key-secret", aad_tls("main").as_bytes())
            .unwrap();
        assert_eq!(
            ring.unseal_string(&sealed2, aad_tls("main").as_bytes())
                .unwrap(),
            "new-key-secret"
        );
    }
}
