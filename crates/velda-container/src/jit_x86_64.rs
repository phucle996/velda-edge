use std::mem::offset_of;

use crate::error::{ContainerError, ContainerTrap};
use crate::host::{ContainerHostCtx, HostDispatch};
use crate::memory::ContainerArena;
use crate::validator::{BranchTarget, Op, ValidatedModule};
use crate::vm::{
    wasm_f32_max, wasm_f32_min, wasm_f64_max, wasm_f64_min, wasm_i32_trunc_f32_s,
    wasm_i32_trunc_f32_u, wasm_i32_trunc_f64_s, wasm_i32_trunc_f64_u, wasm_i64_trunc_f32_s,
    wasm_i64_trunc_f32_u, wasm_i64_trunc_f64_s, wasm_i64_trunc_f64_u,
};

const TRAP_OUT_OF_FUEL: u32 = 1;
const TRAP_OOB_MEMORY: u32 = 2;
const TRAP_RODATA_WRITE: u32 = 3;
const TRAP_DIV_BY_ZERO: u32 = 4;
const TRAP_INT_OVERFLOW: u32 = 5;
const TRAP_INVALID_FLOAT_INT: u32 = 6;
const TRAP_UNREACHABLE: u32 = 7;
const TRAP_CALL_DEPTH: u32 = 8;
const TRAP_STACK_OVERFLOW: u32 = 9;
const TRAP_INDIRECT_UNDEF: u32 = 10;
const TRAP_INDIRECT_TYPE: u32 = 11;
const TRAP_HOST: u32 = 12;

#[repr(C)]
pub(crate) struct NativeExecCtx {
    trampoline_rsp: usize,
    guest_rsp: usize,
    mem_base: *mut u8,
    mem_len: u64,
    writable_len: u64,
    rodata_end: u64,
    vsp: *mut u64,
    lbase: *mut u64,
    stack_limit: *mut u64,
    fuel: u64,
    total_fuel_rem: u64,
    globals_ptr: *mut u64,
    dirty_bitmap_ptr: *mut u64,
    table_ptrs: *const usize,
    table_types: *const u32,
    table_len: u64,
    call_depth: u32,
    max_call_depth: u32,
    host_trampoline: usize,
    slow_trampoline: usize,
    host_ctx: *mut ContainerHostCtx,
    arena_ptr: *mut ContainerArena,
    trap_kind: u32,
    trap_func: u32,
    trap_arg0: u64,
    trap_arg1: u64,
}

const OFF_TRAMPOLINE_RSP: i32 = offset_of!(NativeExecCtx, trampoline_rsp) as i32;
const OFF_GUEST_RSP: i32 = offset_of!(NativeExecCtx, guest_rsp) as i32;
const OFF_MEM_BASE: i32 = offset_of!(NativeExecCtx, mem_base) as i32;
const OFF_MEM_LEN: i32 = offset_of!(NativeExecCtx, mem_len) as i32;
const OFF_WRITABLE_LEN: i32 = offset_of!(NativeExecCtx, writable_len) as i32;
const OFF_RODATA_END: i32 = offset_of!(NativeExecCtx, rodata_end) as i32;
const OFF_VSP: i32 = offset_of!(NativeExecCtx, vsp) as i32;
const OFF_LBASE: i32 = offset_of!(NativeExecCtx, lbase) as i32;
const OFF_STACK_LIMIT: i32 = offset_of!(NativeExecCtx, stack_limit) as i32;
const OFF_FUEL: i32 = offset_of!(NativeExecCtx, fuel) as i32;
const OFF_TOTAL_FUEL_REM: i32 = offset_of!(NativeExecCtx, total_fuel_rem) as i32;
const OFF_GLOBALS_PTR: i32 = offset_of!(NativeExecCtx, globals_ptr) as i32;
const OFF_DIRTY_BITMAP: i32 = offset_of!(NativeExecCtx, dirty_bitmap_ptr) as i32;
const OFF_TABLE_PTRS: i32 = offset_of!(NativeExecCtx, table_ptrs) as i32;
const OFF_TABLE_TYPES: i32 = offset_of!(NativeExecCtx, table_types) as i32;
const OFF_TABLE_LEN: i32 = offset_of!(NativeExecCtx, table_len) as i32;
const OFF_CALL_DEPTH: i32 = offset_of!(NativeExecCtx, call_depth) as i32;
const OFF_MAX_CALL_DEPTH: i32 = offset_of!(NativeExecCtx, max_call_depth) as i32;
const OFF_HOST_TRAMPOLINE: i32 = offset_of!(NativeExecCtx, host_trampoline) as i32;
const OFF_SLOW_TRAMPOLINE: i32 = offset_of!(NativeExecCtx, slow_trampoline) as i32;
const OFF_TRAP_KIND: i32 = offset_of!(NativeExecCtx, trap_kind) as i32;
const OFF_TRAP_FUNC: i32 = offset_of!(NativeExecCtx, trap_func) as i32;
const OFF_TRAP_ARG0: i32 = offset_of!(NativeExecCtx, trap_arg0) as i32;
const OFF_TRAP_ARG1: i32 = offset_of!(NativeExecCtx, trap_arg1) as i32;

#[repr(u32)]
#[derive(Clone, Copy)]
enum SlowOp {
    I32Popcnt = 1,
    I64Popcnt = 2,
    F32Eq = 10,
    F32Ne = 11,
    F32Lt = 12,
    F32Gt = 13,
    F32Le = 14,
    F32Ge = 15,
    F64Eq = 16,
    F64Ne = 17,
    F64Lt = 18,
    F64Gt = 19,
    F64Le = 20,
    F64Ge = 21,
    F32Abs = 22,
    F32Neg = 23,
    F32Ceil = 24,
    F32Floor = 25,
    F32Trunc = 26,
    F32Nearest = 27,
    F32Sqrt = 28,
    F32Add = 29,
    F32Sub = 30,
    F32Mul = 31,
    F32Div = 32,
    F32Min = 33,
    F32Max = 34,
    F32Copysign = 35,
    F64Abs = 36,
    F64Neg = 37,
    F64Ceil = 38,
    F64Floor = 39,
    F64Trunc = 40,
    F64Nearest = 41,
    F64Sqrt = 42,
    F64Add = 43,
    F64Sub = 44,
    F64Mul = 45,
    F64Div = 46,
    F64Min = 47,
    F64Max = 48,
    F64Copysign = 49,
    I32TruncF32S = 50,
    I32TruncF32U = 51,
    I32TruncF64S = 52,
    I32TruncF64U = 53,
    I64TruncF32S = 54,
    I64TruncF32U = 55,
    I64TruncF64S = 56,
    I64TruncF64U = 57,
    F32ConvertI32S = 58,
    F32ConvertI32U = 59,
    F32ConvertI64S = 60,
    F32ConvertI64U = 61,
    F32DemoteF64 = 62,
    F64ConvertI32S = 63,
    F64ConvertI32U = 64,
    F64ConvertI64S = 65,
    F64ConvertI64U = 66,
    F64PromoteF32 = 67,
    I32TruncSatF32S = 68,
    I32TruncSatF32U = 69,
    I32TruncSatF64S = 70,
    I32TruncSatF64U = 71,
    I64TruncSatF32S = 72,
    I64TruncSatF32U = 73,
    I64TruncSatF64S = 74,
    I64TruncSatF64U = 75,
    MemoryCopy = 80,
    MemoryFill = 81,
    MemoryInit = 82,
    DataDrop = 83,
}

fn record_trap_in_ctx(ctx: &mut NativeExecCtx, trap: ContainerTrap) {
    match trap {
        ContainerTrap::OutOfFuel { func_idx, pc } => {
            ctx.trap_kind = TRAP_OUT_OF_FUEL;
            ctx.trap_func = func_idx;
            ctx.trap_arg0 = pc as u64;
        }
        ContainerTrap::OutOfBoundsMemory {
            addr,
            width,
            func_idx,
            ..
        } => {
            ctx.trap_kind = TRAP_OOB_MEMORY;
            ctx.trap_func = func_idx;
            ctx.trap_arg0 = addr;
            ctx.trap_arg1 = width as u64;
        }
        ContainerTrap::ReadOnlyMemoryWrite { addr, func_idx, .. } => {
            ctx.trap_kind = TRAP_RODATA_WRITE;
            ctx.trap_func = func_idx;
            ctx.trap_arg0 = addr as u64;
        }
        ContainerTrap::IntegerDivideByZero { func_idx } => {
            ctx.trap_kind = TRAP_DIV_BY_ZERO;
            ctx.trap_func = func_idx;
        }
        ContainerTrap::IntegerOverflow { func_idx } => {
            ctx.trap_kind = TRAP_INT_OVERFLOW;
            ctx.trap_func = func_idx;
        }
        ContainerTrap::InvalidConversionToInteger { func_idx } => {
            ctx.trap_kind = TRAP_INVALID_FLOAT_INT;
            ctx.trap_func = func_idx;
        }
        ContainerTrap::Unreachable { func_idx, pc } => {
            ctx.trap_kind = TRAP_UNREACHABLE;
            ctx.trap_func = func_idx;
            ctx.trap_arg0 = pc as u64;
        }
        ContainerTrap::CallDepthExceeded { depth, limit } => {
            ctx.trap_kind = TRAP_CALL_DEPTH;
            ctx.trap_arg0 = depth as u64;
            ctx.trap_arg1 = limit as u64;
        }
        ContainerTrap::StackOverflow { func_idx } => {
            ctx.trap_kind = TRAP_STACK_OVERFLOW;
            ctx.trap_func = func_idx;
        }
        ContainerTrap::IndirectCallUndefined { elem_idx, func_idx } => {
            ctx.trap_kind = TRAP_INDIRECT_UNDEF;
            ctx.trap_func = func_idx;
            ctx.trap_arg0 = elem_idx as u64;
        }
        ContainerTrap::IndirectCallTypeMismatch { func_idx } => {
            ctx.trap_kind = TRAP_INDIRECT_TYPE;
            ctx.trap_func = func_idx;
        }
        ContainerTrap::HostTrap { code } => {
            ctx.trap_kind = TRAP_HOST;
            ctx.trap_arg0 = code as u64;
        }
    }
}

extern "C" fn native_host_trampoline(
    ctx: *mut NativeExecCtx,
    host_id_raw: u32,
    nparams: u32,
) -> u32 {
    // SAFETY: `ctx` points to the live stack-pinned `NativeExecCtx` for this synchronous invocation.
    let ctx = unsafe { &mut *ctx };
    let host_id = match host_id_raw {
        0 => crate::wasm::HostFuncId::HeaderGet,
        1 => crate::wasm::HostFuncId::HeaderSet,
        2 => crate::wasm::HostFuncId::HeaderDel,
        3 => crate::wasm::HostFuncId::EtpCall,
        _ => {
            ctx.trap_kind = TRAP_HOST;
            ctx.trap_arg0 = -99i32 as u64;
            return 1;
        }
    };
    let mut args = [0u32; 5];
    // SAFETY: `ctx.vsp` points past `nparams` live u64 slots inside `ContainerArena`.
    unsafe {
        let base = ctx.vsp.sub(nparams as usize);
        for (i, slot) in args.iter_mut().take(nparams as usize).enumerate() {
            *slot = *base.add(i) as u32;
        }
        ctx.vsp = base;
    }
    // SAFETY: `ctx.host_ctx` and `ctx.mem_base..mem_len` are valid for the duration of this call.
    let host = unsafe { &mut *ctx.host_ctx };
    let mem = unsafe { std::slice::from_raw_parts_mut(ctx.mem_base, ctx.mem_len as usize) };
    let ro_end = ctx.rodata_end as u32;
    let writable_len = ctx.writable_len as usize;
    match host.dispatch(host_id, mem, ro_end, writable_len, args) {
        Ok(HostDispatch::Return(Some(rv))) => {
            // SAFETY: Caller has space for 1 return value on the value stack.
            unsafe {
                *ctx.vsp = (rv as u32) as u64;
                ctx.vsp = ctx.vsp.add(1);
            }
            0
        }
        Ok(HostDispatch::Return(None)) => 0,
        Ok(HostDispatch::PendingEtp(call)) => {
            host.pending_etp = Some(call);
            3
        }
        Err(trap) => {
            record_trap_in_ctx(ctx, trap);
            1
        }
    }
}

