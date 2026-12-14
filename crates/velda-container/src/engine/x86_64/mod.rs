mod asm;
mod codegen;

pub use codegen::compile_x86_64;

use std::mem::offset_of;

use crate::abi::host::{ContainerHostCtx, HostDispatch, HostMemBounds};
use crate::engine::vm::{
    wasm_f32_max, wasm_f32_min, wasm_f64_max, wasm_f64_min, wasm_i32_trunc_f32_s,
    wasm_i32_trunc_f32_u, wasm_i32_trunc_f64_s, wasm_i32_trunc_f64_u, wasm_i64_trunc_f32_s,
    wasm_i64_trunc_f32_u, wasm_i64_trunc_f64_s, wasm_i64_trunc_f64_u,
};
use crate::error::ContainerTrap;
use crate::runtime::arena::ContainerArena;
use crate::wasm::decode::HostFuncId;
use crate::wasm::validate::ValidatedModule;

pub(super) const TRAP_OUT_OF_FUEL: u32 = 1;
pub(super) const TRAP_OOB_MEMORY: u32 = 2;
pub(super) const TRAP_RODATA_WRITE: u32 = 3;
pub(super) const TRAP_DIV_BY_ZERO: u32 = 4;
pub(super) const TRAP_INT_OVERFLOW: u32 = 5;
pub(super) const TRAP_INVALID_FLOAT_INT: u32 = 6;
pub(super) const TRAP_UNREACHABLE: u32 = 7;
pub(super) const TRAP_CALL_DEPTH: u32 = 8;
pub(super) const TRAP_STACK_OVERFLOW: u32 = 9;
pub(super) const TRAP_INDIRECT_UNDEF: u32 = 10;
pub(super) const TRAP_INDIRECT_TYPE: u32 = 11;
pub(super) const TRAP_HOST: u32 = 12;
pub(super) const TRAP_OUT_OF_MEMORY: u32 = 13;

