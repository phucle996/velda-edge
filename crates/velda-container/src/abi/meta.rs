use crate::error::ContainerError;

pub const VELDA_META_SECTION: &str = "velda_meta";
pub const VELDA_META_MAGIC: [u8; 4] = *b"VLDM";
pub const VELDA_ABI_VERSION: u8 = 1;
pub const MAX_HEADER_CLONE_BYTES: u32 = 65_536;
pub const MAX_BODY_CLONE_BYTES: u32 = 10_485_760;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum HeaderMode {
    None = 0,
    Ref = 1,
    RefMut = 2,
    Clone = 3,
    CloneMut = 4,
}

impl HeaderMode {
    #[inline(always)]
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::None),
            1 => Some(Self::Ref),
            2 => Some(Self::RefMut),
            3 => Some(Self::Clone),
            4 => Some(Self::CloneMut),
            _ => None,
        }
    }

    #[inline(always)]
    pub const fn is_clone(self) -> bool {
        matches!(self, Self::Clone | Self::CloneMut)
    }

    #[inline(always)]
    pub const fn is_mut(self) -> bool {
        matches!(self, Self::RefMut | Self::CloneMut)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum BodyMode {
    None = 0,
    Clone = 1,
    CloneMut = 2,
}

impl BodyMode {
    #[inline(always)]
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::None),
            1 => Some(Self::Clone),
            2 => Some(Self::CloneMut),
            _ => None,
        }
    }

    #[inline(always)]
    pub const fn is_clone(self) -> bool {
        matches!(self, Self::Clone | Self::CloneMut)
    }

    #[inline(always)]
    pub const fn is_mut(self) -> bool {
        matches!(self, Self::CloneMut)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct VeldaMeta {
    pub abi_version: u8,
    pub header_mode: HeaderMode,
    pub body_mode: BodyMode,
    pub header_max_bytes: u32,
    pub body_max_bytes: u32,
}

impl VeldaMeta {
    pub const ENCODED_LEN: usize = 16;

    #[inline]
    pub const fn serverless(max_body_bytes: u32) -> Self {
        Self {
            abi_version: VELDA_ABI_VERSION,
            header_mode: HeaderMode::RefMut,
            body_mode: if max_body_bytes > 0 {
                BodyMode::Clone
            } else {
                BodyMode::None
            },
            header_max_bytes: 0,
            body_max_bytes: max_body_bytes,
        }
    }

    pub fn validate(&self) -> Result<(), ContainerError> {
        if self.abi_version != VELDA_ABI_VERSION {
            return Err(ContainerError::Validation(format!(
                "unsupported ABI version {} (expected {})",
                self.abi_version, VELDA_ABI_VERSION
            )));
        }
        if self.header_mode.is_clone() {
            if self.header_max_bytes == 0 || self.header_max_bytes > MAX_HEADER_CLONE_BYTES {
                return Err(ContainerError::Validation(format!(
                    "header_max_bytes {} out of bounds (1..={MAX_HEADER_CLONE_BYTES})",
                    self.header_max_bytes
                )));
            }
        } else if self.header_max_bytes != 0 {
            return Err(ContainerError::Validation(
                "header_max_bytes must be 0 when header_mode is none/ref/ref_mut".into(),
            ));
        }
        if self.body_mode.is_clone() {
            if self.body_max_bytes == 0 || self.body_max_bytes > MAX_BODY_CLONE_BYTES {
                return Err(ContainerError::Validation(format!(
                    "body_max_bytes {} out of bounds (1..={MAX_BODY_CLONE_BYTES})",
                    self.body_max_bytes
                )));
            }
        } else if self.body_max_bytes != 0 {
            return Err(ContainerError::Validation(
                "body_max_bytes must be 0 when body_mode is none".into(),
            ));
        }
        Ok(())
    }

    pub fn encode(&self) -> [u8; Self::ENCODED_LEN] {
        let mut out = [0u8; Self::ENCODED_LEN];
        out[0..4].copy_from_slice(&VELDA_META_MAGIC);
        out[4] = self.abi_version;
        out[5] = self.header_mode as u8;
        out[6] = self.body_mode as u8;
        out[7] = 0;
        out[8..12].copy_from_slice(&self.header_max_bytes.to_le_bytes());
        out[12..16].copy_from_slice(&self.body_max_bytes.to_le_bytes());
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, ContainerError> {
        if bytes.len() != Self::ENCODED_LEN {
            return Err(ContainerError::Validation(format!(
                "invalid velda_meta length {} (expected {})",
                bytes.len(),
                Self::ENCODED_LEN
            )));
        }
        if bytes[0..4] != VELDA_META_MAGIC {
            return Err(ContainerError::Validation(
                "invalid velda_meta magic header".into(),
            ));
        }
        let header_mode = HeaderMode::from_u8(bytes[5]).ok_or_else(|| {
            ContainerError::Validation(format!("unknown header_mode {}", bytes[5]))
        })?;
        let body_mode = BodyMode::from_u8(bytes[6])
            .ok_or_else(|| ContainerError::Validation(format!("unknown body_mode {}", bytes[6])))?;
        let meta = Self {
            abi_version: bytes[4],
            header_mode,
            body_mode,
            header_max_bytes: u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]),
            body_max_bytes: u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]),
        };
        meta.validate()?;
        Ok(meta)
    }

    #[inline]
    pub const fn min_arena_bytes(&self) -> usize {
        let ctx_and_scratch =
            crate::runtime::exchange::CTX_HEADER_LEN + crate::runtime::exchange::META_SCRATCH_LEN;
        let hdr = self.header_max_bytes as usize;
        let body = self.body_max_bytes as usize;
        let mut_log =
            4096 + if matches!(self.header_mode, HeaderMode::CloneMut) {
                hdr
            } else {
                0
            } + if matches!(self.body_mode, BodyMode::CloneMut) {
                body
            } else {
                0
            };
        ctx_and_scratch + hdr + body + mut_log
    }
}

pub fn push_uleb128(buf: &mut Vec<u8>, mut val: usize) {
    loop {
        let mut byte = (val & 0x7F) as u8;
        val >>= 7;
        if val != 0 {
            byte |= 0x80;
        }
        buf.push(byte);
        if val == 0 {
            break;
        }
    }
}

pub fn embed_velda_meta_section(wasm: &[u8], meta: &VeldaMeta) -> Result<Vec<u8>, ContainerError> {
    meta.validate()?;
    let mut section_body =
        Vec::with_capacity(1 + VELDA_META_SECTION.len() + VeldaMeta::ENCODED_LEN);
    push_uleb128(&mut section_body, VELDA_META_SECTION.len());
    section_body.extend_from_slice(VELDA_META_SECTION.as_bytes());
    section_body.extend_from_slice(&meta.encode());

    let mut out = Vec::with_capacity(wasm.len() + 6 + section_body.len());
    out.extend_from_slice(wasm);
    out.push(0x00);
    push_uleb128(&mut out, section_body.len());
    out.extend_from_slice(&section_body);
    Ok(out)
}