extern "C" fn native_slow_trampoline(
    ctx: *mut NativeExecCtx,
    op_raw: u32,
    imm: u32,
    func_idx: u32,
) -> u32 {
    // SAFETY: `ctx` is live for the entire synchronous native invocation.
    let ctx = unsafe { &mut *ctx };
    let pop = |vsp: &mut *mut u64| -> u64 {
        // SAFETY: Validated Wasm guarantees operand stack availability.
        unsafe {
            *vsp = vsp.sub(1);
            **vsp
        }
    };
    let push = |vsp: &mut *mut u64, val: u64| {
        // SAFETY: Frame entry checked `max_stack` against `stack_limit`.
        unsafe {
            **vsp = val;
            *vsp = vsp.add(1);
        }
    };

    let mut vsp = ctx.vsp;
    let res: Result<(), ContainerTrap> = (|| {
        match op_raw {
            1 => {
                let a = pop(&mut vsp) as u32;
                push(&mut vsp, a.count_ones() as u64);
            }
            2 => {
                let a = pop(&mut vsp);
                push(&mut vsp, a.count_ones() as u64);
            }
            10..=15 => {
                let b = f32::from_bits(pop(&mut vsp) as u32);
                let a = f32::from_bits(pop(&mut vsp) as u32);
                let r = match op_raw {
                    10 => a == b,
                    11 => a != b,
                    12 => a < b,
                    13 => a > b,
                    14 => a <= b,
                    15 => a >= b,
                    _ => unreachable!(),
                };
                push(&mut vsp, u64::from(r));
            }
            16..=21 => {
                let b = f64::from_bits(pop(&mut vsp));
                let a = f64::from_bits(pop(&mut vsp));
                let r = match op_raw {
                    16 => a == b,
                    17 => a != b,
                    18 => a < b,
                    19 => a > b,
                    20 => a <= b,
                    21 => a >= b,
                    _ => unreachable!(),
                };
                push(&mut vsp, u64::from(r));
            }
            22..=28 => {
                let bits = pop(&mut vsp) as u32;
                let a = f32::from_bits(bits);
                let out = match op_raw {
                    22 => bits & 0x7FFF_FFFF,
                    23 => bits ^ 0x8000_0000,
                    24 => a.ceil().to_bits(),
                    25 => a.floor().to_bits(),
                    26 => a.trunc().to_bits(),
                    27 => a.round_ties_even().to_bits(),
                    28 => a.sqrt().to_bits(),
                    _ => unreachable!(),
                };
                push(&mut vsp, out as u64);
            }
            29..=35 => {
                let bb = pop(&mut vsp) as u32;
                let ab = pop(&mut vsp) as u32;
                let a = f32::from_bits(ab);
                let b = f32::from_bits(bb);
                let out = match op_raw {
                    29 => (a + b).to_bits(),
                    30 => (a - b).to_bits(),
                    31 => (a * b).to_bits(),
                    32 => (a / b).to_bits(),
                    33 => wasm_f32_min(a, b).to_bits(),
                    34 => wasm_f32_max(a, b).to_bits(),
                    35 => (ab & 0x7FFF_FFFF) | (bb & 0x8000_0000),
                    _ => unreachable!(),
                };
                push(&mut vsp, out as u64);
            }
            36..=42 => {
                let bits = pop(&mut vsp);
                let a = f64::from_bits(bits);
                let out = match op_raw {
                    36 => bits & 0x7FFF_FFFF_FFFF_FFFF,
                    37 => bits ^ 0x8000_0000_0000_0000,
                    38 => a.ceil().to_bits(),
                    39 => a.floor().to_bits(),
                    40 => a.trunc().to_bits(),
                    41 => a.round_ties_even().to_bits(),
                    42 => a.sqrt().to_bits(),
                    _ => unreachable!(),
                };
                push(&mut vsp, out);
            }
            43..=49 => {
                let bb = pop(&mut vsp);
                let ab = pop(&mut vsp);
                let a = f64::from_bits(ab);
                let b = f64::from_bits(bb);
                let out = match op_raw {
                    43 => (a + b).to_bits(),
                    44 => (a - b).to_bits(),
                    45 => (a * b).to_bits(),
                    46 => (a / b).to_bits(),
                    47 => wasm_f64_min(a, b).to_bits(),
                    48 => wasm_f64_max(a, b).to_bits(),
                    49 => (ab & 0x7FFF_FFFF_FFFF_FFFF) | (bb & 0x8000_0000_0000_0000),
                    _ => unreachable!(),
                };
                push(&mut vsp, out);
            }
            50 => {
                let v = wasm_i32_trunc_f32_s(f32::from_bits(pop(&mut vsp) as u32), func_idx)?;
                push(&mut vsp, (v as u32) as u64);
            }
            51 => {
                let v = wasm_i32_trunc_f32_u(f32::from_bits(pop(&mut vsp) as u32), func_idx)?;
                push(&mut vsp, v as u64);
            }
            52 => {
                let v = wasm_i32_trunc_f64_s(f64::from_bits(pop(&mut vsp)), func_idx)?;
                push(&mut vsp, (v as u32) as u64);
            }
            53 => {
                let v = wasm_i32_trunc_f64_u(f64::from_bits(pop(&mut vsp)), func_idx)?;
                push(&mut vsp, v as u64);
            }
            54 => {
                let v = wasm_i64_trunc_f32_s(f32::from_bits(pop(&mut vsp) as u32), func_idx)?;
                push(&mut vsp, v as u64);
            }
            55 => {
                let v = wasm_i64_trunc_f32_u(f32::from_bits(pop(&mut vsp) as u32), func_idx)?;
                push(&mut vsp, v);
            }
            56 => {
                let v = wasm_i64_trunc_f64_s(f64::from_bits(pop(&mut vsp)), func_idx)?;
                push(&mut vsp, v as u64);
            }
            57 => {
                let v = wasm_i64_trunc_f64_u(f64::from_bits(pop(&mut vsp)), func_idx)?;
                push(&mut vsp, v);
            }
            58..=75 => {
                let x = pop(&mut vsp);
                let out = match op_raw {
                    58 => ((x as i32) as f32).to_bits() as u64,
                    59 => ((x as u32) as f32).to_bits() as u64,
                    60 => ((x as i64) as f32).to_bits() as u64,
                    61 => (x as f32).to_bits() as u64,
                    62 => (f64::from_bits(x) as f32).to_bits() as u64,
                    63 => ((x as i32) as f64).to_bits(),
                    64 => ((x as u32) as f64).to_bits(),
                    65 => ((x as i64) as f64).to_bits(),
                    66 => (x as f64).to_bits(),
                    67 => (f32::from_bits(x as u32) as f64).to_bits(),
                    68 => ((f32::from_bits(x as u32) as i32) as u32) as u64,
                    69 => (f32::from_bits(x as u32) as u32) as u64,
                    70 => ((f64::from_bits(x) as i32) as u32) as u64,
                    71 => (f64::from_bits(x) as u32) as u64,
                    72 => (f32::from_bits(x as u32) as i64) as u64,
                    73 => f32::from_bits(x as u32) as u64,
                    74 => (f64::from_bits(x) as i64) as u64,
                    75 => f64::from_bits(x) as u64,
                    _ => unreachable!(),
                };
                push(&mut vsp, out);
            }
            80 => {
                let len = pop(&mut vsp) as u32 as usize;
                let src = pop(&mut vsp) as u32 as u64;
                let dst = pop(&mut vsp) as u32 as u64;
                let mem_len = ctx.mem_len;
                let ro_end = ctx.rodata_end;
                if src + (len as u64) > mem_len {
                    return Err(ContainerTrap::OutOfBoundsMemory {
                        addr: src,
                        width: len as u32,
                        mem_len: mem_len as u32,
                        func_idx,
                    });
                }
                if dst < ro_end {
                    return Err(ContainerTrap::ReadOnlyMemoryWrite {
                        addr: dst as u32,
                        rodata_end: ro_end as u32,
                        func_idx,
                    });
                }
                if dst + (len as u64) > ctx.writable_len {
                    return Err(ContainerTrap::OutOfBoundsMemory {
                        addr: dst,
                        width: len as u32,
                        mem_len: ctx.writable_len as u32,
                        func_idx,
                    });
                }
                if len > 0 {
                    // SAFETY: Bounds checked above; `arena_ptr` owns `mem_base..mem_len`.
                    let arena = unsafe { &mut *ctx.arena_ptr };
                    arena
                        .linear_mem_mut()
                        .copy_within(src as usize..(src as usize) + len, dst as usize);
                    arena.mark_dirty_range(dst as usize, len);
                }
            }
            81 => {
                let len = pop(&mut vsp) as u32 as usize;
                let val = pop(&mut vsp) as u8;
                let dst = pop(&mut vsp) as u32 as u64;
                let ro_end = ctx.rodata_end;
                if dst < ro_end {
                    return Err(ContainerTrap::ReadOnlyMemoryWrite {
                        addr: dst as u32,
                        rodata_end: ro_end as u32,
                        func_idx,
                    });
                }
                if dst + (len as u64) > ctx.writable_len {
                    return Err(ContainerTrap::OutOfBoundsMemory {
                        addr: dst,
                        width: len as u32,
                        mem_len: ctx.writable_len as u32,
                        func_idx,
                    });
                }
                if len > 0 {
                    let arena = unsafe { &mut *ctx.arena_ptr };
                    arena.linear_mem_mut()[dst as usize..(dst as usize) + len].fill(val);
                    arena.mark_dirty_range(dst as usize, len);
                }
            }
            82 => {
                let len = pop(&mut vsp) as u32 as usize;
                let src = pop(&mut vsp) as u32 as usize;
                let dst = pop(&mut vsp) as u32 as u64;
                let ro_end = ctx.rodata_end;
                let arena = unsafe { &mut *ctx.arena_ptr };
                let seg_len = arena
                    .passive_data
                    .get(imm as usize)
                    .and_then(|s| s.as_deref())
                    .map_or(0, <[u8]>::len);
                let src_end = src
                    .checked_add(len)
                    .ok_or(ContainerTrap::OutOfBoundsMemory {
                        addr: src as u64,
                        width: len as u32,
                        mem_len: seg_len as u32,
                        func_idx,
                    })?;
                if src_end > seg_len {
                    return Err(ContainerTrap::OutOfBoundsMemory {
                        addr: src as u64,
                        width: len as u32,
                        mem_len: seg_len as u32,
                        func_idx,
                    });
                }
                if dst < ro_end {
                    return Err(ContainerTrap::ReadOnlyMemoryWrite {
                        addr: dst as u32,
                        rodata_end: ro_end as u32,
                        func_idx,
                    });
                }
                if dst + (len as u64) > ctx.writable_len {
                    return Err(ContainerTrap::OutOfBoundsMemory {
                        addr: dst,
                        width: len as u32,
                        mem_len: ctx.writable_len as u32,
                        func_idx,
                    });
                }
                if len > 0 {
                    let copied =
                        arena.passive_data[imm as usize].as_deref().unwrap()[src..src_end].to_vec();
                    arena.linear_mem_mut()[dst as usize..(dst as usize) + len]
                        .copy_from_slice(&copied);
                    arena.mark_dirty_range(dst as usize, len);
                }
            }
            83 => {
                let arena = unsafe { &mut *ctx.arena_ptr };
                if let Some(slot) = arena.passive_data.get_mut(imm as usize) {
                    *slot = None;
                }
            }
            _ => unreachable!(),
        }
        Ok(())
    })();

    ctx.vsp = vsp;
    match res {
        Ok(()) => 0,
        Err(trap) => {
            record_trap_in_ctx(ctx, trap);
            1
        }
    }
}

struct CodeBuf {
    bytes: Vec<u8>,
}

impl CodeBuf {
    fn new(cap: usize) -> Self {
        Self {
            bytes: Vec::with_capacity(cap),
        }
    }

    #[inline]
    fn pos(&self) -> usize {
        self.bytes.len()
    }

    #[inline]
    fn emit(&mut self, slice: &[u8]) {
        self.bytes.extend_from_slice(slice);
    }