#[repr(C)]
pub(crate) struct NativeExecCtx {
    trampoline_rsp: usize,
    host_call_rsp: usize,
    guest_rsp: usize,
    mem_base: *mut u8,
    mem_len: u64,
    current_linear_len: u64,
    max_linear_len: u64,
    log_buf_off: u64,
    log_buf_end: u64,
    ro_tail_end: u64,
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

pub(super) const OFF_TRAMPOLINE_RSP: i32 = offset_of!(NativeExecCtx, trampoline_rsp) as i32;
pub(super) const OFF_HOST_CALL_RSP: i32 = offset_of!(NativeExecCtx, host_call_rsp) as i32;
pub(super) const OFF_GUEST_RSP: i32 = offset_of!(NativeExecCtx, guest_rsp) as i32;
pub(super) const OFF_MEM_BASE: i32 = offset_of!(NativeExecCtx, mem_base) as i32;
pub(super) const OFF_CURRENT_LINEAR_LEN: i32 = offset_of!(NativeExecCtx, current_linear_len) as i32;
pub(super) const OFF_LOG_BUF_OFF: i32 = offset_of!(NativeExecCtx, log_buf_off) as i32;
pub(super) const OFF_LOG_BUF_END: i32 = offset_of!(NativeExecCtx, log_buf_end) as i32;
pub(super) const OFF_RO_TAIL_END: i32 = offset_of!(NativeExecCtx, ro_tail_end) as i32;
pub(super) const OFF_RODATA_END: i32 = offset_of!(NativeExecCtx, rodata_end) as i32;
pub(super) const OFF_VSP: i32 = offset_of!(NativeExecCtx, vsp) as i32;
pub(super) const OFF_LBASE: i32 = offset_of!(NativeExecCtx, lbase) as i32;
pub(super) const OFF_STACK_LIMIT: i32 = offset_of!(NativeExecCtx, stack_limit) as i32;
pub(super) const OFF_FUEL: i32 = offset_of!(NativeExecCtx, fuel) as i32;
pub(super) const OFF_TOTAL_FUEL_REM: i32 = offset_of!(NativeExecCtx, total_fuel_rem) as i32;
pub(super) const OFF_GLOBALS_PTR: i32 = offset_of!(NativeExecCtx, globals_ptr) as i32;
pub(super) const OFF_DIRTY_BITMAP: i32 = offset_of!(NativeExecCtx, dirty_bitmap_ptr) as i32;
pub(super) const OFF_TABLE_PTRS: i32 = offset_of!(NativeExecCtx, table_ptrs) as i32;
pub(super) const OFF_TABLE_TYPES: i32 = offset_of!(NativeExecCtx, table_types) as i32;
pub(super) const OFF_TABLE_LEN: i32 = offset_of!(NativeExecCtx, table_len) as i32;
pub(super) const OFF_CALL_DEPTH: i32 = offset_of!(NativeExecCtx, call_depth) as i32;
pub(super) const OFF_MAX_CALL_DEPTH: i32 = offset_of!(NativeExecCtx, max_call_depth) as i32;
pub(super) const OFF_HOST_TRAMPOLINE: i32 = offset_of!(NativeExecCtx, host_trampoline) as i32;
pub(super) const OFF_SLOW_TRAMPOLINE: i32 = offset_of!(NativeExecCtx, slow_trampoline) as i32;
pub(super) const OFF_TRAP_KIND: i32 = offset_of!(NativeExecCtx, trap_kind) as i32;
pub(super) const OFF_TRAP_FUNC: i32 = offset_of!(NativeExecCtx, trap_func) as i32;
pub(super) const OFF_TRAP_ARG0: i32 = offset_of!(NativeExecCtx, trap_arg0) as i32;
pub(super) const OFF_TRAP_ARG1: i32 = offset_of!(NativeExecCtx, trap_arg1) as i32;

#[repr(u32)]
#[derive(Clone, Copy)]
pub(super) enum SlowOp {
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
    MemoryGrow = 84,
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
        ContainerTrap::OutOfMemory {
            current_bytes,
            requested_bytes,
            func_idx,
            ..
        } => {
            ctx.trap_kind = TRAP_OUT_OF_MEMORY;
            ctx.trap_func = func_idx;
            ctx.trap_arg0 = current_bytes as u64;
            ctx.trap_arg1 = requested_bytes;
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
        0 => crate::wasm::decode::HostFuncId::HeaderGet,
        1 => crate::wasm::decode::HostFuncId::HeaderSet,
        2 => crate::wasm::decode::HostFuncId::HeaderDel,
        3 => crate::wasm::decode::HostFuncId::EtpCall,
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
    let bounds = HostMemBounds {
        rodata_end: ctx.rodata_end as u32,
        current_linear_len: ctx.current_linear_len as usize,
        log_buf_off: ctx.log_buf_off as usize,
        ro_tail_end: ctx.ro_tail_end as usize,
    };
    match host.dispatch(host_id, mem, bounds, args) {
        Ok(HostDispatch::Return(Some(rv))) => {
            if host_id == HostFuncId::HeaderGet && rv > 0 {
                // SAFETY: `ctx.arena_ptr` points to the active `ContainerArena` for this call.
                unsafe { &mut *ctx.arena_ptr }.mark_dirty_range(args[2] as usize, rv as usize);
            }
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
                let cur_len = ctx.current_linear_len;
                let ro_end = ctx.rodata_end;
                let src_end = src + (len as u64);
                let src_ok =
                    src_end <= cur_len || (src >= ctx.log_buf_off && src_end <= ctx.ro_tail_end);
                if !src_ok {
                    return Err(ContainerTrap::OutOfBoundsMemory {
                        addr: src,
                        width: len as u32,
                        mem_len: cur_len as u32,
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
                let dst_end = dst + (len as u64);
                let dst_ok =
                    dst_end <= cur_len || (dst >= ctx.log_buf_off && dst_end <= ctx.log_buf_end);
                if !dst_ok {
                    return Err(ContainerTrap::OutOfBoundsMemory {
                        addr: dst,
                        width: len as u32,
                        mem_len: cur_len as u32,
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
                let cur_len = ctx.current_linear_len;
                let ro_end = ctx.rodata_end;
                if dst < ro_end {
                    return Err(ContainerTrap::ReadOnlyMemoryWrite {
                        addr: dst as u32,
                        rodata_end: ro_end as u32,
                        func_idx,
                    });
                }
                let dst_end = dst + (len as u64);
                let dst_ok =
                    dst_end <= cur_len || (dst >= ctx.log_buf_off && dst_end <= ctx.log_buf_end);
                if !dst_ok {
                    return Err(ContainerTrap::OutOfBoundsMemory {
                        addr: dst,
                        width: len as u32,
                        mem_len: cur_len as u32,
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
                let cur_len = ctx.current_linear_len;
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
                let dst_end = dst + (len as u64);
                let dst_ok =
                    dst_end <= cur_len || (dst >= ctx.log_buf_off && dst_end <= ctx.log_buf_end);
                if !dst_ok {
                    return Err(ContainerTrap::OutOfBoundsMemory {
                        addr: dst,
                        width: len as u32,
                        mem_len: cur_len as u32,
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
            84 => {
                let delta = pop(&mut vsp) as u32;
                // SAFETY: `ctx.arena_ptr` uniquely borrows the active `ContainerArena` for this call.
                let arena = unsafe { &mut *ctx.arena_ptr };
                let old_pages = arena.grow_memory_pages(delta, func_idx)?;
                ctx.current_linear_len = arena.current_linear_len as u64;
                push(&mut vsp, old_pages as u64);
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
    pub(super) code_ptr: *mut u8,
    pub(super) code_len: usize,
    pub(super) entry_trampoline_off: usize,
    pub(super) fiber_entry_trampoline_off: usize,
    pub(super) fiber_resume_trampoline_off: usize,
    pub(super) func_offsets: Box<[usize]>,
    pub(super) table_ptrs: Box<[usize]>,
    pub(super) table_canon_types: Box<[u32]>,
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
        let current_linear_len = arena.current_linear_len as u64;
        let max_linear_len = arena.max_linear_len as u64;
        let log_buf_off = arena.log_buf_off as u64;
        let log_buf_end = arena.log_buf_end as u64;
        let ro_tail_end = arena.ro_tail_end as u64;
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
            host_call_rsp: 0,
            guest_rsp: 0,
            mem_base,
            mem_len,
            current_linear_len,
            max_linear_len,
            log_buf_off,
            log_buf_end,
            ro_tail_end,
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
        let current_linear_len = arena.current_linear_len as u64;
        let max_linear_len = arena.max_linear_len as u64;
        let log_buf_off = arena.log_buf_off as u64;
        let log_buf_end = arena.log_buf_end as u64;
        let ro_tail_end = arena.ro_tail_end as u64;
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
                host_call_rsp: 0,
                guest_rsp,
                mem_base,
                mem_len,
                current_linear_len,
                max_linear_len,
                log_buf_off,
                log_buf_end,
                ro_tail_end,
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
        state.ctx.current_linear_len = arena.current_linear_len as u64;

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
            mem_len: ctx.current_linear_len as u32,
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
        TRAP_OUT_OF_MEMORY => ContainerTrap::OutOfMemory {
            current_bytes: ctx.trap_arg0 as u32,
            requested_bytes: ctx.trap_arg1,
            limit_bytes: ctx.max_linear_len as u32,
            func_idx: ctx.trap_func,
        },
        _ => ContainerTrap::HostTrap {
            code: ctx.trap_arg0 as i32,
        },
    }
}
