use wasmparser::{Parser, Payload};

use crate::error::PluginError;

pub const VELDA_META_SECTION: &str = "velda_meta";
pub const VELDA_META_MAGIC: [u8; 4] = *b"VLDM";
pub const VELDA_ABI_VERSION: u8 = 1;
pub const MAX_HEADER_CLONE_BYTES: u32 = 65_536;
pub const MAX_BODY_CLONE_BYTES: u32 = 10_485_760;
pub const MAX_WASM_BINARY_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_WASM_MEMORY_PAGES: u32 = 256;

const ALLOWED_VELDA_IMPORTS: &[&str] =
    &["header_get", "header_set", "header_del", "param_get", "log"];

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

    pub fn validate(&self) -> Result<(), PluginError> {
        if self.abi_version != VELDA_ABI_VERSION {
            return Err(PluginError::Config(format!(
                "Unsupported custom_wasm ABI version {} (expected {})",
                self.abi_version, VELDA_ABI_VERSION
            )));
        }
        if self.header_mode.is_clone() {
            if self.header_max_bytes == 0 || self.header_max_bytes > MAX_HEADER_CLONE_BYTES {
                return Err(PluginError::Config(format!(
                    "Invalid #velda.header.clone* max bytes {} (valid: 1..={})",
                    self.header_max_bytes, MAX_HEADER_CLONE_BYTES
                )));
            }
        } else if self.header_max_bytes != 0 {
            return Err(PluginError::Config(
                "header_max_bytes must be 0 when header mode is none/ref/ref_mut".into(),
            ));
        }

        if self.body_mode.is_clone() {
            if self.body_max_bytes == 0 || self.body_max_bytes > MAX_BODY_CLONE_BYTES {
                return Err(PluginError::Config(format!(
                    "Invalid #velda.body.clone* max bytes {} (valid: 1..={})",
                    self.body_max_bytes, MAX_BODY_CLONE_BYTES
                )));
            }
        } else if self.body_max_bytes != 0 {
            return Err(PluginError::Config(
                "body_max_bytes must be 0 when body mode is none".into(),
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

    pub fn decode(bytes: &[u8]) -> Result<Self, PluginError> {
        if bytes.len() != Self::ENCODED_LEN {
            return Err(PluginError::Config(format!(
                "Invalid velda_meta section length {} (expected {})",
                bytes.len(),
                Self::ENCODED_LEN
            )));
        }
        if bytes[0..4] != VELDA_META_MAGIC {
            return Err(PluginError::Config(
                "Invalid velda_meta magic header".into(),
            ));
        }
        let header_mode = HeaderMode::from_u8(bytes[5]).ok_or_else(|| {
            PluginError::Config(format!("Unknown velda_meta header_mode {}", bytes[5]))
        })?;
        let body_mode = BodyMode::from_u8(bytes[6]).ok_or_else(|| {
            PluginError::Config(format!("Unknown velda_meta body_mode {}", bytes[6]))
        })?;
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
        let ctx_and_scratch = 64 + 4096;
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedWasm {
    pub meta: VeldaMeta,
    pub initial_memory_pages: u32,
    pub max_memory_pages: Option<u32>,
    pub imports: Vec<(String, String)>,
}

pub fn validate_wasm_binary(wasm: &[u8]) -> Result<ValidatedWasm, PluginError> {
    if wasm.is_empty() || wasm.len() > MAX_WASM_BINARY_BYTES {
        return Err(PluginError::Config(format!(
            "Wasm binary size {} out of bounds (1..={})",
            wasm.len(),
            MAX_WASM_BINARY_BYTES
        )));
    }
    if wasm.len() < 8 || &wasm[0..4] != b"\0asm" {
        return Err(PluginError::Config(
            "Invalid Wasm binary: missing \\0asm magic".into(),
        ));
    }

    let mut meta: Option<VeldaMeta> = None;
    let mut imports = Vec::new();
    let mut has_memory = false;
    let mut has_handle = false;
    let mut has_arena_ptr = false;
    let mut has_arena_len = false;
    let mut initial_pages: u32 = 0;
    let mut max_pages: Option<u32> = None;
    let mut memory_count: u32 = 0;

    for payload in Parser::new(0).parse_all(wasm) {
        let payload =
            payload.map_err(|e| PluginError::Config(format!("Malformed Wasm module: {e}")))?;
        match payload {
            Payload::ImportSection(reader) => {
                for group in reader {
                    let group = group
                        .map_err(|e| PluginError::Config(format!("Malformed Wasm import: {e}")))?;
                    for imp in group {
                        let (_, imp) = imp.map_err(|e| {
                            PluginError::Config(format!("Malformed Wasm import entry: {e}"))
                        })?;
                        if imp.module != "velda" || !ALLOWED_VELDA_IMPORTS.contains(&imp.name) {
                            return Err(PluginError::Config(format!(
                                "Forbidden Wasm import '{}::{}' (only velda::* host functions are permitted; fd/socket/WASI imports are denied)",
                                imp.module, imp.name
                            )));
                        }
                        imports.push((imp.module.to_string(), imp.name.to_string()));
                    }
                }
            }
            Payload::MemorySection(reader) => {
                for mem in reader {
                    let mem = mem
                        .map_err(|e| PluginError::Config(format!("Malformed Wasm memory: {e}")))?;
                    memory_count += 1;
                    if memory_count > 1 {
                        return Err(PluginError::Config(
                            "Multi-memory Wasm modules are not permitted".into(),
                        ));
                    }
                    if mem.memory64 || mem.shared {
                        return Err(PluginError::Config(
                            "memory64 and shared Wasm memories are not permitted".into(),
                        ));
                    }
                    let init = u32::try_from(mem.initial).map_err(|_| {
                        PluginError::Config("Wasm initial memory pages overflow".into())
                    })?;
                    if init > MAX_WASM_MEMORY_PAGES {
                        return Err(PluginError::Config(format!(
                            "Wasm initial memory {init} pages exceeds hard limit {MAX_WASM_MEMORY_PAGES}"
                        )));
                    }
                    initial_pages = init;
                    max_pages = match mem.maximum {
                        Some(m) => {
                            let m32 = u32::try_from(m).map_err(|_| {
                                PluginError::Config("Wasm maximum memory pages overflow".into())
                            })?;
                            if m32 > MAX_WASM_MEMORY_PAGES {
                                return Err(PluginError::Config(format!(
                                    "Wasm maximum memory {m32} pages exceeds hard limit {MAX_WASM_MEMORY_PAGES}"
                                )));
                            }
                            Some(m32)
                        }
                        None => None,
                    };
                }
            }
            Payload::ExportSection(reader) => {
                for exp in reader {
                    let exp = exp
                        .map_err(|e| PluginError::Config(format!("Malformed Wasm export: {e}")))?;
                    match exp.name {
                        "memory" => has_memory = true,
                        "velda_handle" => has_handle = true,
                        "velda_arena_ptr" => has_arena_ptr = true,
                        "velda_arena_len" => has_arena_len = true,
                        _ => {}
                    }
                }
            }
            Payload::CustomSection(reader) if reader.name() == VELDA_META_SECTION => {
                if meta.is_some() {
                    return Err(PluginError::Config(
                        "Duplicate velda_meta custom section in Wasm binary".into(),
                    ));
                }
                meta = Some(VeldaMeta::decode(reader.data())?);
            }
            _ => {}
        }
    }

    let meta = meta.ok_or_else(|| {
        PluginError::Config(
            "Missing mandatory 'velda_meta' custom section in Wasm binary (no silent fallback)"
                .into(),
        )
    })?;

    if !has_memory || !has_handle || !has_arena_ptr || !has_arena_len {
        return Err(PluginError::Config(format!(
            "Wasm module missing required exports (memory={has_memory}, velda_handle={has_handle}, velda_arena_ptr={has_arena_ptr}, velda_arena_len={has_arena_len})"
        )));
    }
    if memory_count != 1 {
        return Err(PluginError::Config(
            "Wasm module must define exactly one linear memory".into(),
        ));
    }

    Ok(ValidatedWasm {
        meta,
        initial_memory_pages: initial_pages,
        max_memory_pages: max_pages,
        imports,
    })
}

fn push_uleb128(buf: &mut Vec<u8>, mut val: usize) {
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

pub fn embed_velda_meta_section(wasm: &[u8], meta: &VeldaMeta) -> Result<Vec<u8>, PluginError> {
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
