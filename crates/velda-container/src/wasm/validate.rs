use crate::abi::meta::VeldaMeta;
use crate::error::ContainerError;
use crate::limits::{ContainerLimits, WASM_PAGE_SIZE};
use crate::wasm::decode::{
    DataSegment, DecodedWasm, ExportKind, FuncType, GlobalDef, HostFuncId, Reader, ValType,
    decode_wasm,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BranchTarget {
    pub pc: u32,
    pub arity: u16,
    pub unwind: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Nop,
    Unreachable,
    ConsumeFuel(u32),
    Br(BranchTarget),
    BrIf(BranchTarget),
    BrTable {
        targets_off: u32,
        targets_len: u32,
        default: BranchTarget,
    },
    Return,
    Call(u32),
    CallIndirect {
        type_idx: u32,
    },
    Drop,
    Select,

    LocalGet(u32),
    LocalSet(u32),
    LocalTee(u32),
    GlobalGet(u32),
    GlobalSet(u32),

    I32Load(u32),
    I64Load(u32),
    F32Load(u32),
    F64Load(u32),
    I32Load8S(u32),
    I32Load8U(u32),
    I32Load16S(u32),
    I32Load16U(u32),
    I64Load8S(u32),
    I64Load8U(u32),
    I64Load16S(u32),
    I64Load16U(u32),
    I64Load32S(u32),
    I64Load32U(u32),

    I32Store(u32),
    I64Store(u32),
    F32Store(u32),
    F64Store(u32),
    I32Store8(u32),
    I32Store16(u32),
    I64Store8(u32),
    I64Store16(u32),
    I64Store32(u32),

    MemorySize,
    MemoryGrow,
    MemoryCopy,
    MemoryFill,
    MemoryInit(u32),
    DataDrop(u32),

    I32Const(i32),
    I64Const(i64),
    F32Const(u32),
    F64Const(u64),

    I32Eqz,
    I32Eq,
    I32Ne,
    I32LtS,
    I32LtU,
    I32GtS,
    I32GtU,
    I32LeS,
    I32LeU,
    I32GeS,
    I32GeU,

    I64Eqz,
    I64Eq,
    I64Ne,
    I64LtS,
    I64LtU,
    I64GtS,
    I64GtU,
    I64LeS,
    I64LeU,
    I64GeS,
    I64GeU,

    F32Eq,
    F32Ne,
    F32Lt,
    F32Gt,
    F32Le,
    F32Ge,

    F64Eq,
    F64Ne,
    F64Lt,
    F64Gt,
    F64Le,
    F64Ge,

    I32Clz,
    I32Ctz,
    I32Popcnt,
    I32Add,
    I32Sub,
    I32Mul,
    I32DivS,
    I32DivU,
    I32RemS,
    I32RemU,
    I32And,
    I32Or,
    I32Xor,
    I32Shl,
    I32ShrS,
    I32ShrU,
    I32Rotl,
    I32Rotr,

    I64Clz,
    I64Ctz,
    I64Popcnt,
    I64Add,
    I64Sub,
    I64Mul,
    I64DivS,
    I64DivU,
    I64RemS,
    I64RemU,
    I64And,
    I64Or,
    I64Xor,
    I64Shl,
    I64ShrS,
    I64ShrU,
    I64Rotl,
    I64Rotr,

    F32Abs,
    F32Neg,
    F32Ceil,
    F32Floor,
    F32Trunc,
    F32Nearest,
    F32Sqrt,
    F32Add,
    F32Sub,
    F32Mul,
    F32Div,
    F32Min,
    F32Max,
    F32Copysign,

    F64Abs,
    F64Neg,
    F64Ceil,
    F64Floor,
    F64Trunc,
    F64Nearest,
    F64Sqrt,
    F64Add,
    F64Sub,
    F64Mul,
    F64Div,
    F64Min,
    F64Max,
    F64Copysign,

    I32WrapI64,
    I32TruncF32S,
    I32TruncF32U,
    I32TruncF64S,
    I32TruncF64U,
    I64ExtendI32S,
    I64ExtendI32U,
    I64TruncF32S,
    I64TruncF32U,
    I64TruncF64S,
    I64TruncF64U,
    F32ConvertI32S,
    F32ConvertI32U,
    F32ConvertI64S,
    F32ConvertI64U,
    F32DemoteF64,
    F64ConvertI32S,
    F64ConvertI32U,
    F64ConvertI64S,
    F64ConvertI64U,
    F64PromoteF32,
    I32ReinterpretF32,
    I64ReinterpretF64,
    F32ReinterpretI32,
    F64ReinterpretI64,

    I32Extend8S,
    I32Extend16S,
    I64Extend8S,
    I64Extend16S,
    I64Extend32S,

    I32TruncSatF32S,
    I32TruncSatF32U,
    I32TruncSatF64S,
    I32TruncSatF64U,
    I64TruncSatF32S,
    I64TruncSatF32U,
    I64TruncSatF64S,
    I64TruncSatF64U,
}

#[derive(Debug, Clone)]
pub struct ValidatedFunc {
    pub type_idx: u32,
    pub num_params: u16,
    pub num_locals: u16,
    pub max_stack: u16,
    pub ops: Box<[Op]>,
    pub br_tables: Box<[BranchTarget]>,
}

#[derive(Debug, Clone)]
pub struct ValidatedModule {
    pub meta: VeldaMeta,
    pub serverless_auto_body: bool,
    pub limits: ContainerLimits,
    pub types: Box<[FuncType]>,
    pub host_imports: Box<[HostFuncId]>,
    pub import_type_indices: Box<[u32]>,
    pub funcs: Box<[ValidatedFunc]>,
    pub globals: Box<[GlobalDef]>,
    pub table: Box<[Option<u32>]>,
    pub data: Box<[DataSegment]>,
    pub initial_memory_pages: u32,
    pub max_memory_pages: u32,
    pub rodata_end: u32,
    pub total_rodata_bytes: u32,
    pub total_wasm_code_bytes: u32,
    pub start_func: Option<u32>,
    pub export_initialize: Option<u32>,
    pub export_handle: u32,
    pub export_arena_ptr: u32,
    pub export_arena_len: u32,
}

impl ValidatedModule {
    #[inline]
    pub fn func_type_index(&self, func_idx: u32) -> Option<u32> {
        let idx = func_idx as usize;
        if idx < self.import_type_indices.len() {
            Some(self.import_type_indices[idx])
        } else {
            self.funcs
                .get(idx - self.import_type_indices.len())
                .map(|f| f.type_idx)
        }
    }
}

pub fn decode_and_validate(
    wasm: &[u8],
    limits: ContainerLimits,
) -> Result<ValidatedModule, ContainerError> {
    limits.validate()?;
    let decoded = decode_wasm(wasm)?;
    validate_decoded_with_default(decoded, limits, None)
}

pub fn decode_and_validate_serverless(
    wasm: &[u8],
    limits: ContainerLimits,
    max_body_bytes: u32,
) -> Result<ValidatedModule, ContainerError> {
    limits.validate()?;
    let decoded = decode_wasm(wasm)?;
    validate_decoded_with_default(decoded, limits, Some(VeldaMeta::serverless(max_body_bytes)))
}

fn validate_decoded_with_default(
    decoded: DecodedWasm,
    limits: ContainerLimits,
    default_meta: Option<VeldaMeta>,
) -> Result<ValidatedModule, ContainerError> {
    let serverless_auto_body =
        decoded.velda_meta.is_none() && matches!(default_meta, Some(m) if m.body_max_bytes == 0);
    let meta = match decoded.velda_meta.or(default_meta) {
        Some(m) => m,
        None => {
            return Err(ContainerError::Validation(
                "missing mandatory 'velda_meta' custom section (no silent fallback)".into(),
            ));
        }
    };
    meta.validate()?;

    let mem = decoded.memory.ok_or_else(|| {
        ContainerError::Validation("wasm module must define exactly 1 linear memory".into())
    })?;
    let max_allowed_pages = limits.max_linear_pages();
    if mem.initial_pages == 0 || mem.initial_pages > max_allowed_pages {
        return Err(ContainerError::Validation(format!(
            "initial memory {} pages ({} bytes) exceeds container max_memory_bytes {} ({max_allowed_pages} pages)",
            mem.initial_pages,
            mem.initial_pages as usize * WASM_PAGE_SIZE,
            limits.max_memory_bytes,
        )));
    }
    let max_memory_pages = match mem.max_pages {
        Some(m) => m.min(max_allowed_pages).max(mem.initial_pages),
        None => max_allowed_pages,
    };
    let linear_bytes = (mem.initial_pages as usize) * WASM_PAGE_SIZE;

    let mut total_data_bytes: usize = 0;
    for seg in &decoded.data {
        total_data_bytes = total_data_bytes.saturating_add(seg.bytes.len());
        if let Some(off) = seg.active_offset {
            let end = (off as usize)
                .checked_add(seg.bytes.len())
                .ok_or_else(|| ContainerError::Validation("data segment offset overflow".into()))?;
            if end > linear_bytes {
                return Err(ContainerError::Validation(format!(
                    "active data segment [{off}..{end}) exceeds initial memory {linear_bytes}"
                )));
            }
        }
    }
    if total_data_bytes > limits.max_memory_bytes as usize {
        return Err(ContainerError::Validation(format!(
            "data segments total {total_data_bytes} bytes exceeds container max_memory_bytes {}",
            limits.max_memory_bytes
        )));
    }

    let mut total_code_bytes: usize = 0;
    for b in &decoded.bodies {
        total_code_bytes = total_code_bytes.saturating_add(b.code.len());
    }
    if total_code_bytes > limits.max_code_bytes as usize {
        return Err(ContainerError::Validation(format!(
            "wasm code size {total_code_bytes} bytes exceeds container max_code_bytes {}",
            limits.max_code_bytes
        )));
    }

    let mut host_imports = Vec::with_capacity(decoded.imports.len());
    let mut import_type_indices = Vec::with_capacity(decoded.imports.len());
    for imp in &decoded.imports {
        let host_id = HostFuncId::from_import(&imp.module, &imp.name).ok_or_else(|| {
            ContainerError::Validation(format!(
                "forbidden import '{}::{}' (only velda::* allowlist permitted; FD/socket/WASI denied)",
                imp.module, imp.name
            ))
        })?;
        let fty = decoded.types.get(imp.type_idx as usize).ok_or_else(|| {
            ContainerError::Validation(format!(
                "import '{}::{}' references out-of-bounds type {}",
                imp.module, imp.name, imp.type_idx
            ))
        })?;
        let (exp_params, exp_results) = host_id.expected_signature();
        if fty.params.as_ref() != exp_params || fty.results.as_ref() != exp_results {
            return Err(ContainerError::Validation(format!(
                "import 'velda::{}' signature mismatch: expected ({exp_params:?}) -> ({exp_results:?}), got ({:?}) -> ({:?})",
                imp.name, fty.params, fty.results
            )));
        }
        host_imports.push(host_id);
        import_type_indices.push(imp.type_idx);
    }

    let num_imports = host_imports.len();
    let total_funcs = num_imports + decoded.func_types.len();

    for &tidx in &decoded.func_types {
        if tidx as usize >= decoded.types.len() {
            return Err(ContainerError::Validation(format!(
                "function references out-of-bounds type {tidx}"
            )));
        }
    }

    let mut table: Vec<Option<u32>> = match decoded.table {
        Some(t) => vec![None; t.initial as usize],
        None => Vec::new(),
    };
    for elem in &decoded.elements {
        if decoded.table.is_none() {
            return Err(ContainerError::Validation(
                "element segment present without table".into(),
            ));
        }
        let start = elem.offset as usize;
        let end = start
            .checked_add(elem.func_indices.len())
            .ok_or_else(|| ContainerError::Validation("element offset overflow".into()))?;
        if end > table.len() {
            return Err(ContainerError::Validation(format!(
                "element segment [{start}..{end}) exceeds table length {}",
                table.len()
            )));
        }
        for (i, &fidx) in elem.func_indices.iter().enumerate() {
            if fidx as usize >= total_funcs {
                return Err(ContainerError::Validation(format!(
                    "element segment references out-of-bounds func {fidx}"
                )));
            }
            table[start + i] = Some(fidx);
        }
    }

    let mut has_memory_export = false;
    let mut export_handle: Option<u32> = None;
    let mut export_initialize: Option<u32> = None;
    let mut export_arena_ptr: Option<u32> = None;
    let mut export_arena_len: Option<u32> = None;
    let mut rodata_end: u32 = 0;

    let check_func_sig = |fidx: u32,
                          name: &str,
                          exp_params: &[ValType],
                          exp_results: &[ValType]|
     -> Result<(), ContainerError> {
        let tidx = if (fidx as usize) < num_imports {
            import_type_indices[fidx as usize]
        } else {
            *decoded
                .func_types
                .get(fidx as usize - num_imports)
                .ok_or_else(|| {
                    ContainerError::Validation(format!(
                        "export '{name}' references out-of-bounds func {fidx}"
                    ))
                })?
        };
        let fty = &decoded.types[tidx as usize];
        if fty.params.as_ref() != exp_params || fty.results.as_ref() != exp_results {
            return Err(ContainerError::Validation(format!(
                "export '{name}' signature mismatch: expected ({exp_params:?}) -> ({exp_results:?}), got ({:?}) -> ({:?})",
                fty.params, fty.results
            )));
        }
        Ok(())
    };

    for exp in &decoded.exports {
        match (exp.name.as_str(), exp.kind) {
            ("memory", ExportKind::Memory) => {
                if exp.index != 0 {
                    return Err(ContainerError::Validation(
                        "memory export must reference memory 0".into(),
                    ));
                }
                has_memory_export = true;
            }
            ("_initialize", ExportKind::Func) => {
                check_func_sig(exp.index, "_initialize", &[], &[])?;
                export_initialize = Some(exp.index);
            }
            ("velda_handle", ExportKind::Func) => {
                check_func_sig(exp.index, "velda_handle", &[ValType::I32], &[ValType::I32])?;
                export_handle = Some(exp.index);
            }
            ("velda_arena_ptr", ExportKind::Func) => {
                check_func_sig(exp.index, "velda_arena_ptr", &[], &[ValType::I32])?;
                export_arena_ptr = Some(exp.index);
            }
            ("velda_arena_len", ExportKind::Func) => {
                check_func_sig(exp.index, "velda_arena_len", &[], &[ValType::I32])?;
                export_arena_len = Some(exp.index);
            }
            ("__velda_rodata_end", ExportKind::Global) => {
                let g = decoded.globals.get(exp.index as usize).ok_or_else(|| {
                    ContainerError::Validation("__velda_rodata_end out-of-bounds global".into())
                })?;
                if g.mutable || g.val_type != ValType::I32 {
                    return Err(ContainerError::Validation(
                        "__velda_rodata_end must be an immutable i32 global".into(),
                    ));
                }
                let val = g.init.to_u64() as u32;
                if val as usize > linear_bytes {
                    return Err(ContainerError::Validation(format!(
                        "__velda_rodata_end ({val}) exceeds linear memory ({linear_bytes})"
                    )));
                }
                rodata_end = val;
            }
            (_, ExportKind::Func) => {
                if exp.index as usize >= total_funcs {
                    return Err(ContainerError::Validation(format!(
                        "export '{}' references out-of-bounds func {}",
                        exp.name, exp.index
                    )));
                }
            }
            (_, ExportKind::Global) => {
                if exp.index as usize >= decoded.globals.len() {
                    return Err(ContainerError::Validation(format!(
                        "export '{}' references out-of-bounds global {}",
                        exp.name, exp.index
                    )));
                }
            }
            (_, ExportKind::Table) => {
                if decoded.table.is_none() || exp.index != 0 {
                    return Err(ContainerError::Validation(format!(
                        "export '{}' references invalid table {}",
                        exp.name, exp.index
                    )));
                }
            }
            (_, ExportKind::Memory) => {
                if exp.index != 0 {
                    return Err(ContainerError::Validation(format!(
                        "export '{}' references invalid memory {}",
                        exp.name, exp.index
                    )));
                }
            }
        }
    }

    if let Some(sf) = decoded.start_func {
        check_func_sig(sf, "start", &[], &[])?;
    }

    let (Some(export_handle), Some(export_arena_ptr), Some(export_arena_len)) =
        (export_handle, export_arena_ptr, export_arena_len)
    else {
        return Err(ContainerError::Validation(format!(
            "missing required exports (memory={has_memory_export}, velda_handle={}, velda_arena_ptr={}, velda_arena_len={})",
            export_handle.is_some(),
            export_arena_ptr.is_some(),
            export_arena_len.is_some()
        )));
    };
    if !has_memory_export {
        return Err(ContainerError::Validation(
            "missing required 'memory' export".into(),
        ));
    }

    let all_func_types: Vec<u32> = import_type_indices
        .iter()
        .copied()
        .chain(decoded.func_types.iter().copied())
        .collect();

    let mut funcs = Vec::with_capacity(decoded.bodies.len());
    for (local_idx, body) in decoded.bodies.iter().enumerate() {
        let tidx = decoded.func_types[local_idx];
        let vf = validate_function(
            (num_imports + local_idx) as u32,
            tidx,
            body,
            &decoded.types,
            &all_func_types,
            &decoded.globals,
            decoded.table.is_some(),
            decoded.data.len(),
        )?;
        funcs.push(vf);
    }

    Ok(ValidatedModule {
        meta,
        serverless_auto_body,
        limits,
        types: decoded.types,
        host_imports: host_imports.into_boxed_slice(),
        import_type_indices: import_type_indices.into_boxed_slice(),
        funcs: funcs.into_boxed_slice(),
        globals: decoded.globals,
        table: table.into_boxed_slice(),
        data: decoded.data,
        initial_memory_pages: mem.initial_pages,
        max_memory_pages,
        rodata_end,
        total_rodata_bytes: total_data_bytes as u32,
        total_wasm_code_bytes: total_code_bytes as u32,
        start_func: decoded.start_func,
        export_initialize,
        export_handle,
        export_arena_ptr,
        export_arena_len,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockKind {
    Function,
    Block,
    Loop,
    If,
    Else,
}

#[derive(Debug, Clone, Copy)]
enum PendingPatch {
    OpBr(usize),
    OpBrIf(usize),
    BrTableDefault(usize),
    BrTableEntry(usize),
}

struct CtrlFrame {
    kind: BlockKind,
    start_types: Vec<ValType>,
    end_types: Vec<ValType>,
    height: usize,
    unreachable: bool,
    loop_pc: u32,
    if_false_op: Option<usize>,
    else_end_op: Option<usize>,
    pending_end_patches: Vec<PendingPatch>,
}

impl CtrlFrame {
    #[inline]
    fn label_types(&self) -> &[ValType] {
        if self.kind == BlockKind::Loop {
            &self.start_types
        } else {
            &self.end_types
        }
    }
}

struct FuncValidator<'a> {
    func_idx: u32,
    types: &'a [FuncType],
    all_func_types: &'a [u32],
    globals: &'a [GlobalDef],
    has_table: bool,
    data_count: usize,
    locals: Vec<ValType>,
    vals: Vec<Option<ValType>>,
    ctrls: Vec<CtrlFrame>,
    max_stack: usize,
    ops: Vec<Op>,
    br_tables: Vec<BranchTarget>,
    cur_fuel_op: Option<usize>,
    cur_block_ops: u32,
}

impl<'a> FuncValidator<'a> {
    #[inline]
    fn err(&self, msg: impl Into<String>) -> ContainerError {
        ContainerError::Validation(format!("func {}: {}", self.func_idx, msg.into()))
    }

    #[inline]
    fn emit(&mut self, op: Op) -> usize {
        let idx = self.ops.len();
        self.ops.push(op);
        if !matches!(op, Op::ConsumeFuel(_)) {
            self.cur_block_ops = self.cur_block_ops.saturating_add(1);
            if self.cur_block_ops >= 4096 {
                self.begin_fuel_block();
            }
        }
        idx
    }

    fn flush_fuel(&mut self) {
        if let Some(idx) = self.cur_fuel_op.take() {
            let cost = self.cur_block_ops.max(1);
            self.ops[idx] = Op::ConsumeFuel(cost);
        }
        self.cur_block_ops = 0;
    }

    fn begin_fuel_block(&mut self) {
        self.flush_fuel();
        let idx = self.ops.len();
        self.ops.push(Op::ConsumeFuel(1));
        self.cur_fuel_op = Some(idx);
        self.cur_block_ops = 0;
    }

    #[inline]
    fn push_val(&mut self, ty: Option<ValType>) {
        self.vals.push(ty);
        if self.vals.len() > self.max_stack {
            self.max_stack = self.vals.len();
        }
    }

    #[inline]
    fn push_vals(&mut self, tys: &[ValType]) {
        for &t in tys {
            self.push_val(Some(t));
        }
    }

    fn pop_val(&mut self) -> Result<Option<ValType>, ContainerError> {
        let top = self
            .ctrls
            .last()
            .ok_or_else(|| self.err("control stack empty"))?;
        if self.vals.len() == top.height {
            if top.unreachable {
                return Ok(None);
            }
            return Err(self.err("operand stack underflow"));
        }
        Ok(self.vals.pop().unwrap())
    }

    fn pop_expect(&mut self, expected: ValType) -> Result<Option<ValType>, ContainerError> {
        let actual = self.pop_val()?;
        match actual {
            None => Ok(Some(expected)),
            Some(t) if t == expected => Ok(Some(t)),
            Some(other) => Err(self.err(format!(
                "type mismatch: expected {expected:?}, got {other:?}"
            ))),
        }
    }

    fn pop_vals(&mut self, expected: &[ValType]) -> Result<(), ContainerError> {
        for &t in expected.iter().rev() {
            self.pop_expect(t)?;
        }
        Ok(())
    }

    fn mark_unreachable(&mut self) {
        let top = self.ctrls.last_mut().unwrap();
        self.vals.truncate(top.height);
        top.unreachable = true;
    }

    fn is_unreachable(&self) -> bool {
        self.ctrls.last().is_some_and(|c| c.unreachable)
    }

    fn read_block_type(
        &self,
        r: &mut Reader<'_>,
    ) -> Result<(Vec<ValType>, Vec<ValType>), ContainerError> {
        let first = r
            .bytes
            .get(r.pos)
            .copied()
            .ok_or_else(|| r.err("unexpected EOF in blocktype"))?;
        if first == 0x40 {
            r.pos += 1;
            return Ok((Vec::new(), Vec::new()));
        }
        if let Some(vt) = ValType::from_byte(first) {
            r.pos += 1;
            return Ok((Vec::new(), vec![vt]));
        }
        let s = r.read_s33_leb()?;
        if s < 0 {
            return Err(self.err(format!("invalid negative blocktype {s}")));
        }
        let fty = self
            .types
            .get(s as usize)
            .ok_or_else(|| self.err(format!("blocktype index {s} out of bounds")))?;
        Ok((fty.params.to_vec(), fty.results.to_vec()))
    }

    fn resolve_target(&self, depth: u32) -> Result<(usize, BranchTarget), ContainerError> {
        let d = depth as usize;
        if d >= self.ctrls.len() {
            return Err(self.err(format!("branch depth {depth} out of bounds")));
        }
        let target_idx = self.ctrls.len() - 1 - d;
        let frame = &self.ctrls[target_idx];
        let arity = frame.label_types().len();
        let unwind = if self.is_unreachable() {
            0
        } else {
            self.vals.len().saturating_sub(frame.height + arity)
        };
        let pc = if frame.kind == BlockKind::Loop {
            frame.loop_pc
        } else {
            u32::MAX
        };
        Ok((
            target_idx,
            BranchTarget {
                pc,
                arity: arity as u16,
                unwind: unwind as u16,
            },
        ))
    }

    fn read_memarg(&self, r: &mut Reader<'_>, max_align_log2: u32) -> Result<u32, ContainerError> {
        let align = r.read_u32_leb()?;
        if align > max_align_log2 {
            return Err(self.err(format!(
                "memarg alignment 2^{align} exceeds natural alignment 2^{max_align_log2}"
            )));
        }
        r.read_u32_leb()
    }
}

#[allow(clippy::too_many_arguments)]
fn validate_function(
    func_idx: u32,
    type_idx: u32,
    body: &crate::wasm::decode::FuncBodyRaw,
    types: &[FuncType],
    all_func_types: &[u32],
    globals: &[GlobalDef],
    has_table: bool,
    data_count: usize,
) -> Result<ValidatedFunc, ContainerError> {
    let fty = &types[type_idx as usize];
    let num_params = fty.params.len();
    let mut locals = fty.params.to_vec();
    for &(n, vt) in &body.locals {
        for _ in 0..n {
            locals.push(vt);
        }
    }
    let num_locals = locals.len();

    let mut v = FuncValidator {
        func_idx,
        types,
        all_func_types,
        globals,
        has_table,
        data_count,
        locals,
        vals: Vec::with_capacity(64),
        ctrls: Vec::with_capacity(16),
        max_stack: 0,
        ops: Vec::with_capacity(body.code.len() + 8),
        br_tables: Vec::new(),
        cur_fuel_op: None,
        cur_block_ops: 0,
    };

    v.ctrls.push(CtrlFrame {
        kind: BlockKind::Function,
        start_types: Vec::new(),
        end_types: fty.results.to_vec(),
        height: 0,
        unreachable: false,
        loop_pc: 0,
        if_false_op: None,
        else_end_op: None,
        pending_end_patches: Vec::new(),
    });
    v.begin_fuel_block();

    let mut r = Reader::new(&body.code, 0);
    while !r.is_eof() {
        let byte = r.read_u8()?;
        let dead = v.is_unreachable();
        match byte {
            0x00 => {
                if !dead {
                    v.emit(Op::Unreachable);
                }
                v.mark_unreachable();
            }
            0x01 => {}
            0x02 => {
                let (st, et) = v.read_block_type(&mut r)?;
                v.pop_vals(&st)?;
                let height = v.vals.len();
                v.push_vals(&st);
                v.ctrls.push(CtrlFrame {
                    kind: BlockKind::Block,
                    start_types: st,
                    end_types: et,
                    height,
                    unreachable: false,
                    loop_pc: 0,
                    if_false_op: None,
                    else_end_op: None,
                    pending_end_patches: Vec::new(),
                });
            }
            0x03 => {
                let (st, et) = v.read_block_type(&mut r)?;
                v.pop_vals(&st)?;
                let height = v.vals.len();
                v.push_vals(&st);
                v.flush_fuel();
                let loop_pc = v.ops.len() as u32;
                v.begin_fuel_block();
                v.ctrls.push(CtrlFrame {
                    kind: BlockKind::Loop,
                    start_types: st,
                    end_types: et,
                    height,
                    unreachable: false,
                    loop_pc,
                    if_false_op: None,
                    else_end_op: None,
                    pending_end_patches: Vec::new(),
                });
            }
            0x04 => {
                let (st, et) = v.read_block_type(&mut r)?;
                v.pop_expect(ValType::I32)?;
                v.pop_vals(&st)?;
                let height = v.vals.len();
                v.push_vals(&st);
                let if_op = if !dead {
                    Some(v.emit(Op::BrIf(BranchTarget {
                        pc: u32::MAX,
                        arity: 0,
                        unwind: 0,
                    })))
                } else {
                    None
                };
                // QUIRK: `if` jumps to `else`/`end` when condition is ZERO; encoded via `I32Eqz` + `BrIf`.
                let if_false_op = if let Some(placeholder) = if_op {
                    v.ops[placeholder] = Op::I32Eqz;
                    Some(v.emit(Op::BrIf(BranchTarget {
                        pc: u32::MAX,
                        arity: 0,
                        unwind: 0,
                    })))
                } else {
                    None
                };
                v.ctrls.push(CtrlFrame {
                    kind: BlockKind::If,
                    start_types: st,
                    end_types: et,
                    height,
                    unreachable: false,
                    loop_pc: 0,
                    if_false_op,
                    else_end_op: None,
                    pending_end_patches: Vec::new(),
                });
            }
            0x05 => {
                let end_types = {
                    let top = v
                        .ctrls
                        .last()
                        .ok_or_else(|| v.err("else without matching if"))?;
                    if top.kind != BlockKind::If {
                        return Err(v.err("else without matching if"));
                    }
                    top.end_types.clone()
                };
                v.pop_vals(&end_types)?;
                let mut frame = v.ctrls.pop().unwrap();
                if v.vals.len() != frame.height {
                    return Err(v.err("stack height mismatch at else"));
                }
                let else_end_op = if !frame.unreachable {
                    Some(v.emit(Op::Br(BranchTarget {
                        pc: u32::MAX,
                        arity: 0,
                        unwind: 0,
                    })))
                } else {
                    None
                };
                v.flush_fuel();
                let else_pc = v.ops.len() as u32;
                if let Some(idx) = frame.if_false_op.take()
                    && let Op::BrIf(ref mut bt) = v.ops[idx]
                {
                    bt.pc = else_pc;
                }
                v.begin_fuel_block();
                v.push_vals(&frame.start_types);
                frame.kind = BlockKind::Else;
                frame.unreachable = false;
                frame.else_end_op = else_end_op;
                v.ctrls.push(frame);
            }
            0x0B => {
                let end_types = {
                    let top = v
                        .ctrls
                        .last()
                        .ok_or_else(|| v.err("unexpected end opcode"))?;
                    if top.kind == BlockKind::If && top.start_types != top.end_types {
                        return Err(v.err("if without else must have identical param/result types"));
                    }
                    top.end_types.clone()
                };
                v.pop_vals(&end_types)?;
                let frame = v.ctrls.pop().unwrap();
                if v.vals.len() != frame.height {
                    return Err(v.err("stack height mismatch at block end"));
                }
                v.flush_fuel();
                let end_pc = v.ops.len() as u32;
                if let Some(idx) = frame.if_false_op
                    && let Op::BrIf(ref mut bt) = v.ops[idx]
                {
                    bt.pc = end_pc;
                }
                if let Some(idx) = frame.else_end_op
                    && let Op::Br(ref mut bt) = v.ops[idx]
                {
                    bt.pc = end_pc;
                }
                for patch in frame.pending_end_patches {
                    match patch {
                        PendingPatch::OpBr(idx) => {
                            if let Op::Br(ref mut bt) = v.ops[idx] {
                                bt.pc = end_pc;
                            }
                        }
                        PendingPatch::OpBrIf(idx) => {
                            if let Op::BrIf(ref mut bt) = v.ops[idx] {
                                bt.pc = end_pc;
                            }
                        }
                        PendingPatch::BrTableDefault(idx) => {
                            if let Op::BrTable {
                                ref mut default, ..
                            } = v.ops[idx]
                            {
                                default.pc = end_pc;
                            }
                        }
                        PendingPatch::BrTableEntry(idx) => {
                            v.br_tables[idx].pc = end_pc;
                        }
                    }
                }
                if frame.kind == BlockKind::Function {
                    v.emit(Op::Return);
                    if !r.is_eof() {
                        return Err(v.err("trailing bytes after function end"));
                    }
                    break;
                }
                v.push_vals(&frame.end_types);
                v.begin_fuel_block();
            }
            0x0C => {
                let depth = r.read_u32_leb()?;
                let (tidx, bt) = v.resolve_target(depth)?;
                let lt = v.ctrls[tidx].label_types().to_vec();
                v.pop_vals(&lt)?;
                if !dead {
                    let op_idx = v.emit(Op::Br(bt));
                    if bt.pc == u32::MAX {
                        v.ctrls[tidx]
                            .pending_end_patches
                            .push(PendingPatch::OpBr(op_idx));
                    }
                }
                v.mark_unreachable();
            }
            0x0D => {
                let depth = r.read_u32_leb()?;
                v.pop_expect(ValType::I32)?;
                let (tidx, bt) = v.resolve_target(depth)?;
                let lt = v.ctrls[tidx].label_types().to_vec();
                v.pop_vals(&lt)?;
                v.push_vals(&lt);
                if !dead {
                    let op_idx = v.emit(Op::BrIf(bt));
                    if bt.pc == u32::MAX {
                        v.ctrls[tidx]
                            .pending_end_patches
                            .push(PendingPatch::OpBrIf(op_idx));
                    }
                }
            }
            0x0E => {
                let count = r.read_u32_leb()? as usize;
                let mut depths = Vec::with_capacity(count.min(256));
                for _ in 0..count {
                    depths.push(r.read_u32_leb()?);
                }
                let default_depth = r.read_u32_leb()?;
                v.pop_expect(ValType::I32)?;

                let (def_idx, def_bt) = v.resolve_target(default_depth)?;
                let expected_lt = v.ctrls[def_idx].label_types().to_vec();

                let table_off = v.br_tables.len() as u32;
                let mut pending_entries = Vec::with_capacity(depths.len());
                for d in depths {
                    let (ti, bt) = v.resolve_target(d)?;
                    if v.ctrls[ti].label_types() != expected_lt.as_slice() {
                        return Err(v.err("br_table target label types mismatch"));
                    }
                    if !dead {
                        let entry_idx = v.br_tables.len();
                        v.br_tables.push(bt);
                        if bt.pc == u32::MAX {
                            pending_entries.push((ti, entry_idx));
                        }
                    }
                }
                v.pop_vals(&expected_lt)?;
                if !dead {
                    let op_idx = v.emit(Op::BrTable {
                        targets_off: table_off,
                        targets_len: count as u32,
                        default: def_bt,
                    });
                    if def_bt.pc == u32::MAX {
                        v.ctrls[def_idx]
                            .pending_end_patches
                            .push(PendingPatch::BrTableDefault(op_idx));
                    }
                    for (ti, entry_idx) in pending_entries {
                        v.ctrls[ti]
                            .pending_end_patches
                            .push(PendingPatch::BrTableEntry(entry_idx));
                    }
                }
                v.mark_unreachable();
            }
            0x0F => {
                let ret_types = v.ctrls[0].end_types.clone();
                v.pop_vals(&ret_types)?;
                if !dead {
                    v.emit(Op::Return);
                }
                v.mark_unreachable();
            }
            0x10 => {
                let callee = r.read_u32_leb()?;
                let tidx = *v
                    .all_func_types
                    .get(callee as usize)
                    .ok_or_else(|| v.err(format!("call target {callee} out of bounds")))?;
                let cty = &v.types[tidx as usize];
                v.pop_vals(&cty.params)?;
                v.push_vals(&cty.results);
                if !dead {
                    v.emit(Op::Call(callee));
                }
            }
            0x11 => {
                let tidx = r.read_u32_leb()?;
                let table_idx = r.read_u32_leb()?;
                if !v.has_table || table_idx != 0 {
                    return Err(v.err("call_indirect references missing or non-zero table"));
                }
                let cty = v
                    .types
                    .get(tidx as usize)
                    .ok_or_else(|| v.err(format!("call_indirect type {tidx} out of bounds")))?;
                v.pop_expect(ValType::I32)?;
                v.pop_vals(&cty.params)?;
                v.push_vals(&cty.results);
                if !dead {
                    v.emit(Op::CallIndirect { type_idx: tidx });
                }
            }
            0x1A => {
                v.pop_val()?;
                if !dead {
                    v.emit(Op::Drop);
                }
            }
            0x1B => {
                v.pop_expect(ValType::I32)?;
                let t1 = v.pop_val()?;
                let t2 = v.pop_val()?;
                let res = match (t1, t2) {
                    (Some(a), Some(b)) if a != b => {
                        return Err(v.err(format!("select type mismatch: {a:?} vs {b:?}")));
                    }
                    (Some(a), _) => Some(a),
                    (None, b) => b,
                };
                v.push_val(res);
                if !dead {
                    v.emit(Op::Select);
                }
            }
            0x1C => {
                let cnt = r.read_u32_leb()?;
                if cnt != 1 {
                    return Err(v.err("typed select must specify exactly 1 type"));
                }
                let ty = r.read_valtype()?;
                v.pop_expect(ValType::I32)?;
                v.pop_expect(ty)?;
                v.pop_expect(ty)?;
                v.push_val(Some(ty));
                if !dead {
                    v.emit(Op::Select);
                }
            }
            0x20 => {
                let idx = r.read_u32_leb()?;
                let ty = *v
                    .locals
                    .get(idx as usize)
                    .ok_or_else(|| v.err(format!("local.get {idx} out of bounds")))?;
                v.push_val(Some(ty));
                if !dead {
                    v.emit(Op::LocalGet(idx));
                }
            }
            0x21 => {
                let idx = r.read_u32_leb()?;
                let ty = *v
                    .locals
                    .get(idx as usize)
                    .ok_or_else(|| v.err(format!("local.set {idx} out of bounds")))?;
                v.pop_expect(ty)?;
                if !dead {
                    v.emit(Op::LocalSet(idx));
                }
            }
            0x22 => {
                let idx = r.read_u32_leb()?;
                let ty = *v
                    .locals
                    .get(idx as usize)
                    .ok_or_else(|| v.err(format!("local.tee {idx} out of bounds")))?;
                v.pop_expect(ty)?;
                v.push_val(Some(ty));
                if !dead {
                    v.emit(Op::LocalTee(idx));
                }
            }
            0x23 => {
                let idx = r.read_u32_leb()?;
                let g = v
                    .globals
                    .get(idx as usize)
                    .ok_or_else(|| v.err(format!("global.get {idx} out of bounds")))?;
                v.push_val(Some(g.val_type));
                if !dead {
                    v.emit(Op::GlobalGet(idx));
                }
            }
            0x24 => {
                let idx = r.read_u32_leb()?;
                let g = v
                    .globals
                    .get(idx as usize)
                    .ok_or_else(|| v.err(format!("global.set {idx} out of bounds")))?;
                if !g.mutable {
                    return Err(v.err(format!("global.set on immutable global {idx}")));
                }
                v.pop_expect(g.val_type)?;
                if !dead {
                    v.emit(Op::GlobalSet(idx));
                }
            }
            0x28..=0x35 => {
                let (max_align, res_ty, make_op): (u32, ValType, fn(u32) -> Op) = match byte {
                    0x28 => (2, ValType::I32, Op::I32Load),
                    0x29 => (3, ValType::I64, Op::I64Load),
                    0x2A => (2, ValType::F32, Op::F32Load),
                    0x2B => (3, ValType::F64, Op::F64Load),
                    0x2C => (0, ValType::I32, Op::I32Load8S),
                    0x2D => (0, ValType::I32, Op::I32Load8U),
                    0x2E => (1, ValType::I32, Op::I32Load16S),
                    0x2F => (1, ValType::I32, Op::I32Load16U),
                    0x30 => (0, ValType::I64, Op::I64Load8S),
                    0x31 => (0, ValType::I64, Op::I64Load8U),
                    0x32 => (1, ValType::I64, Op::I64Load16S),
                    0x33 => (1, ValType::I64, Op::I64Load16U),
                    0x34 => (2, ValType::I64, Op::I64Load32S),
                    0x35 => (2, ValType::I64, Op::I64Load32U),
                    _ => unreachable!(),
                };
                let off = v.read_memarg(&mut r, max_align)?;
                v.pop_expect(ValType::I32)?;
                v.push_val(Some(res_ty));
                if !dead {
                    v.emit(make_op(off));
                }
            }
            0x36..=0x3E => {
                let (max_align, val_ty, make_op): (u32, ValType, fn(u32) -> Op) = match byte {
                    0x36 => (2, ValType::I32, Op::I32Store),
                    0x37 => (3, ValType::I64, Op::I64Store),
                    0x38 => (2, ValType::F32, Op::F32Store),
                    0x39 => (3, ValType::F64, Op::F64Store),
                    0x3A => (0, ValType::I32, Op::I32Store8),
                    0x3B => (1, ValType::I32, Op::I32Store16),
                    0x3C => (0, ValType::I64, Op::I64Store8),
                    0x3D => (1, ValType::I64, Op::I64Store16),
                    0x3E => (2, ValType::I64, Op::I64Store32),
                    _ => unreachable!(),
                };
                let off = v.read_memarg(&mut r, max_align)?;
                v.pop_expect(val_ty)?;
                v.pop_expect(ValType::I32)?;
                if !dead {
                    v.emit(make_op(off));
                }
            }
            0x3F => {
                if r.read_u8()? != 0 {
                    return Err(v.err("memory.size non-zero memory index"));
                }
                v.push_val(Some(ValType::I32));
                if !dead {
                    v.emit(Op::MemorySize);
                }
            }
            0x40 => {
                if r.read_u8()? != 0 {
                    return Err(v.err("memory.grow non-zero memory index"));
                }
                v.pop_expect(ValType::I32)?;
                v.push_val(Some(ValType::I32));
                if !dead {
                    v.emit(Op::MemoryGrow);
                }
            }
            0x41 => {
                let c = r.read_i32_leb()?;
                v.push_val(Some(ValType::I32));
                if !dead {
                    v.emit(Op::I32Const(c));
                }
            }
            0x42 => {
                let c = r.read_i64_leb()?;
                v.push_val(Some(ValType::I64));
                if !dead {
                    v.emit(Op::I64Const(c));
                }
            }
            0x43 => {
                let bits = r.read_f32_bits()?;
                v.push_val(Some(ValType::F32));
                if !dead {
                    v.emit(Op::F32Const(bits));
                }
            }
            0x44 => {
                let bits = r.read_f64_bits()?;
                v.push_val(Some(ValType::F64));
                if !dead {
                    v.emit(Op::F64Const(bits));
                }
            }
            0x45 => {
                v.pop_expect(ValType::I32)?;
                v.push_val(Some(ValType::I32));
                if !dead {
                    v.emit(Op::I32Eqz);
                }
            }
            0x46..=0x4F => {
                v.pop_expect(ValType::I32)?;
                v.pop_expect(ValType::I32)?;
                v.push_val(Some(ValType::I32));
                if !dead {
                    v.emit(match byte {
                        0x46 => Op::I32Eq,
                        0x47 => Op::I32Ne,
                        0x48 => Op::I32LtS,
                        0x49 => Op::I32LtU,
                        0x4A => Op::I32GtS,
                        0x4B => Op::I32GtU,
                        0x4C => Op::I32LeS,
                        0x4D => Op::I32LeU,
                        0x4E => Op::I32GeS,
                        0x4F => Op::I32GeU,
                        _ => unreachable!(),
                    });
                }
            }
            0x50 => {
                v.pop_expect(ValType::I64)?;
                v.push_val(Some(ValType::I32));
                if !dead {
                    v.emit(Op::I64Eqz);
                }
            }
            0x51..=0x5A => {
                v.pop_expect(ValType::I64)?;
                v.pop_expect(ValType::I64)?;
                v.push_val(Some(ValType::I32));
                if !dead {
                    v.emit(match byte {
                        0x51 => Op::I64Eq,
                        0x52 => Op::I64Ne,
                        0x53 => Op::I64LtS,
                        0x54 => Op::I64LtU,
                        0x55 => Op::I64GtS,
                        0x56 => Op::I64GtU,
                        0x57 => Op::I64LeS,
                        0x58 => Op::I64LeU,
                        0x59 => Op::I64GeS,
                        0x5A => Op::I64GeU,
                        _ => unreachable!(),
                    });
                }
            }
            0x5B..=0x60 => {
                v.pop_expect(ValType::F32)?;
                v.pop_expect(ValType::F32)?;
                v.push_val(Some(ValType::I32));
                if !dead {
                    v.emit(match byte {
                        0x5B => Op::F32Eq,
                        0x5C => Op::F32Ne,
                        0x5D => Op::F32Lt,
                        0x5E => Op::F32Gt,
                        0x5F => Op::F32Le,
                        0x60 => Op::F32Ge,
                        _ => unreachable!(),
                    });
                }
            }
            0x61..=0x66 => {
                v.pop_expect(ValType::F64)?;
                v.pop_expect(ValType::F64)?;
                v.push_val(Some(ValType::I32));
                if !dead {
                    v.emit(match byte {
                        0x61 => Op::F64Eq,
                        0x62 => Op::F64Ne,
                        0x63 => Op::F64Lt,
                        0x64 => Op::F64Gt,
                        0x65 => Op::F64Le,
                        0x66 => Op::F64Ge,
                        _ => unreachable!(),
                    });
                }
            }
            0x67..=0x69 => {
                v.pop_expect(ValType::I32)?;
                v.push_val(Some(ValType::I32));
                if !dead {
                    v.emit(match byte {
                        0x67 => Op::I32Clz,
                        0x68 => Op::I32Ctz,
                        0x69 => Op::I32Popcnt,
                        _ => unreachable!(),
                    });
                }
            }
            0x6A..=0x78 => {
                v.pop_expect(ValType::I32)?;
                v.pop_expect(ValType::I32)?;
                v.push_val(Some(ValType::I32));
                if !dead {
                    v.emit(match byte {
                        0x6A => Op::I32Add,
                        0x6B => Op::I32Sub,
                        0x6C => Op::I32Mul,
                        0x6D => Op::I32DivS,
                        0x6E => Op::I32DivU,
                        0x6F => Op::I32RemS,
                        0x70 => Op::I32RemU,
                        0x71 => Op::I32And,
                        0x72 => Op::I32Or,
                        0x73 => Op::I32Xor,
                        0x74 => Op::I32Shl,
                        0x75 => Op::I32ShrS,
                        0x76 => Op::I32ShrU,
                        0x77 => Op::I32Rotl,
                        0x78 => Op::I32Rotr,
                        _ => unreachable!(),
                    });
                }
            }
            0x79..=0x7B => {
                v.pop_expect(ValType::I64)?;
                v.push_val(Some(ValType::I64));
                if !dead {
                    v.emit(match byte {
                        0x79 => Op::I64Clz,
                        0x7A => Op::I64Ctz,
                        0x7B => Op::I64Popcnt,
                        _ => unreachable!(),
                    });
                }
            }
            0x7C..=0x8A => {
                v.pop_expect(ValType::I64)?;
                v.pop_expect(ValType::I64)?;
                v.push_val(Some(ValType::I64));
                if !dead {
                    v.emit(match byte {
                        0x7C => Op::I64Add,
                        0x7D => Op::I64Sub,
                        0x7E => Op::I64Mul,
                        0x7F => Op::I64DivS,
                        0x80 => Op::I64DivU,
                        0x81 => Op::I64RemS,
                        0x82 => Op::I64RemU,
                        0x83 => Op::I64And,
                        0x84 => Op::I64Or,
                        0x85 => Op::I64Xor,
                        0x86 => Op::I64Shl,
                        0x87 => Op::I64ShrS,
                        0x88 => Op::I64ShrU,
                        0x89 => Op::I64Rotl,
                        0x8A => Op::I64Rotr,
                        _ => unreachable!(),
                    });
                }
            }
            0x8B..=0x91 => {
                v.pop_expect(ValType::F32)?;
                v.push_val(Some(ValType::F32));
                if !dead {
                    v.emit(match byte {
                        0x8B => Op::F32Abs,
                        0x8C => Op::F32Neg,
                        0x8D => Op::F32Ceil,
                        0x8E => Op::F32Floor,
                        0x8F => Op::F32Trunc,
                        0x90 => Op::F32Nearest,
                        0x91 => Op::F32Sqrt,
                        _ => unreachable!(),
                    });
                }
            }
            0x92..=0x98 => {
                v.pop_expect(ValType::F32)?;
                v.pop_expect(ValType::F32)?;
                v.push_val(Some(ValType::F32));
                if !dead {
                    v.emit(match byte {
                        0x92 => Op::F32Add,
                        0x93 => Op::F32Sub,
                        0x94 => Op::F32Mul,
                        0x95 => Op::F32Div,
                        0x96 => Op::F32Min,
                        0x97 => Op::F32Max,
                        0x98 => Op::F32Copysign,
                        _ => unreachable!(),
                    });
                }
            }
            0x99..=0x9F => {
                v.pop_expect(ValType::F64)?;
                v.push_val(Some(ValType::F64));
                if !dead {
                    v.emit(match byte {
                        0x99 => Op::F64Abs,
                        0x9A => Op::F64Neg,
                        0x9B => Op::F64Ceil,
                        0x9C => Op::F64Floor,
                        0x9D => Op::F64Trunc,
                        0x9E => Op::F64Nearest,
                        0x9F => Op::F64Sqrt,
                        _ => unreachable!(),
                    });
                }
            }
            0xA0..=0xA6 => {
                v.pop_expect(ValType::F64)?;
                v.pop_expect(ValType::F64)?;
                v.push_val(Some(ValType::F64));
                if !dead {
                    v.emit(match byte {
                        0xA0 => Op::F64Add,
                        0xA1 => Op::F64Sub,
                        0xA2 => Op::F64Mul,
                        0xA3 => Op::F64Div,
                        0xA4 => Op::F64Min,
                        0xA5 => Op::F64Max,
                        0xA6 => Op::F64Copysign,
                        _ => unreachable!(),
                    });
                }
            }
            0xA7..=0xC4 => {
                let (in_ty, out_ty, op) = match byte {
                    0xA7 => (ValType::I64, ValType::I32, Op::I32WrapI64),
                    0xA8 => (ValType::F32, ValType::I32, Op::I32TruncF32S),
                    0xA9 => (ValType::F32, ValType::I32, Op::I32TruncF32U),
                    0xAA => (ValType::F64, ValType::I32, Op::I32TruncF64S),
                    0xAB => (ValType::F64, ValType::I32, Op::I32TruncF64U),
                    0xAC => (ValType::I32, ValType::I64, Op::I64ExtendI32S),
                    0xAD => (ValType::I32, ValType::I64, Op::I64ExtendI32U),
                    0xAE => (ValType::F32, ValType::I64, Op::I64TruncF32S),
                    0xAF => (ValType::F32, ValType::I64, Op::I64TruncF32U),
                    0xB0 => (ValType::F64, ValType::I64, Op::I64TruncF64S),
                    0xB1 => (ValType::F64, ValType::I64, Op::I64TruncF64U),
                    0xB2 => (ValType::I32, ValType::F32, Op::F32ConvertI32S),
                    0xB3 => (ValType::I32, ValType::F32, Op::F32ConvertI32U),
                    0xB4 => (ValType::I64, ValType::F32, Op::F32ConvertI64S),
                    0xB5 => (ValType::I64, ValType::F32, Op::F32ConvertI64U),
                    0xB6 => (ValType::F64, ValType::F32, Op::F32DemoteF64),
                    0xB7 => (ValType::I32, ValType::F64, Op::F64ConvertI32S),
                    0xB8 => (ValType::I32, ValType::F64, Op::F64ConvertI32U),
                    0xB9 => (ValType::I64, ValType::F64, Op::F64ConvertI64S),
                    0xBA => (ValType::I64, ValType::F64, Op::F64ConvertI64U),
                    0xBB => (ValType::F32, ValType::F64, Op::F64PromoteF32),
                    0xBC => (ValType::F32, ValType::I32, Op::I32ReinterpretF32),
                    0xBD => (ValType::F64, ValType::I64, Op::I64ReinterpretF64),
                    0xBE => (ValType::I32, ValType::F32, Op::F32ReinterpretI32),
                    0xBF => (ValType::I64, ValType::F64, Op::F64ReinterpretI64),
                    0xC0 => (ValType::I32, ValType::I32, Op::I32Extend8S),
                    0xC1 => (ValType::I32, ValType::I32, Op::I32Extend16S),
                    0xC2 => (ValType::I64, ValType::I64, Op::I64Extend8S),
                    0xC3 => (ValType::I64, ValType::I64, Op::I64Extend16S),
                    0xC4 => (ValType::I64, ValType::I64, Op::I64Extend32S),
                    _ => unreachable!(),
                };
                v.pop_expect(in_ty)?;
                v.push_val(Some(out_ty));
                if !dead {
                    v.emit(op);
                }
            }
            0xFC => {
                let sub = r.read_u32_leb()?;
                match sub {
                    0..=7 => {
                        let (in_ty, out_ty, op) = match sub {
                            0 => (ValType::F32, ValType::I32, Op::I32TruncSatF32S),
                            1 => (ValType::F32, ValType::I32, Op::I32TruncSatF32U),
                            2 => (ValType::F64, ValType::I32, Op::I32TruncSatF64S),
                            3 => (ValType::F64, ValType::I32, Op::I32TruncSatF64U),
                            4 => (ValType::F32, ValType::I64, Op::I64TruncSatF32S),
                            5 => (ValType::F32, ValType::I64, Op::I64TruncSatF32U),
                            6 => (ValType::F64, ValType::I64, Op::I64TruncSatF64S),
                            7 => (ValType::F64, ValType::I64, Op::I64TruncSatF64U),
                            _ => unreachable!(),
                        };
                        v.pop_expect(in_ty)?;
                        v.push_val(Some(out_ty));
                        if !dead {
                            v.emit(op);
                        }
                    }
                    8 => {
                        let seg_idx = r.read_u32_leb()?;
                        let mem_idx = r.read_u8()?;
                        if mem_idx != 0 || seg_idx as usize >= v.data_count {
                            return Err(v.err("memory.init invalid segment or memory index"));
                        }
                        v.pop_expect(ValType::I32)?;
                        v.pop_expect(ValType::I32)?;
                        v.pop_expect(ValType::I32)?;
                        if !dead {
                            v.emit(Op::MemoryInit(seg_idx));
                        }
                    }
                    9 => {
                        let seg_idx = r.read_u32_leb()?;
                        if seg_idx as usize >= v.data_count {
                            return Err(v.err("data.drop invalid segment index"));
                        }
                        if !dead {
                            v.emit(Op::DataDrop(seg_idx));
                        }
                    }
                    10 => {
                        let dst = r.read_u8()?;
                        let src = r.read_u8()?;
                        if dst != 0 || src != 0 {
                            return Err(v.err("memory.copy non-zero memory index"));
                        }
                        v.pop_expect(ValType::I32)?;
                        v.pop_expect(ValType::I32)?;
                        v.pop_expect(ValType::I32)?;
                        if !dead {
                            v.emit(Op::MemoryCopy);
                        }
                    }
                    11 => {
                        let dst = r.read_u8()?;
                        if dst != 0 {
                            return Err(v.err("memory.fill non-zero memory index"));
                        }
                        v.pop_expect(ValType::I32)?;
                        v.pop_expect(ValType::I32)?;
                        v.pop_expect(ValType::I32)?;
                        if !dead {
                            v.emit(Op::MemoryFill);
                        }
                    }
                    other => {
                        return Err(v.err(format!("unsupported 0xFC sub-opcode {other}")));
                    }
                }
            }
            other => {
                return Err(v.err(format!(
                    "forbidden or unsupported wasm opcode 0x{other:02X}"
                )));
            }
        }
    }

    if !v.ctrls.is_empty() {
        return Err(v.err("unclosed control block before EOF"));
    }

    let frame_slots = num_locals + v.max_stack;
    if frame_slots > crate::limits::VALUE_STACK_SLOTS {
        return Err(ContainerError::Validation(format!(
            "func {func_idx} static frame ({} bytes) exceeds value stack limit ({} bytes)",
            frame_slots * 8,
            crate::limits::VALUE_STACK_BYTES
        )));
    }

    Ok(ValidatedFunc {
        type_idx,
        num_params: num_params as u16,
        num_locals: num_locals as u16,
        max_stack: v.max_stack as u16,
        ops: v.ops.into_boxed_slice(),
        br_tables: v.br_tables.into_boxed_slice(),
    })
}
