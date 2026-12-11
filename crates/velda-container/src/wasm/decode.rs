use crate::abi::meta::{VELDA_META_SECTION, VeldaMeta};
use crate::error::ContainerError;
use crate::limits::{MAX_TABLE_ELEMENTS, MAX_WASM_BINARY_BYTES, MAX_WASM_MEMORY_PAGES};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ValType {
    I32 = 0x7F,
    I64 = 0x7E,
    F32 = 0x7D,
    F64 = 0x7C,
}

impl ValType {
    #[inline]
    pub const fn from_byte(b: u8) -> Option<Self> {
        match b {
            0x7F => Some(Self::I32),
            0x7E => Some(Self::I64),
            0x7D => Some(Self::F32),
            0x7C => Some(Self::F64),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FuncType {
    pub params: Box<[ValType]>,
    pub results: Box<[ValType]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostFuncId {
    HeaderGet,
    HeaderSet,
    HeaderDel,
    EtpCall,
}

impl HostFuncId {
    pub fn from_import(module: &str, name: &str) -> Option<Self> {
        if module != "velda" {
            return None;
        }
        match name {
            "header_get" => Some(Self::HeaderGet),
            "header_set" => Some(Self::HeaderSet),
            "header_del" => Some(Self::HeaderDel),
            "etp_call" => Some(Self::EtpCall),
            _ => None,
        }
    }

    pub fn expected_signature(self) -> (&'static [ValType], &'static [ValType]) {
        use ValType::I32;
        match self {
            Self::HeaderGet => (&[I32, I32, I32, I32], &[I32]),
            Self::HeaderSet => (&[I32, I32, I32, I32], &[I32]),
            Self::HeaderDel => (&[I32, I32], &[I32]),
            Self::EtpCall => (&[I32, I32, I32, I32, I32], &[I32]),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportFunc {
    pub module: String,
    pub name: String,
    pub type_idx: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TableDef {
    pub initial: u32,
    pub maximum: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryDef {
    pub initial_pages: u32,
    pub max_pages: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConstVal {
    I32(i32),
    I64(i64),
    F32(u32),
    F64(u64),
}

impl ConstVal {
    #[inline]
    pub const fn val_type(self) -> ValType {
        match self {
            Self::I32(_) => ValType::I32,
            Self::I64(_) => ValType::I64,
            Self::F32(_) => ValType::F32,
            Self::F64(_) => ValType::F64,
        }
    }

    #[inline]
    pub const fn to_u64(self) -> u64 {
        match self {
            Self::I32(v) => (v as u32) as u64,
            Self::I64(v) => v as u64,
            Self::F32(bits) => bits as u64,
            Self::F64(bits) => bits,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlobalDef {
    pub val_type: ValType,
    pub mutable: bool,
    pub init: ConstVal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportKind {
    Func,
    Table,
    Memory,
    Global,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportEntry {
    pub name: String,
    pub kind: ExportKind,
    pub index: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElemSegment {
    pub offset: u32,
    pub func_indices: Box<[u32]>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FuncBodyRaw {
    pub locals: Box<[(u32, ValType)]>,
    pub code: Box<[u8]>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataSegment {
    pub active_offset: Option<u32>,
    pub bytes: Box<[u8]>,
}

#[derive(Debug, Clone)]
pub struct DecodedWasm {
    pub types: Box<[FuncType]>,
    pub imports: Box<[ImportFunc]>,
    pub func_types: Box<[u32]>,
    pub table: Option<TableDef>,
    pub memory: Option<MemoryDef>,
    pub globals: Box<[GlobalDef]>,
    pub exports: Box<[ExportEntry]>,
    pub start_func: Option<u32>,
    pub elements: Box<[ElemSegment]>,
    pub bodies: Box<[FuncBodyRaw]>,
    pub data: Box<[DataSegment]>,
    pub data_count: Option<u32>,
    pub velda_meta: Option<VeldaMeta>,
}

pub(crate) struct Reader<'a> {
    pub(crate) bytes: &'a [u8],
    pub(crate) pos: usize,
    pub(crate) base_offset: usize,
}

impl<'a> Reader<'a> {
    #[inline]
    pub(crate) const fn new(bytes: &'a [u8], base_offset: usize) -> Self {
        Self {
            bytes,
            pos: 0,
            base_offset,
        }
    }

    #[inline]
    pub(crate) const fn abs_pos(&self) -> usize {
        self.base_offset + self.pos
    }

    #[inline]
    pub(crate) const fn is_eof(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    #[inline]
    pub(crate) fn err(&self, detail: impl Into<String>) -> ContainerError {
        ContainerError::Decode {
            offset: self.abs_pos(),
            detail: detail.into(),
        }
    }

    #[inline]
    pub(crate) fn read_u8(&mut self) -> Result<u8, ContainerError> {
        if self.pos >= self.bytes.len() {
            return Err(self.err("unexpected EOF"));
        }
        let b = self.bytes[self.pos];
        self.pos += 1;
        Ok(b)
    }

    #[inline]
    pub(crate) fn read_slice(&mut self, len: usize) -> Result<&'a [u8], ContainerError> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| self.err("length overflow"))?;
        if end > self.bytes.len() {
            return Err(self.err("unexpected EOF reading slice"));
        }
        let s = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(s)
    }

    pub(crate) fn read_u32_leb(&mut self) -> Result<u32, ContainerError> {
        let mut result: u32 = 0;
        let mut shift: u32 = 0;
        for _ in 0..5 {
            let byte = self.read_u8()?;
            let low = (byte & 0x7F) as u32;
            if shift == 28 && (byte & 0xF0) != 0 {
                return Err(self.err("u32 LEB128 overflow"));
            }
            result |= low << shift;
            if (byte & 0x80) == 0 {
                return Ok(result);
            }
            shift += 7;
        }
        Err(self.err("u32 LEB128 too long"))
    }

    pub(crate) fn read_i32_leb(&mut self) -> Result<i32, ContainerError> {
        let mut result: i32 = 0;
        let mut shift: u32 = 0;
        for _ in 0..5 {
            let byte = self.read_u8()?;
            if shift == 28 {
                let sign_bits = byte & 0xF8;
                if sign_bits != 0x00 && sign_bits != 0x78 {
                    return Err(self.err("i32 LEB128 overflow"));
                }
            }
            result |= ((byte & 0x7F) as i32) << shift;
            shift += 7;
            if (byte & 0x80) == 0 {
                if shift < 32 && (byte & 0x40) != 0 {
                    result |= !0i32 << shift;
                }
                return Ok(result);
            }
        }
        Err(self.err("i32 LEB128 too long"))
    }

    pub(crate) fn read_i64_leb(&mut self) -> Result<i64, ContainerError> {
        let mut result: i64 = 0;
        let mut shift: u32 = 0;
        for _ in 0..10 {
            let byte = self.read_u8()?;
            if shift == 63 && byte != 0x00 && byte != 0x7F {
                return Err(self.err("i64 LEB128 overflow"));
            }
            result |= ((byte & 0x7F) as i64) << shift;
            shift += 7;
            if (byte & 0x80) == 0 {
                if shift < 64 && (byte & 0x40) != 0 {
                    result |= !0i64 << shift;
                }
                return Ok(result);
            }
        }
        Err(self.err("i64 LEB128 too long"))
    }

    pub(crate) fn read_s33_leb(&mut self) -> Result<i64, ContainerError> {
        let mut result: i64 = 0;
        let mut shift: u32 = 0;
        for _ in 0..5 {
            let byte = self.read_u8()?;
            if shift == 28 {
                let sign_bits = byte & 0xF0;
                if sign_bits != 0x00 && sign_bits != 0x70 {
                    return Err(self.err("s33 blocktype LEB128 overflow"));
                }
            }
            result |= ((byte & 0x7F) as i64) << shift;
            shift += 7;
            if (byte & 0x80) == 0 {
                if shift < 64 && (byte & 0x40) != 0 {
                    result |= !0i64 << shift;
                }
                return Ok(result);
            }
        }
        Err(self.err("s33 LEB128 too long"))
    }

    pub(crate) fn read_f32_bits(&mut self) -> Result<u32, ContainerError> {
        let b = self.read_slice(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub(crate) fn read_f64_bits(&mut self) -> Result<u64, ContainerError> {
        let b = self.read_slice(8)?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    pub(crate) fn read_name(&mut self) -> Result<String, ContainerError> {
        let len = self.read_u32_leb()? as usize;
        let bytes = self.read_slice(len)?;
        std::str::from_utf8(bytes)
            .map(str::to_string)
            .map_err(|_| self.err("invalid UTF-8 name"))
    }

    pub(crate) fn read_valtype(&mut self) -> Result<ValType, ContainerError> {
        let b = self.read_u8()?;
        ValType::from_byte(b).ok_or_else(|| self.err(format!("unsupported valtype 0x{b:02X}")))
    }

    fn read_limits(
        &mut self,
        allow_64_or_shared: bool,
    ) -> Result<(u32, Option<u32>), ContainerError> {
        let flags = self.read_u8()?;
        if !allow_64_or_shared && flags > 1 {
            return Err(self.err(format!(
                "unsupported limits flags 0x{flags:02X} (shared/memory64 forbidden)"
            )));
        }
        let min = self.read_u32_leb()?;
        let max = if flags == 1 {
            let m = self.read_u32_leb()?;
            if m < min {
                return Err(self.err("limits max < min"));
            }
            Some(m)
        } else {
            None
        };
        Ok((min, max))
    }

    fn read_const_expr(&mut self) -> Result<ConstVal, ContainerError> {
        let op = self.read_u8()?;
        let val = match op {
            0x41 => ConstVal::I32(self.read_i32_leb()?),
            0x42 => ConstVal::I64(self.read_i64_leb()?),
            0x43 => ConstVal::F32(self.read_f32_bits()?),
            0x44 => ConstVal::F64(self.read_f64_bits()?),
            _ => {
                return Err(self.err(format!("unsupported const expr opcode 0x{op:02X}")));
            }
        };
        let end = self.read_u8()?;
        if end != 0x0B {
            return Err(self.err(format!("expected 0x0B end of const expr, got 0x{end:02X}")));
        }
        Ok(val)
    }

    fn read_i32_const_expr(&mut self) -> Result<u32, ContainerError> {
        match self.read_const_expr()? {
            ConstVal::I32(v) => Ok(v as u32),
            other => Err(self.err(format!("expected i32 const expr, got {other:?}"))),
        }
    }
}

pub fn decode_wasm(wasm: &[u8]) -> Result<DecodedWasm, ContainerError> {
    if wasm.is_empty() || wasm.len() > MAX_WASM_BINARY_BYTES {
        return Err(ContainerError::Validation(format!(
            "wasm binary size {} out of bounds (1..={MAX_WASM_BINARY_BYTES})",
            wasm.len()
        )));
    }
    if wasm.len() < 8 || &wasm[0..4] != b"\0asm" {
        return Err(ContainerError::Decode {
            offset: 0,
            detail: "missing \\0asm magic".into(),
        });
    }
    if wasm[4..8] != [1, 0, 0, 0] {
        return Err(ContainerError::Decode {
            offset: 4,
            detail: "unsupported wasm binary version (expected 1)".into(),
        });
    }

    let mut r = Reader::new(&wasm[8..], 8);
    let mut types = Vec::new();
    let mut imports = Vec::new();
    let mut func_types = Vec::new();
    let mut table: Option<TableDef> = None;
    let mut memory: Option<MemoryDef> = None;
    let mut globals = Vec::new();
    let mut exports = Vec::new();
    let mut start_func: Option<u32> = None;
    let mut elements = Vec::new();
    let mut bodies = Vec::new();
    let mut data = Vec::new();
    let mut data_count: Option<u32> = None;
    let mut velda_meta: Option<VeldaMeta> = None;
    let mut last_order: u8 = 0;

    while !r.is_eof() {
        let sec_id = r.read_u8()?;
        let sec_len = r.read_u32_leb()? as usize;
        let sec_base = r.abs_pos();
        let sec_bytes = r.read_slice(sec_len)?;
        let mut sr = Reader::new(sec_bytes, sec_base);

        if sec_id != 0 {
            let order = match sec_id {
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 4,
                5 => 5,
                6 => 6,
                7 => 7,
                8 => 8,
                9 => 9,
                12 => 10,
                10 => 11,
                11 => 12,
                _ => {
                    return Err(sr.err(format!("unknown wasm section id {sec_id}")));
                }
            };
            if order <= last_order {
                return Err(sr.err(format!("out-of-order or duplicate wasm section {sec_id}")));
            }
            last_order = order;
        }

        match sec_id {
            0 => {
                let name = sr.read_name()?;
                if name == VELDA_META_SECTION {
                    if velda_meta.is_some() {
                        return Err(ContainerError::Validation(
                            "duplicate velda_meta custom section".into(),
                        ));
                    }
                    let rest = &sec_bytes[sr.pos..];
                    velda_meta = Some(VeldaMeta::decode(rest)?);
                }
            }
            1 => {
                let count = sr.read_u32_leb()? as usize;
                types.reserve(count.min(1024));
                for _ in 0..count {
                    let tag = sr.read_u8()?;
                    if tag != 0x60 {
                        return Err(sr.err(format!("expected functype 0x60, got 0x{tag:02X}")));
                    }
                    let pc = sr.read_u32_leb()? as usize;
                    let mut params = Vec::with_capacity(pc.min(64));
                    for _ in 0..pc {
                        params.push(sr.read_valtype()?);
                    }
                    let rc = sr.read_u32_leb()? as usize;
                    let mut results = Vec::with_capacity(rc.min(16));
                    for _ in 0..rc {
                        results.push(sr.read_valtype()?);
                    }
                    types.push(FuncType {
                        params: params.into_boxed_slice(),
                        results: results.into_boxed_slice(),
                    });
                }
            }
            2 => {
                let count = sr.read_u32_leb()? as usize;
                imports.reserve(count.min(32));
                for _ in 0..count {
                    let module = sr.read_name()?;
                    let name = sr.read_name()?;
                    let kind = sr.read_u8()?;
                    if kind != 0x00 {
                        return Err(ContainerError::Validation(format!(
                            "forbidden non-function import '{module}::{name}' (kind=0x{kind:02X})"
                        )));
                    }
                    let type_idx = sr.read_u32_leb()?;
                    imports.push(ImportFunc {
                        module,
                        name,
                        type_idx,
                    });
                }
            }
            3 => {
                let count = sr.read_u32_leb()? as usize;
                func_types.reserve(count.min(1024));
                for _ in 0..count {
                    func_types.push(sr.read_u32_leb()?);
                }
            }
            4 => {
                let count = sr.read_u32_leb()? as usize;
                if count > 1 {
                    return Err(ContainerError::Validation(
                        "multiple wasm tables are not permitted".into(),
                    ));
                }
                for _ in 0..count {
                    let elem_type = sr.read_u8()?;
                    if elem_type != 0x70 {
                        return Err(ContainerError::Validation(format!(
                            "unsupported table element type 0x{elem_type:02X} (only funcref)"
                        )));
                    }
                    let (initial, maximum) = sr.read_limits(false)?;
                    if initial > MAX_TABLE_ELEMENTS
                        || maximum.is_some_and(|m| m > MAX_TABLE_ELEMENTS)
                    {
                        return Err(ContainerError::Validation(format!(
                            "table size exceeds max {MAX_TABLE_ELEMENTS}"
                        )));
                    }
                    table = Some(TableDef { initial, maximum });
                }
            }
            5 => {
                let count = sr.read_u32_leb()? as usize;
                if count != 1 {
                    return Err(ContainerError::Validation(format!(
                        "module must define exactly 1 linear memory (found {count})"
                    )));
                }
                let (initial_pages, max_pages) = sr.read_limits(false)?;
                if initial_pages > MAX_WASM_MEMORY_PAGES
                    || max_pages.is_some_and(|m| m > MAX_WASM_MEMORY_PAGES)
                {
                    return Err(ContainerError::Validation(format!(
                        "memory pages exceed hard cap {MAX_WASM_MEMORY_PAGES}"
                    )));
                }
                memory = Some(MemoryDef {
                    initial_pages,
                    max_pages,
                });
            }
            6 => {
                let count = sr.read_u32_leb()? as usize;
                globals.reserve(count.min(256));
                for _ in 0..count {
                    let val_type = sr.read_valtype()?;
                    let mut_flag = sr.read_u8()?;
                    if mut_flag > 1 {
                        return Err(sr.err(format!("invalid global mutability 0x{mut_flag:02X}")));
                    }
                    let init = sr.read_const_expr()?;
                    if init.val_type() != val_type {
                        return Err(ContainerError::Validation(
                            "global initializer type mismatch".into(),
                        ));
                    }
                    globals.push(GlobalDef {
                        val_type,
                        mutable: mut_flag == 1,
                        init,
                    });
                }
            }
            7 => {
                let count = sr.read_u32_leb()? as usize;
                exports.reserve(count.min(256));
                for _ in 0..count {
                    let name = sr.read_name()?;
                    let kind = match sr.read_u8()? {
                        0x00 => ExportKind::Func,
                        0x01 => ExportKind::Table,
                        0x02 => ExportKind::Memory,
                        0x03 => ExportKind::Global,
                        other => {
                            return Err(sr.err(format!("unknown export kind 0x{other:02X}")));
                        }
                    };
                    let index = sr.read_u32_leb()?;
                    exports.push(ExportEntry { name, kind, index });
                }
            }
            8 => {
                start_func = Some(sr.read_u32_leb()?);
            }
            9 => {
                let count = sr.read_u32_leb()? as usize;
                elements.reserve(count.min(64));
                for _ in 0..count {
                    let flags = sr.read_u32_leb()?;
                    if flags != 0 {
                        return Err(ContainerError::Validation(format!(
                            "unsupported element segment flags {flags} (only active table 0)"
                        )));
                    }
                    let offset = sr.read_i32_const_expr()?;
                    let n = sr.read_u32_leb()? as usize;
                    let mut func_indices = Vec::with_capacity(n.min(MAX_TABLE_ELEMENTS as usize));
                    for _ in 0..n {
                        func_indices.push(sr.read_u32_leb()?);
                    }
                    elements.push(ElemSegment {
                        offset,
                        func_indices: func_indices.into_boxed_slice(),
                    });
                }
            }
            12 => {
                data_count = Some(sr.read_u32_leb()?);
            }
            10 => {
                let count = sr.read_u32_leb()? as usize;
                bodies.reserve(count.min(1024));
                for _ in 0..count {
                    let body_len = sr.read_u32_leb()? as usize;
                    let body_base = sr.abs_pos();
                    let body_slice = sr.read_slice(body_len)?;
                    let mut br = Reader::new(body_slice, body_base);
                    let decl_count = br.read_u32_leb()? as usize;
                    let mut locals = Vec::with_capacity(decl_count.min(64));
                    let mut total_locals: u32 = 0;
                    for _ in 0..decl_count {
                        let n = br.read_u32_leb()?;
                        let vt = br.read_valtype()?;
                        total_locals = total_locals
                            .checked_add(n)
                            .ok_or_else(|| br.err("local count overflow"))?;
                        if total_locals > 4096 {
                            return Err(ContainerError::Validation(
                                "function local count exceeds 4096".into(),
                            ));
                        }
                        locals.push((n, vt));
                    }
                    let code = body_slice[br.pos..].to_vec().into_boxed_slice();
                    bodies.push(FuncBodyRaw {
                        locals: locals.into_boxed_slice(),
                        code,
                    });
                }
            }
            11 => {
                let count = sr.read_u32_leb()? as usize;
                data.reserve(count.min(64));
                for _ in 0..count {
                    let flags = sr.read_u32_leb()?;
                    let active_offset = match flags {
                        0 => Some(sr.read_i32_const_expr()?),
                        1 => None,
                        2 => {
                            let mem_idx = sr.read_u32_leb()?;
                            if mem_idx != 0 {
                                return Err(ContainerError::Validation(
                                    "data segment targets non-zero memory".into(),
                                ));
                            }
                            Some(sr.read_i32_const_expr()?)
                        }
                        other => {
                            return Err(ContainerError::Validation(format!(
                                "unsupported data segment flags {other}"
                            )));
                        }
                    };
                    let n = sr.read_u32_leb()? as usize;
                    let bytes = sr.read_slice(n)?.to_vec().into_boxed_slice();
                    data.push(DataSegment {
                        active_offset,
                        bytes,
                    });
                }
            }
            _ => unreachable!(),
        }

        if sec_id != 0 && !sr.is_eof() {
            return Err(sr.err(format!("trailing bytes in wasm section {sec_id}")));
        }
    }

    if func_types.len() != bodies.len() {
        return Err(ContainerError::Validation(format!(
            "function section count ({}) != code section count ({})",
            func_types.len(),
            bodies.len()
        )));
    }
    if let Some(dc) = data_count
        && dc as usize != data.len()
    {
        return Err(ContainerError::Validation(format!(
            "data_count ({dc}) != data section count ({})",
            data.len()
        )));
    }

    Ok(DecodedWasm {
        types: types.into_boxed_slice(),
        imports: imports.into_boxed_slice(),
        func_types: func_types.into_boxed_slice(),
        table,
        memory,
        globals: globals.into_boxed_slice(),
        exports: exports.into_boxed_slice(),
        start_func,
        elements: elements.into_boxed_slice(),
        bodies: bodies.into_boxed_slice(),
        data: data.into_boxed_slice(),
        data_count,
        velda_meta,
    })
}