    #[inline]
    fn emit_u32(&mut self, v: u32) {
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    fn emit_i32(&mut self, v: i32) {
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    fn emit_u64(&mut self, v: u64) {
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    fn patch_rel32(&mut self, disp_pos: usize, target: usize) {
        let rel = (target as isize) - ((disp_pos + 4) as isize);
        self.bytes[disp_pos..disp_pos + 4].copy_from_slice(&(rel as i32).to_le_bytes());
    }

    #[inline]
    fn jmp_rel32(&mut self) -> usize {
        self.bytes.push(0xE9);
        let p = self.pos();
        self.emit_i32(0);
        p
    }

    #[inline]
    fn jcc_rel32(&mut self, cc: u8) -> usize {
        self.emit(&[0x0F, cc]);
        let p = self.pos();
        self.emit_i32(0);
        p
    }

    #[inline]
    fn call_rel32(&mut self) -> usize {
        self.bytes.push(0xE8);
        let p = self.pos();
        self.emit_i32(0);
        p
    }

    #[inline]
    fn pop_vsp_rax(&mut self) {
        // sub r13, 8; mov rax, [r13]
        self.emit(&[0x49, 0x83, 0xED, 0x08, 0x49, 0x8B, 0x45, 0x00]);
    }

    #[inline]
    fn pop_two_vsp_rax_rcx(&mut self) {
        // sub r13, 16; mov rax, [r13]; mov rcx, [r13 + 8]
        self.emit(&[
            0x49, 0x83, 0xED, 0x10, 0x49, 0x8B, 0x45, 0x00, 0x49, 0x8B, 0x4D, 0x08,
        ]);
    }

    #[inline]
    fn push_vsp_rax(&mut self) {
        // mov [r13], rax; add r13, 8
        self.emit(&[0x49, 0x89, 0x45, 0x00, 0x49, 0x83, 0xC5, 0x08]);
    }

    #[inline]
    fn mov_rbx_disp32_store_u32(&mut self, off: i32, imm: u32) {
        // mov dword ptr [rbx + disp32], imm32
        self.emit(&[0xC7, 0x83]);
        self.emit_i32(off);
        self.emit_u32(imm);
    }

    #[inline]
    fn mov_rbx_disp32_rax(&mut self, off: i32) {
        // mov [rbx + disp32], rax
        self.emit(&[0x48, 0x89, 0x83]);
        self.emit_i32(off);
    }

    #[inline]
    fn emit_trap_jump(&mut self, trap_exit: usize, kind: u32, func_idx: u32, arg0: Option<u32>) {
        self.mov_rbx_disp32_store_u32(OFF_TRAP_KIND, kind);
        self.mov_rbx_disp32_store_u32(OFF_TRAP_FUNC, func_idx);
        if let Some(a0) = arg0 {
            self.emit(&[0x48, 0xC7, 0x83]);
            self.emit_i32(OFF_TRAP_ARG0);
            self.emit_i32(a0 as i32);
        }
        let j = self.jmp_rel32();
        self.patch_rel32(j, trap_exit);
    }

    fn emit_branch_adjust(&mut self, bt: BranchTarget) {
        let unwind = bt.unwind as usize;
        if unwind == 0 {
            return;
        }
        let arity = bt.arity as usize;
        let unwind_bytes = (unwind * 8) as i32;
        if arity == 0 {
            // sub r13, unwind_bytes
            self.emit(&[0x49, 0x81, 0xED]);
            self.emit_i32(unwind_bytes);
            return;
        }
        if arity == 1 {
            // mov rax, [r13 - 8]; sub r13, unwind_bytes; mov [r13 - 8], rax
            self.emit(&[0x49, 0x8B, 0x45, 0xF8]);
            self.emit(&[0x49, 0x81, 0xED]);
            self.emit_i32(unwind_bytes);
            self.emit(&[0x49, 0x89, 0x45, 0xF8]);
            return;
        }
        // Multi-value copy: dst = r13 - (unwind + arity)*8, src = r13 - arity*8
        for i in 0..arity {
            let src_off = -(((arity - i) * 8) as i32);
            let dst_off = -(((unwind + arity - i) * 8) as i32);
            // mov rax, [r13 + src_off]
            self.emit(&[0x49, 0x8B, 0x85]);
            self.emit_i32(src_off);
            // mov [r13 + dst_off], rax
            self.emit(&[0x49, 0x89, 0x85]);
            self.emit_i32(dst_off);
        }
        self.emit(&[0x49, 0x81, 0xED]);
        self.emit_i32(unwind_bytes);
    }

    fn emit_effective_addr_rax(&mut self, off: u32) {
        // rax currently holds zero-extended u32 base (mov eax, eax)
        self.emit(&[0x89, 0xC0]);
        if off == 0 {
            return;
        }
        if off <= 0x7FFF_FFFF {
            // add rax, imm32
            self.emit(&[0x48, 0x05]);
            self.emit_u32(off);
        } else {
            // mov edx, off (zero-extends to u64 rdx); add rax, rdx
            self.bytes.push(0xBA);
            self.emit_u32(off);
            self.emit(&[0x48, 0x01, 0xD0]);
        }
    }

    fn emit_slow_call(&mut self, op: SlowOp, imm: u32, func_idx: u32, trap_exit: usize) {
        // Save r13/r15 to ctx, call slow_trampoline(rbx, op, imm, func_idx), reload r13
        // mov [rbx + OFF_VSP], r13
        self.emit(&[0x4C, 0x89, 0xAB]);
        self.emit_i32(OFF_VSP);
        // mov rdi, rbx
        self.emit(&[0x48, 0x89, 0xDF]);
        // mov esi, op
        self.bytes.push(0xBE);
        self.emit_u32(op as u32);
        // mov edx, imm
        self.bytes.push(0xBA);
        self.emit_u32(imm);
        // mov ecx, func_idx
        self.bytes.push(0xB9);
        self.emit_u32(func_idx);
        // call [rbx + OFF_SLOW_TRAMPOLINE]
        self.emit(&[0xFF, 0x93]);
        self.emit_i32(OFF_SLOW_TRAMPOLINE);
        // mov r13, [rbx + OFF_VSP]
        self.emit(&[0x4C, 0x8B, 0xAB]);
        self.emit_i32(OFF_VSP);
        // test eax, eax; jnz trap_exit
        self.emit(&[0x85, 0xC0]);
        let j = self.jcc_rel32(0x85);
        self.patch_rel32(j, trap_exit);
    }
}

pub enum SliceExecResult {
    Done(Option<u64>),
    Yielded,
    PendingEtp,
}

pub(crate) struct NativeSliceState {
    ctx: NativeExecCtx,
    nres: usize,
    slice_fuel: u64,
}

impl NativeSliceState {
    #[inline]
    pub fn remaining_fuel(&self) -> u64 {
        self.ctx.fuel.saturating_add(self.ctx.total_fuel_rem)
    }

    #[inline]
    pub fn push_etp_return(&mut self, rv: i32) {
        // SAFETY: `etp_call` popped 5 args before yielding, leaving >= 5 free value-stack slots.
        unsafe {
            *self.ctx.vsp = (rv as u32) as u64;
            self.ctx.vsp = self.ctx.vsp.add(1);
        }
    }
}

pub struct NativeModule {
    code_ptr: *mut u8,
    code_len: usize,
    entry_trampoline_off: usize,
    fiber_entry_trampoline_off: usize,
    fiber_resume_trampoline_off: usize,
    func_offsets: Box<[usize]>,
    table_ptrs: Box<[usize]>,
    table_canon_types: Box<[u32]>,
}

// SAFETY: `NativeModule` owns an immutable `PROT_READ | PROT_EXEC` mapping shared safely across threads.
unsafe impl Send for NativeModule {}
// SAFETY: Executable code bytes are strictly read-only after `mprotect(PROT_READ | PROT_EXEC)`.
unsafe impl Sync for NativeModule {}

impl Drop for NativeModule {
    fn drop(&mut self) {
        if !self.code_ptr.is_null() && self.code_len > 0 {
            // SAFETY: `code_ptr` and `code_len` were allocated via `libc::mmap` in `compile_x86_64`.
            unsafe {
                libc::munmap(self.code_ptr as *mut libc::c_void, self.code_len);
            }
        }
    }
}

impl NativeModule {
    #[inline]
    pub fn code_bytes_len(&self) -> usize {
        self.code_len
    }

    pub fn execute(
        &self,
        module: &ValidatedModule,
        arena: &mut ContainerArena,
        host: &mut ContainerHostCtx,
        entry_func: u32,
        args: &[u64],
        fuel: &mut u64,
    ) -> Result<Option<u64>, ContainerTrap> {
        let entry_tidx = module
            .func_type_index(entry_func)
            .ok_or(ContainerTrap::Unreachable {
                func_idx: entry_func,
                pc: 0,
            })?;
        let nres = module.types[entry_tidx as usize].results.len();
        let max_slots = arena.value_stack_slots;
        let rodata_end = module.rodata_end as u64;
        let mem_len = arena.linear_len as u64;
        let writable_len = arena.writable_len as u64;
        let mem_base = arena.linear_ptr_mut();
        let stack_base = arena.value_stack_mut().as_mut_ptr();
        // SAFETY: `stack_base` spans `max_slots` u64 elements.
        let stack_limit = unsafe { stack_base.add(max_slots) };

        if args.len() > max_slots {
            return Err(ContainerTrap::StackOverflow {
                func_idx: entry_func,
            });
        }
        // SAFETY: `args.len() <= max_slots`.
        unsafe {
            for (i, &a) in args.iter().enumerate() {
                *stack_base.add(i) = a;
            }
        }
        let vsp_init = unsafe { stack_base.add(args.len()) };

        let globals_ptr = arena.globals.as_mut_ptr();
        let dirty_bitmap_ptr = arena.dirty_bitmap_mut_ptr();
        let arena_raw = arena as *mut ContainerArena;

        let mut ctx = NativeExecCtx {
            trampoline_rsp: 0,
            guest_rsp: 0,
            mem_base,
            mem_len,
            writable_len,
            rodata_end,
            vsp: vsp_init,
            lbase: stack_base,
            stack_limit,
            fuel: *fuel,
            total_fuel_rem: 0,
            globals_ptr,
            dirty_bitmap_ptr,
            table_ptrs: self.table_ptrs.as_ptr(),
            table_types: self.table_canon_types.as_ptr(),
            table_len: self.table_ptrs.len() as u64,
            call_depth: 0,
            max_call_depth: module.limits.max_call_depth as u32,
            host_trampoline: native_host_trampoline as *const () as usize,
            slow_trampoline: native_slow_trampoline as *const () as usize,
            host_ctx: host as *mut ContainerHostCtx,
            arena_ptr: arena_raw,
            trap_kind: 0,
            trap_func: 0,
            trap_arg0: 0,
            trap_arg1: 0,
        };

        // SAFETY: `code_ptr` is `PROT_READ | PROT_EXEC`; `entry_trampoline_off` and `func_offsets[entry_func]`
        // were generated by `compile_x86_64` from a validated module matching System V AMD64 ABI.
        let trampoline: extern "C" fn(*mut NativeExecCtx, *const u8) -> u32 =
            unsafe { std::mem::transmute(self.code_ptr.add(self.entry_trampoline_off)) };
        let target_fn = unsafe { self.code_ptr.add(self.func_offsets[entry_func as usize]) };

        let status = trampoline(&mut ctx as *mut NativeExecCtx, target_fn);
        *fuel = ctx.fuel;

        if status == 0 {
            if nres == 0 {
                Ok(None)
            } else {
                // SAFETY: Validated function returned `nres >= 1` results onto `ctx.vsp`.
                Ok(Some(unsafe { *ctx.vsp.sub(1) }))
            }
        } else {
            Err(decode_trap(&ctx))
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn start_slice(
        &self,
        module: &ValidatedModule,
        arena: &mut ContainerArena,
        host: &mut ContainerHostCtx,
        entry_func: u32,
        args: &[u64],
        total_fuel: u64,
        slice_fuel: u64,
    ) -> Result<(NativeSliceState, SliceExecResult), ContainerTrap> {
        let entry_tidx = module
            .func_type_index(entry_func)
            .ok_or(ContainerTrap::Unreachable {
                func_idx: entry_func,
                pc: 0,
            })?;
        let nres = module.types[entry_tidx as usize].results.len();
        let max_slots = arena.value_stack_slots;
        let rodata_end = module.rodata_end as u64;
        let mem_len = arena.linear_len as u64;
        let writable_len = arena.writable_len as u64;
        let mem_base = arena.linear_ptr_mut();
        let guest_rsp = arena.ensure_fiber_stack_top();
        let stack_base = arena.value_stack_mut().as_mut_ptr();
        // SAFETY: `stack_base` spans `max_slots` u64 elements.
        let stack_limit = unsafe { stack_base.add(max_slots) };

        if args.len() > max_slots {
            return Err(ContainerTrap::StackOverflow {
                func_idx: entry_func,
            });
        }
        // SAFETY: `args.len() <= max_slots`.
        unsafe {
            for (i, &a) in args.iter().enumerate() {
                *stack_base.add(i) = a;
            }
        }
        let vsp_init = unsafe { stack_base.add(args.len()) };

        let globals_ptr = arena.globals.as_mut_ptr();
        let dirty_bitmap_ptr = arena.dirty_bitmap_mut_ptr();
        let arena_raw = arena as *mut ContainerArena;

        let slice = slice_fuel.max(1);
        let initial_grant = total_fuel.min(slice);
        let rem_after = total_fuel.saturating_sub(initial_grant);

        let mut state = NativeSliceState {
            ctx: NativeExecCtx {
                trampoline_rsp: 0,
                guest_rsp,
                mem_base,
                mem_len,
                writable_len,
                rodata_end,
                vsp: vsp_init,
                lbase: stack_base,
                stack_limit,
                fuel: initial_grant,
                total_fuel_rem: rem_after,
                globals_ptr,
                dirty_bitmap_ptr,
                table_ptrs: self.table_ptrs.as_ptr(),
                table_types: self.table_canon_types.as_ptr(),
                table_len: self.table_ptrs.len() as u64,
                call_depth: 0,
                max_call_depth: module.limits.max_call_depth as u32,
                host_trampoline: native_host_trampoline as *const () as usize,
                slow_trampoline: native_slow_trampoline as *const () as usize,
                host_ctx: host as *mut ContainerHostCtx,
                arena_ptr: arena_raw,
                trap_kind: 0,
                trap_func: 0,
                trap_arg0: 0,
                trap_arg1: 0,
            },
            nres,
            slice_fuel: slice,
        };

        // SAFETY: `fiber_entry_trampoline_off` switches onto `guest_rsp` (64 KiB ArenaRegion fiber stack)
        // and invokes `target_fn` under System V AMD64 ABI.
        let trampoline: extern "C" fn(*mut NativeExecCtx, *const u8) -> u32 =
            unsafe { std::mem::transmute(self.code_ptr.add(self.fiber_entry_trampoline_off)) };
        let target_fn = unsafe { self.code_ptr.add(self.func_offsets[entry_func as usize]) };

        let status = trampoline(&mut state.ctx as *mut NativeExecCtx, target_fn);
        // Clear host pointer immediately before returning so no borrow escapes across yield points.
        state.ctx.host_ctx = std::ptr::null_mut();

        match status {
            0 => {
                let rv = if nres == 0 {
                    None
                } else {
                    // SAFETY: Validated function returned `nres >= 1` results onto `state.ctx.vsp`.
                    Some(unsafe { *state.ctx.vsp.sub(1) })
                };
                Ok((state, SliceExecResult::Done(rv)))
            }
            2 => Ok((state, SliceExecResult::Yielded)),
            3 => Ok((state, SliceExecResult::PendingEtp)),
            _ => Err(decode_trap(&state.ctx)),
        }
    }

    pub(crate) fn resume_slice(
        &self,
        arena: &mut ContainerArena,
        host: &mut ContainerHostCtx,
        state: &mut NativeSliceState,
    ) -> Result<SliceExecResult, ContainerTrap> {
        let grant = state
            .ctx
            .total_fuel_rem
            .min(state.slice_fuel.saturating_sub(state.ctx.fuel));
        state.ctx.total_fuel_rem -= grant;
        state.ctx.fuel = state.ctx.fuel.saturating_add(grant);
        state.ctx.host_ctx = host as *mut ContainerHostCtx;
        state.ctx.arena_ptr = arena as *mut ContainerArena;

        // SAFETY: `state.ctx.guest_rsp` points to the live suspended frame on `arena.fiber_stack`.
        let resume: extern "C" fn(*mut NativeExecCtx) -> u32 =
            unsafe { std::mem::transmute(self.code_ptr.add(self.fiber_resume_trampoline_off)) };
        let status = resume(&mut state.ctx as *mut NativeExecCtx);
        state.ctx.host_ctx = std::ptr::null_mut();

        match status {
            0 => {
                let rv = if state.nres == 0 {
                    None
                } else {
                    // SAFETY: Validated function returned `nres >= 1` results onto `state.ctx.vsp`.
                    Some(unsafe { *state.ctx.vsp.sub(1) })
                };
                Ok(SliceExecResult::Done(rv))
            }
            2 => Ok(SliceExecResult::Yielded),
            3 => Ok(SliceExecResult::PendingEtp),
            _ => Err(decode_trap(&state.ctx)),
        }
    }
}

fn decode_trap(ctx: &NativeExecCtx) -> ContainerTrap {
    match ctx.trap_kind {
        TRAP_OUT_OF_FUEL => ContainerTrap::OutOfFuel {
            func_idx: ctx.trap_func,
            pc: ctx.trap_arg0 as u32,
        },
        TRAP_OOB_MEMORY => ContainerTrap::OutOfBoundsMemory {
            addr: ctx.trap_arg0,
            width: ctx.trap_arg1 as u32,
            mem_len: ctx.mem_len as u32,
            func_idx: ctx.trap_func,
        },
        TRAP_RODATA_WRITE => ContainerTrap::ReadOnlyMemoryWrite {
            addr: ctx.trap_arg0 as u32,
            rodata_end: ctx.rodata_end as u32,
            func_idx: ctx.trap_func,
        },
        TRAP_DIV_BY_ZERO => ContainerTrap::IntegerDivideByZero {
            func_idx: ctx.trap_func,
        },
        TRAP_INT_OVERFLOW => ContainerTrap::IntegerOverflow {
            func_idx: ctx.trap_func,
        },
        TRAP_INVALID_FLOAT_INT => ContainerTrap::InvalidConversionToInteger {
            func_idx: ctx.trap_func,
        },
        TRAP_UNREACHABLE => ContainerTrap::Unreachable {
            func_idx: ctx.trap_func,
            pc: ctx.trap_arg0 as u32,
        },
        TRAP_CALL_DEPTH => ContainerTrap::CallDepthExceeded {
            depth: ctx.trap_arg0 as u16,
            limit: ctx.trap_arg1 as u16,
        },
        TRAP_STACK_OVERFLOW => ContainerTrap::StackOverflow {
            func_idx: ctx.trap_func,
        },
        TRAP_INDIRECT_UNDEF => ContainerTrap::IndirectCallUndefined {
            elem_idx: ctx.trap_arg0 as u32,
            func_idx: ctx.trap_func,
        },
        TRAP_INDIRECT_TYPE => ContainerTrap::IndirectCallTypeMismatch {
            func_idx: ctx.trap_func,
        },
        _ => ContainerTrap::HostTrap {
            code: ctx.trap_arg0 as i32,
        },
    }
}

fn canonical_type_ids(module: &ValidatedModule) -> Vec<u32> {
    let mut ids = Vec::with_capacity(module.types.len());
    for (i, ty) in module.types.iter().enumerate() {
        let canon = module.types[..i]
            .iter()
            .position(|prev| prev == ty)
            .unwrap_or(i) as u32;
        ids.push(canon);
    }
    ids
}

pub fn compile_x86_64(module: &ValidatedModule) -> Result<NativeModule, ContainerError> {
    let canon_types = canonical_type_ids(module);
    let num_imports = module.host_imports.len();
    let total_funcs = num_imports + module.funcs.len();
    let mut cb = CodeBuf::new(module.total_wasm_code_bytes as usize * 8 + 4096);

    // 1. Entry trampoline: extern "C" fn(ctx: rdi, target: rsi) -> u32
    let entry_trampoline_off = cb.pos();
    // push rbp, rbx, r12, r13, r14, r15; sub rsp, 8
    cb.emit(&[
        0x55, 0x53, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x83, 0xEC, 0x08,
    ]);
    // mov rbx, rdi
    cb.emit(&[0x48, 0x89, 0xFB]);
    // mov [rbx + OFF_TRAMPOLINE_RSP], rsp
    cb.emit(&[0x48, 0x89, 0xA3]);
    cb.emit_i32(OFF_TRAMPOLINE_RSP);
    // mov r12, [rbx + OFF_MEM_BASE]
    cb.emit(&[0x4C, 0x8B, 0xA3]);
    cb.emit_i32(OFF_MEM_BASE);
    // mov r13, [rbx + OFF_VSP]
    cb.emit(&[0x4C, 0x8B, 0xAB]);
    cb.emit_i32(OFF_VSP);
    // mov r14, [rbx + OFF_LBASE]
    cb.emit(&[0x4C, 0x8B, 0xB3]);
    cb.emit_i32(OFF_LBASE);
    // mov r15, [rbx + OFF_FUEL]
    cb.emit(&[0x4C, 0x8B, 0xBB]);
    cb.emit_i32(OFF_FUEL);
    // call rsi
    cb.emit(&[0xFF, 0xD6]);
    // mov [rbx + OFF_VSP], r13
    cb.emit(&[0x4C, 0x89, 0xAB]);
    cb.emit_i32(OFF_VSP);
    // mov [rbx + OFF_FUEL], r15
    cb.emit(&[0x4C, 0x89, 0xBB]);
    cb.emit_i32(OFF_FUEL);
    // xor eax, eax
    cb.emit(&[0x31, 0xC0]);
    // add rsp, 8; pop r15..rbp; ret
    cb.emit(&[
        0x48, 0x83, 0xC4, 0x08, 0x41, 0x5F, 0x41, 0x5E, 0x41, 0x5D, 0x41, 0x5C, 0x5B, 0x5D, 0xC3,
    ]);

    // 2. Shared trap exit stub
    let trap_exit = cb.pos();
    // mov [rbx + OFF_FUEL], r15
    cb.emit(&[0x4C, 0x89, 0xBB]);
    cb.emit_i32(OFF_FUEL);
    // mov rsp, [rbx + OFF_TRAMPOLINE_RSP]
    cb.emit(&[0x48, 0x8B, 0xA3]);
    cb.emit_i32(OFF_TRAMPOLINE_RSP);
    // mov eax, 1
    cb.emit(&[0xB8, 0x01, 0x00, 0x00, 0x00]);
    // add rsp, 8; pop r15..rbp; ret
    cb.emit(&[
        0x48, 0x83, 0xC4, 0x08, 0x41, 0x5F, 0x41, 0x5E, 0x41, 0x5D, 0x41, 0x5C, 0x5B, 0x5D, 0xC3,
    ]);

    // 2b. Fiber entry trampoline: extern "C" fn(ctx: rdi, target: rsi) -> u32
    let fiber_entry_trampoline_off = cb.pos();
    cb.emit(&[
        0x55, 0x53, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x83, 0xEC, 0x08,
    ]);
    cb.emit(&[0x48, 0x89, 0xFB]); // mov rbx, rdi
    cb.emit(&[0x48, 0x89, 0xA3]); // mov [rbx + OFF_TRAMPOLINE_RSP], rsp
    cb.emit_i32(OFF_TRAMPOLINE_RSP);
    cb.emit(&[0x4C, 0x8B, 0xA3]); // mov r12, [rbx + OFF_MEM_BASE]
    cb.emit_i32(OFF_MEM_BASE);
    cb.emit(&[0x4C, 0x8B, 0xAB]); // mov r13, [rbx + OFF_VSP]
    cb.emit_i32(OFF_VSP);
    cb.emit(&[0x4C, 0x8B, 0xB3]); // mov r14, [rbx + OFF_LBASE]
    cb.emit_i32(OFF_LBASE);
    cb.emit(&[0x4C, 0x8B, 0xBB]); // mov r15, [rbx + OFF_FUEL]
    cb.emit_i32(OFF_FUEL);
    cb.emit(&[0x48, 0x8B, 0xA3]); // mov rsp, [rbx + OFF_GUEST_RSP]
    cb.emit_i32(OFF_GUEST_RSP);
    cb.emit(&[0xFF, 0xD6]); // call rsi
    // Normal completion falls straight through from guest fiber stack back to host stack:
    cb.emit(&[0x4C, 0x89, 0xAB]); // mov [rbx + OFF_VSP], r13
    cb.emit_i32(OFF_VSP);
    cb.emit(&[0x4C, 0x89, 0xBB]); // mov [rbx + OFF_FUEL], r15
    cb.emit_i32(OFF_FUEL);
    cb.emit(&[0x48, 0x8B, 0xA3]); // mov rsp, [rbx + OFF_TRAMPOLINE_RSP]
    cb.emit_i32(OFF_TRAMPOLINE_RSP);
    cb.emit(&[0x31, 0xC0]); // xor eax, eax
    cb.emit(&[
        0x48, 0x83, 0xC4, 0x08, 0x41, 0x5F, 0x41, 0x5E, 0x41, 0x5D, 0x41, 0x5C, 0x5B, 0x5D, 0xC3,
    ]);

    // 2c. Fiber resume trampoline: extern "C" fn(ctx: rdi) -> u32
    let fiber_resume_trampoline_off = cb.pos();
    cb.emit(&[
        0x55, 0x53, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x83, 0xEC, 0x08,
    ]);
    cb.emit(&[0x48, 0x89, 0xFB]); // mov rbx, rdi
    cb.emit(&[0x48, 0x89, 0xA3]); // mov [rbx + OFF_TRAMPOLINE_RSP], rsp
    cb.emit_i32(OFF_TRAMPOLINE_RSP);
    cb.emit(&[0x4C, 0x8B, 0xA3]); // mov r12, [rbx + OFF_MEM_BASE]
    cb.emit_i32(OFF_MEM_BASE);
    cb.emit(&[0x4C, 0x8B, 0xAB]); // mov r13, [rbx + OFF_VSP]
    cb.emit_i32(OFF_VSP);
    cb.emit(&[0x4C, 0x8B, 0xB3]); // mov r14, [rbx + OFF_LBASE]
    cb.emit_i32(OFF_LBASE);
    cb.emit(&[0x4C, 0x8B, 0xBB]); // mov r15, [rbx + OFF_FUEL]
    cb.emit_i32(OFF_FUEL);
    cb.emit(&[0x48, 0x8B, 0xA3]); // mov rsp, [rbx + OFF_GUEST_RSP]
    cb.emit_i32(OFF_GUEST_RSP);
    cb.emit(&[0xC3]); // ret (pops saved resume RIP from guest Arena stack)

    // 2d. Shared fuel-slice yield or OutOfFuel trap stub
    let yield_or_trap_stub = cb.pos();
    // cmp qword ptr [rbx + OFF_TOTAL_FUEL_REM], 0; je out_of_fuel
    cb.emit(&[0x48, 0x83, 0xBB]);
    cb.emit_i32(OFF_TOTAL_FUEL_REM);
    cb.emit(&[0x00]);
    let j_oof = cb.jcc_rel32(0x84);
    // Cooperative yield: save guest stack + live Wasm registers (32B + RSP = 1 cache line)
    cb.emit(&[0x48, 0x89, 0xA3]); // mov [rbx + OFF_GUEST_RSP], rsp
    cb.emit_i32(OFF_GUEST_RSP);
    cb.emit(&[0x4C, 0x89, 0xAB]); // mov [rbx + OFF_VSP], r13
    cb.emit_i32(OFF_VSP);
    cb.emit(&[0x4C, 0x89, 0xB3]); // mov [rbx + OFF_LBASE], r14
    cb.emit_i32(OFF_LBASE);
    cb.emit(&[0x4C, 0x89, 0xBB]); // mov [rbx + OFF_FUEL], r15
    cb.emit_i32(OFF_FUEL);
    cb.emit(&[0x48, 0x8B, 0xA3]); // mov rsp, [rbx + OFF_TRAMPOLINE_RSP]
    cb.emit_i32(OFF_TRAMPOLINE_RSP);
    cb.emit(&[0xB8, 0x02, 0x00, 0x00, 0x00]); // mov eax, 2 (STATUS_YIELDED)
    cb.emit(&[
        0x48, 0x83, 0xC4, 0x08, 0x41, 0x5F, 0x41, 0x5E, 0x41, 0x5D, 0x41, 0x5C, 0x5B, 0x5D, 0xC3,
    ]);
    let oof_pos = cb.pos();
    cb.patch_rel32(j_oof, oof_pos);
    cb.emit(&[0x45, 0x31, 0xFF]); // xor r15d, r15d
    cb.emit(&[0xC7, 0x83]); // mov dword ptr [rbx + OFF_TRAP_KIND], TRAP_OUT_OF_FUEL
    cb.emit_i32(OFF_TRAP_KIND);
    cb.emit_u32(TRAP_OUT_OF_FUEL);
    let j_trap = cb.jmp_rel32();
    cb.patch_rel32(j_trap, trap_exit);

    let etp_yield_stub = cb.pos();
    cb.emit(&[0x48, 0x89, 0xA3]);
    cb.emit_i32(OFF_GUEST_RSP);
    cb.emit(&[0x4C, 0x89, 0xAB]);
    cb.emit_i32(OFF_VSP);
    cb.emit(&[0x4C, 0x89, 0xB3]);
    cb.emit_i32(OFF_LBASE);
    cb.emit(&[0x4C, 0x89, 0xBB]);
    cb.emit_i32(OFF_FUEL);
    cb.emit(&[0x48, 0x8B, 0xA3]);
    cb.emit_i32(OFF_TRAMPOLINE_RSP);
    cb.emit(&[0xB8, 0x03, 0x00, 0x00, 0x00]);
    cb.emit(&[
        0x48, 0x83, 0xC4, 0x08, 0x41, 0x5F, 0x41, 0x5E, 0x41, 0x5D, 0x41, 0x5C, 0x5B, 0x5D, 0xC3,
    ]);

    let mut func_offsets = vec![0usize; total_funcs];
    let mut pending_calls: Vec<(usize, u32)> = Vec::new();

    // 3. Host import thunks
    for (imp_idx, &hid) in module.host_imports.iter().enumerate() {
        func_offsets[imp_idx] = cb.pos();
        let tidx = module.import_type_indices[imp_idx] as usize;
        let nparams = module.types[tidx].params.len() as u32;
        let hid_raw = match hid {
            crate::wasm::HostFuncId::HeaderGet => 0u32,
            crate::wasm::HostFuncId::HeaderSet => 1u32,
            crate::wasm::HostFuncId::HeaderDel => 2u32,
            crate::wasm::HostFuncId::EtpCall => 3u32,
        };
        // push r14 (aligns rsp % 16 == 0)
        cb.emit(&[0x41, 0x56]);
        // mov [rbx + OFF_VSP], r13
        cb.emit(&[0x4C, 0x89, 0xAB]);
        cb.emit_i32(OFF_VSP);
        // mov rdi, rbx; mov esi, hid_raw; mov edx, nparams
        cb.emit(&[0x48, 0x89, 0xDF]);
        cb.bytes.push(0xBE);
        cb.emit_u32(hid_raw);
        cb.bytes.push(0xBA);
        cb.emit_u32(nparams);
        // call [rbx + OFF_HOST_TRAMPOLINE]
        cb.emit(&[0xFF, 0x93]);
        cb.emit_i32(OFF_HOST_TRAMPOLINE);
        // mov r13, [rbx + OFF_VSP]
        cb.emit(&[0x4C, 0x8B, 0xAB]);
        cb.emit_i32(OFF_VSP);
        if hid == crate::wasm::HostFuncId::EtpCall {
            cb.emit(&[0x83, 0xF8, 0x03]);
            let j_not_etp = cb.jcc_rel32(0x85);
            cb.emit(&[0xE8]);
            let call_disp = cb.pos();
            cb.emit_i32(0);
            cb.patch_rel32(call_disp, etp_yield_stub);
            cb.emit(&[0x41, 0x5E, 0xC3]);
            let normal_check = cb.pos();
            cb.patch_rel32(j_not_etp, normal_check);
        }
        // test eax, eax; jnz trap_exit
        cb.emit(&[0x85, 0xC0]);
        let j = cb.jcc_rel32(0x85);
        cb.patch_rel32(j, trap_exit);
        // pop r14; ret
        cb.emit(&[0x41, 0x5E, 0xC3]);
    }

    // 4. Compiled Wasm functions
    for (local_idx, vf) in module.funcs.iter().enumerate() {
        let func_idx = (num_imports + local_idx) as u32;
        func_offsets[func_idx as usize] = cb.pos();
        let nparams = vf.num_params as usize;
        let nlocals = vf.num_locals as usize;
        let max_stack = vf.max_stack as usize;
        let nres = module.types[vf.type_idx as usize].results.len();

        // Prologue: push r14 (aligns rsp % 16 == 0)
        cb.emit(&[0x41, 0x56]);

        // Check call_depth < max_call_depth
        // mov eax, [rbx + OFF_CALL_DEPTH]; cmp eax, [rbx + OFF_MAX_CALL_DEPTH]; jae trap_depth
        cb.emit(&[0x8B, 0x83]);
        cb.emit_i32(OFF_CALL_DEPTH);
        cb.emit(&[0x3B, 0x83]);
        cb.emit_i32(OFF_MAX_CALL_DEPTH);
        let j_depth_ok = cb.jcc_rel32(0x82); // jb ok
        // Store depth & limit and trap
        cb.emit(&[0x48, 0x89, 0x83]);
        cb.emit_i32(OFF_TRAP_ARG0);
        cb.emit(&[0x8B, 0x8B]);
        cb.emit_i32(OFF_MAX_CALL_DEPTH);
        cb.emit(&[0x48, 0x89, 0x8B]);
        cb.emit_i32(OFF_TRAP_ARG1);
        cb.emit_trap_jump(trap_exit, TRAP_CALL_DEPTH, func_idx, None);
        let depth_ok = cb.pos();
        cb.patch_rel32(j_depth_ok, depth_ok);
        // inc eax; mov [rbx + OFF_CALL_DEPTH], eax
        cb.emit(&[0xFF, 0xC0, 0x89, 0x83]);
        cb.emit_i32(OFF_CALL_DEPTH);

        // lbase = r13 - nparams * 8
        if nparams == 0 {
            // mov r14, r13
            cb.emit(&[0x4D, 0x89, 0xEE]);
        } else {
            // lea r14, [r13 - nparams * 8]
            cb.emit(&[0x4D, 0x8D, 0xB5]);
            cb.emit_i32(-((nparams * 8) as i32));
        }

        // Check value stack limit: r14 + (nlocals + max_stack)*8 <= stack_limit
        let frame_bytes = ((nlocals + max_stack) * 8) as i32;
        if frame_bytes > 0 {
            // lea rax, [r14 + frame_bytes]
            cb.emit(&[0x49, 0x8D, 0x86]);
            cb.emit_i32(frame_bytes);
            // cmp rax, [rbx + OFF_STACK_LIMIT]
            cb.emit(&[0x48, 0x3B, 0x83]);
            cb.emit_i32(OFF_STACK_LIMIT);
            let j_stk_ok = cb.jcc_rel32(0x86); // jbe ok
            cb.emit_trap_jump(trap_exit, TRAP_STACK_OVERFLOW, func_idx, None);
            let stk_ok = cb.pos();
            cb.patch_rel32(j_stk_ok, stk_ok);
        }

        // Zero non-param locals [nparams..nlocals)
        let extra_locals = nlocals.saturating_sub(nparams);
        if extra_locals > 0 {
            if extra_locals <= 8 {
                // xor eax, eax
                cb.emit(&[0x31, 0xC0]);
                for i in nparams..nlocals {
                    // mov [r14 + i*8], rax
                    cb.emit(&[0x49, 0x89, 0x86]);
                    cb.emit_i32((i * 8) as i32);
                }
            } else {
                // xor eax, eax; mov ecx, extra_locals; lea rdi, [r14 + nparams*8]; rep stosq
                cb.emit(&[0x31, 0xC0, 0xB9]);
                cb.emit_u32(extra_locals as u32);
                cb.emit(&[0x49, 0x8D, 0xBE]);
                cb.emit_i32((nparams * 8) as i32);
                cb.emit(&[0xF3, 0x48, 0xAB]);
            }
        }

        // vsp = r14 + nlocals * 8
        if nlocals == 0 {
            cb.emit(&[0x4D, 0x89, 0xF5]);
        } else {
            cb.emit(&[0x4D, 0x8D, 0xAE]);
            cb.emit_i32((nlocals * 8) as i32);
        }

        let mut op_offsets = vec![0usize; vf.ops.len()];
        let mut pending_jumps: Vec<(usize, u32)> = Vec::new();
        let mut epilogue_jumps: Vec<usize> = Vec::new();

        for (pc, &op) in vf.ops.iter().enumerate() {
            op_offsets[pc] = cb.pos();
            match op {
                Op::Nop => {}
                Op::Unreachable => {
                    cb.emit_trap_jump(trap_exit, TRAP_UNREACHABLE, func_idx, Some(pc as u32));
                }
                Op::ConsumeFuel(cost) => {
                    let retry_fuel = cb.pos();
                    // sub r15, imm32; jae ok
                    cb.emit(&[0x49, 0x81, 0xEF]);
                    cb.emit_u32(cost);
                    let j_ok = cb.jcc_rel32(0x83); // jae (CF == 0)
                    // Cold branch: restore r15, record pc/func, call yield_or_trap_stub, then retry
                    cb.emit(&[0x49, 0x81, 0xC7]); // add r15, cost
                    cb.emit_u32(cost);
                    cb.emit(&[0xC7, 0x83]); // mov dword ptr [rbx + OFF_TRAP_FUNC], func_idx
                    cb.emit_i32(OFF_TRAP_FUNC);
                    cb.emit_u32(func_idx);
                    cb.emit(&[0x48, 0xC7, 0x83]); // mov qword ptr [rbx + OFF_TRAP_ARG0], pc
                    cb.emit_i32(OFF_TRAP_ARG0);
                    cb.emit_i32(pc as i32);
                    cb.emit(&[0xE8]); // call yield_or_trap_stub
                    let call_disp_pos = cb.pos();
                    cb.emit_i32(0);
                    cb.patch_rel32(call_disp_pos, yield_or_trap_stub);
                    let j_retry = cb.jmp_rel32();
                    cb.patch_rel32(j_retry, retry_fuel);
                    let ok = cb.pos();
                    cb.patch_rel32(j_ok, ok);
                }
                Op::Br(bt) => {
                    cb.emit_branch_adjust(bt);
                    let j = cb.jmp_rel32();
                    pending_jumps.push((j, bt.pc));
                }
                Op::BrIf(bt) => {
                    cb.pop_vsp_rax();
                    // test eax, eax; jz skip
                    cb.emit(&[0x85, 0xC0]);
                    let j_skip = cb.jcc_rel32(0x84);
                    cb.emit_branch_adjust(bt);
                    let j_take = cb.jmp_rel32();
                    pending_jumps.push((j_take, bt.pc));
                    let skip = cb.pos();
                    cb.patch_rel32(j_skip, skip);
                }
                Op::BrTable {
                    targets_off,
                    targets_len,
                    default,
                } => {
                    cb.pop_vsp_rax();
                    for i in 0..targets_len {
                        // cmp eax, i; jne next
                        cb.emit(&[0x3D]);
                        cb.emit_u32(i);
                        let j_next = cb.jcc_rel32(0x85);
                        let bt = vf.br_tables[(targets_off + i) as usize];
                        cb.emit_branch_adjust(bt);
                        let j_take = cb.jmp_rel32();
                        pending_jumps.push((j_take, bt.pc));
                        let next = cb.pos();
                        cb.patch_rel32(j_next, next);
                    }
                    cb.emit_branch_adjust(default);
                    let j_def = cb.jmp_rel32();
                    pending_jumps.push((j_def, default.pc));
                }
                Op::Return => {
                    let j = cb.jmp_rel32();
                    epilogue_jumps.push(j);
                }
                Op::Call(callee) => {
                    let c = cb.call_rel32();
                    pending_calls.push((c, callee));
                }
                Op::CallIndirect { type_idx } => {
                    let expected_canon = canon_types[type_idx as usize];
                    cb.pop_vsp_rax();
                    // mov eax, eax (zero-extend u32 elem_idx -> u64 rax)
                    cb.emit(&[0x89, 0xC0]);
                    // cmp rax, [rbx + OFF_TABLE_LEN]; jb in_bounds
                    cb.emit(&[0x48, 0x3B, 0x83]);
                    cb.emit_i32(OFF_TABLE_LEN);
                    let j_in = cb.jcc_rel32(0x82);
                    cb.mov_rbx_disp32_rax(OFF_TRAP_ARG0);
                    cb.emit_trap_jump(trap_exit, TRAP_INDIRECT_UNDEF, func_idx, None);
                    let in_bounds = cb.pos();
                    cb.patch_rel32(j_in, in_bounds);
                    // mov rdx, [rbx + OFF_TABLE_PTRS]; mov rcx, [rdx + rax*8]; test rcx, rcx; jnz defined
                    cb.emit(&[0x48, 0x8B, 0x93]);
                    cb.emit_i32(OFF_TABLE_PTRS);
                    cb.emit(&[0x48, 0x8B, 0x0C, 0xC2, 0x48, 0x85, 0xC9]);
                    let j_def = cb.jcc_rel32(0x85);
                    cb.mov_rbx_disp32_rax(OFF_TRAP_ARG0);
                    cb.emit_trap_jump(trap_exit, TRAP_INDIRECT_UNDEF, func_idx, None);
                    let defined = cb.pos();
                    cb.patch_rel32(j_def, defined);
                    // mov rdx, [rbx + OFF_TABLE_TYPES]; cmp dword [rdx + rax*4], expected_canon; je type_ok
                    cb.emit(&[0x48, 0x8B, 0x93]);
                    cb.emit_i32(OFF_TABLE_TYPES);
                    cb.emit(&[0x81, 0x3C, 0x82]);
                    cb.emit_u32(expected_canon);
                    let j_tok = cb.jcc_rel32(0x84);
                    cb.emit_trap_jump(trap_exit, TRAP_INDIRECT_TYPE, func_idx, None);
                    let type_ok = cb.pos();
                    cb.patch_rel32(j_tok, type_ok);
                    // call rcx
                    cb.emit(&[0xFF, 0xD1]);
                }
                Op::Drop => {
                    // sub r13, 8
                    cb.emit(&[0x49, 0x83, 0xED, 0x08]);
                }
                Op::Select => {
                    // sub r13, 16; mov ecx, [r13 + 8]; test ecx, ecx; jnz keep_v1; mov rax, [r13]; mov [r13 - 8], rax
                    cb.emit(&[0x49, 0x83, 0xED, 0x10, 0x41, 0x8B, 0x4D, 0x08, 0x85, 0xC9]);
                    let j_keep = cb.jcc_rel32(0x85);
                    cb.emit(&[0x49, 0x8B, 0x45, 0x00, 0x49, 0x89, 0x45, 0xF8]);
                    let keep = cb.pos();
                    cb.patch_rel32(j_keep, keep);
                }
                Op::LocalGet(i) => {
                    // mov rax, [r14 + i*8]; push_vsp_rax
                    cb.emit(&[0x49, 0x8B, 0x86]);
                    cb.emit_i32((i * 8) as i32);
                    cb.push_vsp_rax();
                }
                Op::LocalSet(i) => {
                    cb.pop_vsp_rax();
                    // mov [r14 + i*8], rax
                    cb.emit(&[0x49, 0x89, 0x86]);
                    cb.emit_i32((i * 8) as i32);
                }
                Op::LocalTee(i) => {
                    // mov rax, [r13 - 8]; mov [r14 + i*8], rax
                    cb.emit(&[0x49, 0x8B, 0x45, 0xF8, 0x49, 0x89, 0x86]);
                    cb.emit_i32((i * 8) as i32);
                }
                Op::GlobalGet(i) => {
                    // mov rdx, [rbx + OFF_GLOBALS_PTR]; mov rax, [rdx + i*8]; push_vsp_rax
                    cb.emit(&[0x48, 0x8B, 0x93]);
                    cb.emit_i32(OFF_GLOBALS_PTR);
                    cb.emit(&[0x48, 0x8B, 0x82]);
                    cb.emit_i32((i * 8) as i32);
                    cb.push_vsp_rax();
                }
                Op::GlobalSet(i) => {
                    cb.pop_vsp_rax();
                    cb.emit(&[0x48, 0x8B, 0x93]);
                    cb.emit_i32(OFF_GLOBALS_PTR);
                    cb.emit(&[0x48, 0x89, 0x82]);
                    cb.emit_i32((i * 8) as i32);
                }

                Op::I32Load(off)
                | Op::I64Load(off)
                | Op::F32Load(off)
                | Op::F64Load(off)
                | Op::I32Load8S(off)
                | Op::I32Load8U(off)
                | Op::I32Load16S(off)
                | Op::I32Load16U(off)
                | Op::I64Load8S(off)
                | Op::I64Load8U(off)
                | Op::I64Load16S(off)
                | Op::I64Load16U(off)
                | Op::I64Load32S(off)
                | Op::I64Load32U(off) => {
                    let width: u32 = match op {
                        Op::I32Load8S(_)
                        | Op::I32Load8U(_)
                        | Op::I64Load8S(_)
                        | Op::I64Load8U(_) => 1,
                        Op::I32Load16S(_)
                        | Op::I32Load16U(_)
                        | Op::I64Load16S(_)
                        | Op::I64Load16U(_) => 2,
                        Op::I32Load(_) | Op::F32Load(_) | Op::I64Load32S(_) | Op::I64Load32U(_) => {
                            4
                        }
                        Op::I64Load(_) | Op::F64Load(_) => 8,
                        _ => unreachable!(),
                    };
                    cb.pop_vsp_rax();
                    cb.emit_effective_addr_rax(off);
                    // lea rdx, [rax + width]; cmp rdx, [rbx + OFF_MEM_LEN]; jbe ok
                    cb.emit(&[0x48, 0x8D, 0x50, width as u8, 0x48, 0x3B, 0x93]);
                    cb.emit_i32(OFF_MEM_LEN);
                    let j_ok = cb.jcc_rel32(0x86);
                    cb.mov_rbx_disp32_rax(OFF_TRAP_ARG0);
                    cb.emit(&[0x48, 0xC7, 0x83]);
                    cb.emit_i32(OFF_TRAP_ARG1);
                    cb.emit_i32(width as i32);
                    cb.emit_trap_jump(trap_exit, TRAP_OOB_MEMORY, func_idx, None);
                    let ok = cb.pos();
                    cb.patch_rel32(j_ok, ok);
                    // Load from [r12 + rax] into rax
                    match op {
                        Op::I32Load(_) | Op::F32Load(_) | Op::I64Load32U(_) => {
                            // mov eax, [r12 + rax] (zero-extends to rax)
                            cb.emit(&[0x41, 0x8B, 0x04, 0x04]);
                        }
                        Op::I64Load(_) | Op::F64Load(_) => {
                            // mov rax, [r12 + rax]
                            cb.emit(&[0x49, 0x8B, 0x04, 0x04]);
                        }
                        Op::I32Load8S(_) => {
                            // movsx eax, byte [r12 + rax]
                            cb.emit(&[0x41, 0x0F, 0xBE, 0x04, 0x04]);
                        }
                        Op::I32Load8U(_) | Op::I64Load8U(_) => {
                            // movzx eax, byte [r12 + rax]
                            cb.emit(&[0x41, 0x0F, 0xB6, 0x04, 0x04]);
                        }
                        Op::I32Load16S(_) => {
                            // movsx eax, word [r12 + rax]
                            cb.emit(&[0x41, 0x0F, 0xBF, 0x04, 0x04]);
                        }
                        Op::I32Load16U(_) | Op::I64Load16U(_) => {
                            // movzx eax, word [r12 + rax]
                            cb.emit(&[0x41, 0x0F, 0xB7, 0x04, 0x04]);
                        }
                        Op::I64Load8S(_) => {
                            // movsx rax, byte [r12 + rax]
                            cb.emit(&[0x49, 0x0F, 0xBE, 0x04, 0x04]);
                        }
                        Op::I64Load16S(_) => {
                            // movsx rax, word [r12 + rax]
                            cb.emit(&[0x49, 0x0F, 0xBF, 0x04, 0x04]);
                        }
                        Op::I64Load32S(_) => {
                            // movsxd rax, dword [r12 + rax]
                            cb.emit(&[0x49, 0x63, 0x04, 0x04]);
                        }
                        _ => unreachable!(),
                    }
                    cb.push_vsp_rax();
                }

                Op::I32Store(off)
                | Op::I64Store(off)
                | Op::F32Store(off)
                | Op::F64Store(off)
                | Op::I32Store8(off)
                | Op::I32Store16(off)
                | Op::I64Store8(off)
                | Op::I64Store16(off)
                | Op::I64Store32(off) => {
                    let width: u32 = match op {
                        Op::I32Store8(_) | Op::I64Store8(_) => 1,
                        Op::I32Store16(_) | Op::I64Store16(_) => 2,
                        Op::I32Store(_) | Op::F32Store(_) | Op::I64Store32(_) => 4,
                        Op::I64Store(_) | Op::F64Store(_) => 8,
                        _ => unreachable!(),
                    };
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit_effective_addr_rax(off);
                    if module.rodata_end > 0 {
                        // cmp rax, [rbx + OFF_RODATA_END]; jae ro_ok
                        cb.emit(&[0x48, 0x3B, 0x83]);
                        cb.emit_i32(OFF_RODATA_END);
                        let j_ro = cb.jcc_rel32(0x83);
                        cb.mov_rbx_disp32_rax(OFF_TRAP_ARG0);
                        cb.emit_trap_jump(trap_exit, TRAP_RODATA_WRITE, func_idx, None);
                        let ro_ok = cb.pos();
                        cb.patch_rel32(j_ro, ro_ok);
                    }
                    // lea rdx, [rax + width]; cmp rdx, [rbx + OFF_WRITABLE_LEN]; jbe ok
                    cb.emit(&[0x48, 0x8D, 0x50, width as u8, 0x48, 0x3B, 0x93]);
                    cb.emit_i32(OFF_WRITABLE_LEN);
                    let j_ok = cb.jcc_rel32(0x86);
                    cb.mov_rbx_disp32_rax(OFF_TRAP_ARG0);
                    cb.emit(&[0x48, 0xC7, 0x83]);
                    cb.emit_i32(OFF_TRAP_ARG1);
                    cb.emit_i32(width as i32);
                    cb.emit_trap_jump(trap_exit, TRAP_OOB_MEMORY, func_idx, None);
                    let ok = cb.pos();
                    cb.patch_rel32(j_ok, ok);

                    match width {
                        1 => cb.emit(&[0x41, 0x88, 0x0C, 0x04]), // mov [r12 + rax], cl
                        2 => cb.emit(&[0x66, 0x41, 0x89, 0x0C, 0x04]), // mov [r12 + rax], cx
                        4 => cb.emit(&[0x41, 0x89, 0x0C, 0x04]), // mov [r12 + rax], ecx
                        8 => cb.emit(&[0x49, 0x89, 0x0C, 0x04]), // mov [r12 + rax], rcx
                        _ => unreachable!(),
                    }
                    // Mark dirty bitmap bit(s):
                    // mov rsi, [rbx + OFF_DIRTY_BITMAP]
                    cb.emit(&[0x48, 0x8B, 0xB3]);
                    cb.emit_i32(OFF_DIRTY_BITMAP);
                    // mov rdi, rax; shr rdi, 12; bts [rsi], rdi
                    cb.emit(&[
                        0x48, 0x89, 0xC7, 0x48, 0xC1, 0xEF, 0x0C, 0x48, 0x0F, 0xAB, 0x3E,
                    ]);
                    if width > 1 {
                        // lea rdi, [rax + width - 1]; shr rdi, 12; bts [rsi], rdi
                        cb.emit(&[
                            0x48,
                            0x8D,
                            0x78,
                            (width - 1) as u8,
                            0x48,
                            0xC1,
                            0xEF,
                            0x0C,
                            0x48,
                            0x0F,
                            0xAB,
                            0x3E,
                        ]);
                    }
                }

                Op::MemorySize => {
                    cb.bytes.push(0xB8);
                    cb.emit_u32(module.initial_memory_pages);
                    cb.push_vsp_rax();
                }
                Op::MemoryGrow => {
                    // Discard delta and push u32::MAX (-1i32)
                    cb.emit(&[0x49, 0x83, 0xED, 0x08, 0xB8]);
                    cb.emit_u32(u32::MAX);
                    cb.push_vsp_rax();
                }
                Op::MemoryCopy => cb.emit_slow_call(SlowOp::MemoryCopy, 0, func_idx, trap_exit),
                Op::MemoryFill => cb.emit_slow_call(SlowOp::MemoryFill, 0, func_idx, trap_exit),
                Op::MemoryInit(s) => cb.emit_slow_call(SlowOp::MemoryInit, s, func_idx, trap_exit),
                Op::DataDrop(s) => cb.emit_slow_call(SlowOp::DataDrop, s, func_idx, trap_exit),

                Op::I32Const(c) => {
                    cb.bytes.push(0xB8);
                    cb.emit_u32(c as u32);
                    cb.push_vsp_rax();
                }
                Op::F32Const(bits) => {
                    cb.bytes.push(0xB8);
                    cb.emit_u32(bits);
                    cb.push_vsp_rax();
                }
                Op::I64Const(c) => {
                    cb.emit(&[0x48, 0xB8]);
                    cb.emit_u64(c as u64);
                    cb.push_vsp_rax();
                }
                Op::F64Const(bits) => {
                    cb.emit(&[0x48, 0xB8]);
                    cb.emit_u64(bits);
                    cb.push_vsp_rax();
                }

                Op::I32Eqz => {
                    cb.pop_vsp_rax();
                    // test eax, eax; sete al; movzx eax, al
                    cb.emit(&[0x85, 0xC0, 0x0F, 0x94, 0xC0, 0x0F, 0xB6, 0xC0]);
                    cb.push_vsp_rax();
                }
                Op::I32Eq
                | Op::I32Ne
                | Op::I32LtS
                | Op::I32LtU
                | Op::I32GtS
                | Op::I32GtU
                | Op::I32LeS
                | Op::I32LeU
                | Op::I32GeS
                | Op::I32GeU => {
                    cb.pop_two_vsp_rax_rcx();
                    let setcc = match op {
                        Op::I32Eq => 0x94,
                        Op::I32Ne => 0x95,
                        Op::I32LtS => 0x9C,
                        Op::I32LtU => 0x92,
                        Op::I32GtS => 0x9F,
                        Op::I32GtU => 0x97,
                        Op::I32LeS => 0x9E,
                        Op::I32LeU => 0x96,
                        Op::I32GeS => 0x9D,
                        Op::I32GeU => 0x93,
                        _ => unreachable!(),
                    };
                    // cmp eax, ecx; setcc al; movzx eax, al
                    cb.emit(&[0x39, 0xC8, 0x0F, setcc, 0xC0, 0x0F, 0xB6, 0xC0]);
                    cb.push_vsp_rax();
                }
                Op::I64Eqz => {
                    cb.pop_vsp_rax();
                    // test rax, rax; sete al; movzx eax, al
                    cb.emit(&[0x48, 0x85, 0xC0, 0x0F, 0x94, 0xC0, 0x0F, 0xB6, 0xC0]);
                    cb.push_vsp_rax();
                }
                Op::I64Eq
                | Op::I64Ne
                | Op::I64LtS
                | Op::I64LtU
                | Op::I64GtS
                | Op::I64GtU
                | Op::I64LeS
                | Op::I64LeU
                | Op::I64GeS
                | Op::I64GeU => {
                    cb.pop_two_vsp_rax_rcx();
                    let setcc = match op {
                        Op::I64Eq => 0x94,
                        Op::I64Ne => 0x95,
                        Op::I64LtS => 0x9C,
                        Op::I64LtU => 0x92,
                        Op::I64GtS => 0x9F,
                        Op::I64GtU => 0x97,
                        Op::I64LeS => 0x9E,
                        Op::I64LeU => 0x96,
                        Op::I64GeS => 0x9D,
                        Op::I64GeU => 0x93,
                        _ => unreachable!(),
                    };
                    // cmp rax, rcx; setcc al; movzx eax, al
                    cb.emit(&[0x48, 0x39, 0xC8, 0x0F, setcc, 0xC0, 0x0F, 0xB6, 0xC0]);
                    cb.push_vsp_rax();
                }

                Op::I32Clz => {
                    cb.pop_vsp_rax();
                    // test eax, eax; jnz non_zero; mov eax, 32; jmp done; non_zero: bsr eax, eax; xor eax, 31
                    cb.emit(&[0x85, 0xC0]);
                    let j_nz = cb.jcc_rel32(0x85);
                    cb.emit(&[0xB8, 32, 0, 0, 0]);
                    let j_done = cb.jmp_rel32();
                    let nz = cb.pos();
                    cb.patch_rel32(j_nz, nz);
                    cb.emit(&[0x0F, 0xBD, 0xC0, 0x83, 0xF0, 31]);
                    let done = cb.pos();
                    cb.patch_rel32(j_done, done);
                    cb.push_vsp_rax();
                }
                Op::I32Ctz => {
                    cb.pop_vsp_rax();
                    cb.emit(&[0x85, 0xC0]);
                    let j_nz = cb.jcc_rel32(0x85);
                    cb.emit(&[0xB8, 32, 0, 0, 0]);
                    let j_done = cb.jmp_rel32();
                    let nz = cb.pos();
                    cb.patch_rel32(j_nz, nz);
                    cb.emit(&[0x0F, 0xBC, 0xC0]);
                    let done = cb.pos();
                    cb.patch_rel32(j_done, done);
                    cb.push_vsp_rax();
                }
                Op::I32Popcnt => cb.emit_slow_call(SlowOp::I32Popcnt, 0, func_idx, trap_exit),

                Op::I32Add => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0x01, 0xC8]);
                    cb.push_vsp_rax();
                }
                Op::I32Sub => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0x29, 0xC8]);
                    cb.push_vsp_rax();
                }
                Op::I32Mul => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0x0F, 0xAF, 0xC1]);
                    cb.push_vsp_rax();
                }
                Op::I32DivS => {
                    cb.pop_two_vsp_rax_rcx();
                    // test ecx, ecx; jnz nz; trap_div_zero
                    cb.emit(&[0x85, 0xC9]);
                    let j_nz = cb.jcc_rel32(0x85);
                    cb.emit_trap_jump(trap_exit, TRAP_DIV_BY_ZERO, func_idx, None);
                    let nz = cb.pos();
                    cb.patch_rel32(j_nz, nz);
                    // cmp eax, 0x80000000; jne ok; cmp ecx, -1; jne ok; trap_ovf
                    cb.emit(&[0x3D, 0x00, 0x00, 0x00, 0x80]);
                    let j_ok1 = cb.jcc_rel32(0x85);
                    cb.emit(&[0x83, 0xF9, 0xFF]);
                    let j_ok2 = cb.jcc_rel32(0x85);
                    cb.emit_trap_jump(trap_exit, TRAP_INT_OVERFLOW, func_idx, None);
                    let ok = cb.pos();
                    cb.patch_rel32(j_ok1, ok);
                    cb.patch_rel32(j_ok2, ok);
                    // cdq; idiv ecx; mov eax, eax
                    cb.emit(&[0x99, 0xF7, 0xF9, 0x89, 0xC0]);
                    cb.push_vsp_rax();
                }
                Op::I32DivU => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0x85, 0xC9]);
                    let j_nz = cb.jcc_rel32(0x85);
                    cb.emit_trap_jump(trap_exit, TRAP_DIV_BY_ZERO, func_idx, None);
                    let nz = cb.pos();
                    cb.patch_rel32(j_nz, nz);
                    // xor edx, edx; div ecx; mov eax, eax
                    cb.emit(&[0x31, 0xD2, 0xF7, 0xF1, 0x89, 0xC0]);
                    cb.push_vsp_rax();
                }
                Op::I32RemS => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0x85, 0xC9]);
                    let j_nz = cb.jcc_rel32(0x85);
                    cb.emit_trap_jump(trap_exit, TRAP_DIV_BY_ZERO, func_idx, None);
                    let nz = cb.pos();
                    cb.patch_rel32(j_nz, nz);
                    cb.emit(&[0x3D, 0x00, 0x00, 0x00, 0x80]);
                    let j_ok1 = cb.jcc_rel32(0x85);
                    cb.emit(&[0x83, 0xF9, 0xFF]);
                    let j_ok2 = cb.jcc_rel32(0x85);
                    cb.emit(&[0x31, 0xC0]); // xor eax, eax
                    let j_done = cb.jmp_rel32();
                    let ok = cb.pos();
                    cb.patch_rel32(j_ok1, ok);
                    cb.patch_rel32(j_ok2, ok);
                    // cdq; idiv ecx; mov eax, edx
                    cb.emit(&[0x99, 0xF7, 0xF9, 0x89, 0xD0]);
                    let done = cb.pos();
                    cb.patch_rel32(j_done, done);
                    cb.push_vsp_rax();
                }
                Op::I32RemU => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0x85, 0xC9]);
                    let j_nz = cb.jcc_rel32(0x85);
                    cb.emit_trap_jump(trap_exit, TRAP_DIV_BY_ZERO, func_idx, None);
                    let nz = cb.pos();
                    cb.patch_rel32(j_nz, nz);
                    // xor edx, edx; div ecx; mov eax, edx
                    cb.emit(&[0x31, 0xD2, 0xF7, 0xF1, 0x89, 0xD0]);
                    cb.push_vsp_rax();
                }
                Op::I32And => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0x21, 0xC8]);
                    cb.push_vsp_rax();
                }
                Op::I32Or => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0x09, 0xC8]);
                    cb.push_vsp_rax();
                }
                Op::I32Xor => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0x31, 0xC8]);
                    cb.push_vsp_rax();
                }
                Op::I32Shl => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0xD3, 0xE0]);
                    cb.push_vsp_rax();
                }
                Op::I32ShrS => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0xD3, 0xF8]);
                    cb.push_vsp_rax();
                }
                Op::I32ShrU => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0xD3, 0xE8]);
                    cb.push_vsp_rax();
                }
                Op::I32Rotl => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0xD3, 0xC0]);
                    cb.push_vsp_rax();
                }
                Op::I32Rotr => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0xD3, 0xC8]);
                    cb.push_vsp_rax();
                }

                Op::I64Clz => {
                    cb.pop_vsp_rax();
                    cb.emit(&[0x48, 0x85, 0xC0]);
                    let j_nz = cb.jcc_rel32(0x85);
                    cb.emit(&[0xB8, 64, 0, 0, 0]);
                    let j_done = cb.jmp_rel32();
                    let nz = cb.pos();
                    cb.patch_rel32(j_nz, nz);
                    cb.emit(&[0x48, 0x0F, 0xBD, 0xC0, 0x83, 0xF0, 63]);
                    let done = cb.pos();
                    cb.patch_rel32(j_done, done);
                    cb.push_vsp_rax();
                }
                Op::I64Ctz => {
                    cb.pop_vsp_rax();
                    cb.emit(&[0x48, 0x85, 0xC0]);
                    let j_nz = cb.jcc_rel32(0x85);
                    cb.emit(&[0xB8, 64, 0, 0, 0]);
                    let j_done = cb.jmp_rel32();
                    let nz = cb.pos();
                    cb.patch_rel32(j_nz, nz);
                    cb.emit(&[0x48, 0x0F, 0xBC, 0xC0]);
                    let done = cb.pos();
                    cb.patch_rel32(j_done, done);
                    cb.push_vsp_rax();
                }
                Op::I64Popcnt => cb.emit_slow_call(SlowOp::I64Popcnt, 0, func_idx, trap_exit),

                Op::I64Add => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0x48, 0x01, 0xC8]);
                    cb.push_vsp_rax();
                }
                Op::I64Sub => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0x48, 0x29, 0xC8]);
                    cb.push_vsp_rax();
                }
                Op::I64Mul => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0x48, 0x0F, 0xAF, 0xC1]);
                    cb.push_vsp_rax();
                }
                Op::I64DivS => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0x48, 0x85, 0xC9]);
                    let j_nz = cb.jcc_rel32(0x85);
                    cb.emit_trap_jump(trap_exit, TRAP_DIV_BY_ZERO, func_idx, None);
                    let nz = cb.pos();
                    cb.patch_rel32(j_nz, nz);
                    // mov rdx, i64::MIN; cmp rax, rdx; jne ok; cmp rcx, -1; jne ok; trap_ovf
                    cb.emit(&[0x48, 0xBA]);
                    cb.emit_u64(i64::MIN as u64);
                    cb.emit(&[0x48, 0x39, 0xD0]);
                    let j_ok1 = cb.jcc_rel32(0x85);
                    cb.emit(&[0x48, 0x83, 0xF9, 0xFF]);
                    let j_ok2 = cb.jcc_rel32(0x85);
                    cb.emit_trap_jump(trap_exit, TRAP_INT_OVERFLOW, func_idx, None);
                    let ok = cb.pos();
                    cb.patch_rel32(j_ok1, ok);
                    cb.patch_rel32(j_ok2, ok);
                    // cqo; idiv rcx
                    cb.emit(&[0x48, 0x99, 0x48, 0xF7, 0xF9]);
                    cb.push_vsp_rax();
                }
                Op::I64DivU => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0x48, 0x85, 0xC9]);
                    let j_nz = cb.jcc_rel32(0x85);
                    cb.emit_trap_jump(trap_exit, TRAP_DIV_BY_ZERO, func_idx, None);
                    let nz = cb.pos();
                    cb.patch_rel32(j_nz, nz);
                    // xor edx, edx; div rcx
                    cb.emit(&[0x31, 0xD2, 0x48, 0xF7, 0xF1]);
                    cb.push_vsp_rax();
                }
                Op::I64RemS => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0x48, 0x85, 0xC9]);
                    let j_nz = cb.jcc_rel32(0x85);
                    cb.emit_trap_jump(trap_exit, TRAP_DIV_BY_ZERO, func_idx, None);
                    let nz = cb.pos();
                    cb.patch_rel32(j_nz, nz);
                    cb.emit(&[0x48, 0xBA]);
                    cb.emit_u64(i64::MIN as u64);
                    cb.emit(&[0x48, 0x39, 0xD0]);
                    let j_ok1 = cb.jcc_rel32(0x85);
                    cb.emit(&[0x48, 0x83, 0xF9, 0xFF]);
                    let j_ok2 = cb.jcc_rel32(0x85);
                    cb.emit(&[0x31, 0xC0]);
                    let j_done = cb.jmp_rel32();
                    let ok = cb.pos();
                    cb.patch_rel32(j_ok1, ok);
                    cb.patch_rel32(j_ok2, ok);
                    // cqo; idiv rcx; mov rax, rdx
                    cb.emit(&[0x48, 0x99, 0x48, 0xF7, 0xF9, 0x48, 0x89, 0xD0]);
                    let done = cb.pos();
                    cb.patch_rel32(j_done, done);
                    cb.push_vsp_rax();
                }
                Op::I64RemU => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0x48, 0x85, 0xC9]);
                    let j_nz = cb.jcc_rel32(0x85);
                    cb.emit_trap_jump(trap_exit, TRAP_DIV_BY_ZERO, func_idx, None);
                    let nz = cb.pos();
                    cb.patch_rel32(j_nz, nz);
                    // xor edx, edx; div rcx; mov rax, rdx
                    cb.emit(&[0x31, 0xD2, 0x48, 0xF7, 0xF1, 0x48, 0x89, 0xD0]);
                    cb.push_vsp_rax();
                }
                Op::I64And => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0x48, 0x21, 0xC8]);
                    cb.push_vsp_rax();
                }
                Op::I64Or => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0x48, 0x09, 0xC8]);
                    cb.push_vsp_rax();
                }
                Op::I64Xor => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0x48, 0x31, 0xC8]);
                    cb.push_vsp_rax();
                }
                Op::I64Shl => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0x48, 0xD3, 0xE0]);
                    cb.push_vsp_rax();
                }
                Op::I64ShrS => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0x48, 0xD3, 0xF8]);
                    cb.push_vsp_rax();
                }
                Op::I64ShrU => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0x48, 0xD3, 0xE8]);
                    cb.push_vsp_rax();
                }
                Op::I64Rotl => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0x48, 0xD3, 0xC0]);
                    cb.push_vsp_rax();
                }
                Op::I64Rotr => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0x48, 0xD3, 0xC8]);
                    cb.push_vsp_rax();
                }

                Op::I32WrapI64
                | Op::I64ExtendI32U
                | Op::I32ReinterpretF32
                | Op::F32ReinterpretI32 => {
                    cb.pop_vsp_rax();
                    cb.emit(&[0x89, 0xC0]); // mov eax, eax (zero-extend low 32 bits)
                    cb.push_vsp_rax();
                }
                Op::I64ExtendI32S | Op::I64Extend32S => {
                    cb.pop_vsp_rax();
                    cb.emit(&[0x48, 0x63, 0xC0]); // movsxd rax, eax
                    cb.push_vsp_rax();
                }
                Op::I64ReinterpretF64 | Op::F64ReinterpretI64 => {}
                Op::I32Extend8S => {
                    cb.pop_vsp_rax();
                    cb.emit(&[0x0F, 0xBE, 0xC0]); // movsx eax, al
                    cb.push_vsp_rax();
                }
                Op::I32Extend16S => {
                    cb.pop_vsp_rax();
                    cb.emit(&[0x0F, 0xBF, 0xC0]); // movsx eax, ax
                    cb.push_vsp_rax();
                }
                Op::I64Extend8S => {
                    cb.pop_vsp_rax();
                    cb.emit(&[0x48, 0x0F, 0xBE, 0xC0]); // movsx rax, al
                    cb.push_vsp_rax();
                }
                Op::I64Extend16S => {
                    cb.pop_vsp_rax();
                    cb.emit(&[0x48, 0x0F, 0xBF, 0xC0]); // movsx rax, ax
                    cb.push_vsp_rax();
                }

                Op::F32Eq => cb.emit_slow_call(SlowOp::F32Eq, 0, func_idx, trap_exit),
                Op::F32Ne => cb.emit_slow_call(SlowOp::F32Ne, 0, func_idx, trap_exit),
                Op::F32Lt => cb.emit_slow_call(SlowOp::F32Lt, 0, func_idx, trap_exit),
                Op::F32Gt => cb.emit_slow_call(SlowOp::F32Gt, 0, func_idx, trap_exit),
                Op::F32Le => cb.emit_slow_call(SlowOp::F32Le, 0, func_idx, trap_exit),
                Op::F32Ge => cb.emit_slow_call(SlowOp::F32Ge, 0, func_idx, trap_exit),
                Op::F64Eq => cb.emit_slow_call(SlowOp::F64Eq, 0, func_idx, trap_exit),
                Op::F64Ne => cb.emit_slow_call(SlowOp::F64Ne, 0, func_idx, trap_exit),
                Op::F64Lt => cb.emit_slow_call(SlowOp::F64Lt, 0, func_idx, trap_exit),
                Op::F64Gt => cb.emit_slow_call(SlowOp::F64Gt, 0, func_idx, trap_exit),
                Op::F64Le => cb.emit_slow_call(SlowOp::F64Le, 0, func_idx, trap_exit),
                Op::F64Ge => cb.emit_slow_call(SlowOp::F64Ge, 0, func_idx, trap_exit),
                Op::F32Abs => cb.emit_slow_call(SlowOp::F32Abs, 0, func_idx, trap_exit),
                Op::F32Neg => cb.emit_slow_call(SlowOp::F32Neg, 0, func_idx, trap_exit),
                Op::F32Ceil => cb.emit_slow_call(SlowOp::F32Ceil, 0, func_idx, trap_exit),
                Op::F32Floor => cb.emit_slow_call(SlowOp::F32Floor, 0, func_idx, trap_exit),
                Op::F32Trunc => cb.emit_slow_call(SlowOp::F32Trunc, 0, func_idx, trap_exit),
                Op::F32Nearest => cb.emit_slow_call(SlowOp::F32Nearest, 0, func_idx, trap_exit),
                Op::F32Sqrt => cb.emit_slow_call(SlowOp::F32Sqrt, 0, func_idx, trap_exit),
                Op::F32Add => cb.emit_slow_call(SlowOp::F32Add, 0, func_idx, trap_exit),
                Op::F32Sub => cb.emit_slow_call(SlowOp::F32Sub, 0, func_idx, trap_exit),
                Op::F32Mul => cb.emit_slow_call(SlowOp::F32Mul, 0, func_idx, trap_exit),
                Op::F32Div => cb.emit_slow_call(SlowOp::F32Div, 0, func_idx, trap_exit),
                Op::F32Min => cb.emit_slow_call(SlowOp::F32Min, 0, func_idx, trap_exit),
                Op::F32Max => cb.emit_slow_call(SlowOp::F32Max, 0, func_idx, trap_exit),
                Op::F32Copysign => cb.emit_slow_call(SlowOp::F32Copysign, 0, func_idx, trap_exit),
                Op::F64Abs => cb.emit_slow_call(SlowOp::F64Abs, 0, func_idx, trap_exit),
                Op::F64Neg => cb.emit_slow_call(SlowOp::F64Neg, 0, func_idx, trap_exit),
                Op::F64Ceil => cb.emit_slow_call(SlowOp::F64Ceil, 0, func_idx, trap_exit),
                Op::F64Floor => cb.emit_slow_call(SlowOp::F64Floor, 0, func_idx, trap_exit),
                Op::F64Trunc => cb.emit_slow_call(SlowOp::F64Trunc, 0, func_idx, trap_exit),
                Op::F64Nearest => cb.emit_slow_call(SlowOp::F64Nearest, 0, func_idx, trap_exit),
                Op::F64Sqrt => cb.emit_slow_call(SlowOp::F64Sqrt, 0, func_idx, trap_exit),
                Op::F64Add => cb.emit_slow_call(SlowOp::F64Add, 0, func_idx, trap_exit),
                Op::F64Sub => cb.emit_slow_call(SlowOp::F64Sub, 0, func_idx, trap_exit),
                Op::F64Mul => cb.emit_slow_call(SlowOp::F64Mul, 0, func_idx, trap_exit),
                Op::F64Div => cb.emit_slow_call(SlowOp::F64Div, 0, func_idx, trap_exit),
                Op::F64Min => cb.emit_slow_call(SlowOp::F64Min, 0, func_idx, trap_exit),
                Op::F64Max => cb.emit_slow_call(SlowOp::F64Max, 0, func_idx, trap_exit),
                Op::F64Copysign => cb.emit_slow_call(SlowOp::F64Copysign, 0, func_idx, trap_exit),
                Op::I32TruncF32S => cb.emit_slow_call(SlowOp::I32TruncF32S, 0, func_idx, trap_exit),
                Op::I32TruncF32U => cb.emit_slow_call(SlowOp::I32TruncF32U, 0, func_idx, trap_exit),
                Op::I32TruncF64S => cb.emit_slow_call(SlowOp::I32TruncF64S, 0, func_idx, trap_exit),
                Op::I32TruncF64U => cb.emit_slow_call(SlowOp::I32TruncF64U, 0, func_idx, trap_exit),
                Op::I64TruncF32S => cb.emit_slow_call(SlowOp::I64TruncF32S, 0, func_idx, trap_exit),
                Op::I64TruncF32U => cb.emit_slow_call(SlowOp::I64TruncF32U, 0, func_idx, trap_exit),
                Op::I64TruncF64S => cb.emit_slow_call(SlowOp::I64TruncF64S, 0, func_idx, trap_exit),
                Op::I64TruncF64U => cb.emit_slow_call(SlowOp::I64TruncF64U, 0, func_idx, trap_exit),
                Op::F32ConvertI32S => {
                    cb.emit_slow_call(SlowOp::F32ConvertI32S, 0, func_idx, trap_exit)
                }
                Op::F32ConvertI32U => {
                    cb.emit_slow_call(SlowOp::F32ConvertI32U, 0, func_idx, trap_exit)
                }
                Op::F32ConvertI64S => {
                    cb.emit_slow_call(SlowOp::F32ConvertI64S, 0, func_idx, trap_exit)
                }
                Op::F32ConvertI64U => {
                    cb.emit_slow_call(SlowOp::F32ConvertI64U, 0, func_idx, trap_exit)
                }
                Op::F32DemoteF64 => cb.emit_slow_call(SlowOp::F32DemoteF64, 0, func_idx, trap_exit),
                Op::F64ConvertI32S => {
                    cb.emit_slow_call(SlowOp::F64ConvertI32S, 0, func_idx, trap_exit)
                }
                Op::F64ConvertI32U => {
                    cb.emit_slow_call(SlowOp::F64ConvertI32U, 0, func_idx, trap_exit)
                }
                Op::F64ConvertI64S => {
                    cb.emit_slow_call(SlowOp::F64ConvertI64S, 0, func_idx, trap_exit)
                }
                Op::F64ConvertI64U => {
                    cb.emit_slow_call(SlowOp::F64ConvertI64U, 0, func_idx, trap_exit)
                }
                Op::F64PromoteF32 => {
                    cb.emit_slow_call(SlowOp::F64PromoteF32, 0, func_idx, trap_exit)
                }
                Op::I32TruncSatF32S => {
                    cb.emit_slow_call(SlowOp::I32TruncSatF32S, 0, func_idx, trap_exit)
                }
                Op::I32TruncSatF32U => {
                    cb.emit_slow_call(SlowOp::I32TruncSatF32U, 0, func_idx, trap_exit)
                }
                Op::I32TruncSatF64S => {
                    cb.emit_slow_call(SlowOp::I32TruncSatF64S, 0, func_idx, trap_exit)
                }
                Op::I32TruncSatF64U => {
                    cb.emit_slow_call(SlowOp::I32TruncSatF64U, 0, func_idx, trap_exit)
                }
                Op::I64TruncSatF32S => {
                    cb.emit_slow_call(SlowOp::I64TruncSatF32S, 0, func_idx, trap_exit)
                }
                Op::I64TruncSatF32U => {
                    cb.emit_slow_call(SlowOp::I64TruncSatF32U, 0, func_idx, trap_exit)
                }
                Op::I64TruncSatF64S => {
                    cb.emit_slow_call(SlowOp::I64TruncSatF64S, 0, func_idx, trap_exit)
                }
                Op::I64TruncSatF64U => {
                    cb.emit_slow_call(SlowOp::I64TruncSatF64U, 0, func_idx, trap_exit)
                }
            }
        }

        // Function epilogue
        let epilogue_pos = cb.pos();
        for j in epilogue_jumps {
            cb.patch_rel32(j, epilogue_pos);
        }
        for (j, target_pc) in pending_jumps {
            let target_off = op_offsets
                .get(target_pc as usize)
                .copied()
                .unwrap_or(epilogue_pos);
            cb.patch_rel32(j, target_off);
        }

        // dec dword [rbx + OFF_CALL_DEPTH]
        cb.emit(&[0xFF, 0x8B]);
        cb.emit_i32(OFF_CALL_DEPTH);

        if nres == 0 {
            // mov r13, r14
            cb.emit(&[0x4D, 0x89, 0xF5]);
        } else if nres == 1 {
            // mov rax, [r13 - 8]; mov [r14], rax; lea r13, [r14 + 8]
            cb.emit(&[
                0x49, 0x8B, 0x45, 0xF8, 0x49, 0x89, 0x06, 0x4D, 0x8D, 0x6E, 0x08,
            ]);
        } else {
            for i in 0..nres {
                let src_off = -(((nres - i) * 8) as i32);
                cb.emit(&[0x49, 0x8B, 0x85]);
                cb.emit_i32(src_off);
                cb.emit(&[0x49, 0x89, 0x86]);
                cb.emit_i32((i * 8) as i32);
            }
            cb.emit(&[0x4D, 0x8D, 0xAE]);
            cb.emit_i32((nres * 8) as i32);
        }
        // pop r14; ret
        cb.emit(&[0x41, 0x5E, 0xC3]);
    }

    for (disp_pos, callee) in pending_calls {
        let target = func_offsets[callee as usize];
        cb.patch_rel32(disp_pos, target);
    }

    let code_size = cb.bytes.len();
    let max_native = (module.limits.max_code_bytes as usize)
        .saturating_mul(16)
        .max(65_536);
    if code_size > max_native {
        return Err(ContainerError::Codegen(format!(
            "native code size {code_size} exceeds cap {max_native}"
        )));
    }

    let page = velda_core::memory::PAGE_SIZE;
    let map_len = code_size.next_multiple_of(page).max(page);

    // SAFETY: Anonymous private RW mapping of `map_len` bytes, then switched strictly to RX (W^X).
    let raw_ptr = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            map_len,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        )
    };
    if raw_ptr == libc::MAP_FAILED {
        return Err(ContainerError::Codegen(
            "mmap RW for native container code failed".into(),
        ));
    }
    let code_ptr = raw_ptr as *mut u8;

    // SAFETY: `code_ptr` is RW and `code_size <= map_len`.
    unsafe {
        std::ptr::copy_nonoverlapping(cb.bytes.as_ptr(), code_ptr, code_size);
        let rc = libc::mprotect(raw_ptr, map_len, libc::PROT_READ | libc::PROT_EXEC);
        if rc != 0 {
            libc::munmap(raw_ptr, map_len);
            return Err(ContainerError::Codegen(
                "mprotect(PROT_READ | PROT_EXEC) failed".into(),
            ));
        }
    }

    let mut table_ptrs = Vec::with_capacity(module.table.len());
    let mut table_canon_types = Vec::with_capacity(module.table.len());
    for entry in &module.table {
        match *entry {
            Some(fidx) => {
                let p = (code_ptr as usize) + func_offsets[fidx as usize];
                let tidx = module.func_type_index(fidx).unwrap() as usize;
                table_ptrs.push(p);
                table_canon_types.push(canon_types[tidx]);
            }
            None => {
                table_ptrs.push(0);
                table_canon_types.push(u32::MAX);
            }
        }
    }

    Ok(NativeModule {
        code_ptr,
        code_len: map_len,
        entry_trampoline_off,
        fiber_entry_trampoline_off,
        fiber_resume_trampoline_off,
        func_offsets: func_offsets.into_boxed_slice(),
        table_ptrs: table_ptrs.into_boxed_slice(),
        table_canon_types: table_canon_types.into_boxed_slice(),
    })
}
