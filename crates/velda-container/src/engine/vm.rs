use crate::abi::host::{ContainerHostCtx, HostDispatch, HostMemBounds};
use crate::error::ContainerTrap;
use crate::limits::MAX_CALL_DEPTH;
use crate::runtime::arena::ContainerArena;
use crate::wasm::decode::HostFuncId;
use crate::wasm::validate::{BranchTarget, Op, ValidatedModule};

#[derive(Clone, Copy, Default)]
struct VmFrame {
    func_idx: u32,
    local_idx: u32,
    pc: u32,
    base: usize,
}

pub enum VmSliceResult {
    Done(Option<u64>),
    Yielded,
    PendingEtp,
}

pub(crate) struct VmSliceState {
    frames: [VmFrame; MAX_CALL_DEPTH as usize],
    depth: usize,
    cur_func_idx: u32,
    cur_local_idx: u32,
    base: usize,
    sp: usize,
    pc: usize,
    fuel: u64,
    total_fuel_rem: u64,
    slice_fuel: u64,
}

impl VmSliceState {
    #[inline]
    pub fn remaining_fuel(&self) -> u64 {
        self.fuel.saturating_add(self.total_fuel_rem)
    }

    #[inline]
    pub fn push_etp_return(&mut self, arena: &mut ContainerArena, rv: i32) {
        arena.value_stack_mut()[self.sp] = (rv as u32) as u64;
        self.sp += 1;
    }
}

#[inline(always)]
fn check_load(
    current_linear_len: usize,
    log_buf_off: usize,
    ro_tail_end: usize,
    base: u32,
    offset: u32,
    width: usize,
    func_idx: u32,
) -> Result<usize, ContainerTrap> {
    let addr = (base as u64) + (offset as u64);
    let end = addr + (width as u64);
    if end <= current_linear_len as u64 || (addr >= log_buf_off as u64 && end <= ro_tail_end as u64)
    {
        return Ok(addr as usize);
    }
    Err(ContainerTrap::OutOfBoundsMemory {
        addr,
        width: width as u32,
        mem_len: current_linear_len as u32,
        func_idx,
    })
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn check_store(
    current_linear_len: usize,
    log_buf_off: usize,
    log_buf_end: usize,
    rodata_end: u32,
    base: u32,
    offset: u32,
    width: usize,
    func_idx: u32,
) -> Result<usize, ContainerTrap> {
    let addr = (base as u64) + (offset as u64);
    if addr < rodata_end as u64 {
        return Err(ContainerTrap::ReadOnlyMemoryWrite {
            addr: addr as u32,
            rodata_end,
            func_idx,
        });
    }
    let end = addr + (width as u64);
    if end <= current_linear_len as u64 || (addr >= log_buf_off as u64 && end <= log_buf_end as u64)
    {
        return Ok(addr as usize);
    }
    Err(ContainerTrap::OutOfBoundsMemory {
        addr,
        width: width as u32,
        mem_len: current_linear_len as u32,
        func_idx,
    })
}

#[inline(always)]
pub(crate) fn wasm_f32_min(a: f32, b: f32) -> f32 {
    if a.is_nan() || b.is_nan() {
        f32::NAN
    } else if a == 0.0 && b == 0.0 {
        if a.is_sign_negative() || b.is_sign_negative() {
            -0.0
        } else {
            0.0
        }
    } else if a < b {
        a
    } else {
        b
    }
}

#[inline(always)]
pub(crate) fn wasm_f32_max(a: f32, b: f32) -> f32 {
    if a.is_nan() || b.is_nan() {
        f32::NAN
    } else if a == 0.0 && b == 0.0 {
        if a.is_sign_positive() || b.is_sign_positive() {
            0.0
        } else {
            -0.0
        }
    } else if a > b {
        a
    } else {
        b
    }
}

#[inline(always)]
pub(crate) fn wasm_f64_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == 0.0 && b == 0.0 {
        if a.is_sign_negative() || b.is_sign_negative() {
            -0.0
        } else {
            0.0
        }
    } else if a < b {
        a
    } else {
        b
    }
}

#[inline(always)]
pub(crate) fn wasm_f64_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == 0.0 && b == 0.0 {
        if a.is_sign_positive() || b.is_sign_positive() {
            0.0
        } else {
            -0.0
        }
    } else if a > b {
        a
    } else {
        b
    }
}

#[inline(always)]
pub(crate) fn wasm_i32_trunc_f32_s(x: f32, func_idx: u32) -> Result<i32, ContainerTrap> {
    if x.is_nan() {
        return Err(ContainerTrap::InvalidConversionToInteger { func_idx });
    }
    let t = x.trunc();
    if t < -2147483648.0 || t >= 2147483648.0 {
        return Err(ContainerTrap::IntegerOverflow { func_idx });
    }
    Ok(t as i32)
}

#[inline(always)]
pub(crate) fn wasm_i32_trunc_f32_u(x: f32, func_idx: u32) -> Result<u32, ContainerTrap> {
    if x.is_nan() {
        return Err(ContainerTrap::InvalidConversionToInteger { func_idx });
    }
    let t = x.trunc();
    if t < 0.0 || t >= 4294967296.0 {
        return Err(ContainerTrap::IntegerOverflow { func_idx });
    }
    Ok(t as u32)
}

#[inline(always)]
pub(crate) fn wasm_i32_trunc_f64_s(x: f64, func_idx: u32) -> Result<i32, ContainerTrap> {
    if x.is_nan() {
        return Err(ContainerTrap::InvalidConversionToInteger { func_idx });
    }
    let t = x.trunc();
    if t < -2147483648.0 || t >= 2147483648.0 {
        return Err(ContainerTrap::IntegerOverflow { func_idx });
    }
    Ok(t as i32)
}

#[inline(always)]
pub(crate) fn wasm_i32_trunc_f64_u(x: f64, func_idx: u32) -> Result<u32, ContainerTrap> {
    if x.is_nan() {
        return Err(ContainerTrap::InvalidConversionToInteger { func_idx });
    }
    let t = x.trunc();
    if t < 0.0 || t >= 4294967296.0 {
        return Err(ContainerTrap::IntegerOverflow { func_idx });
    }
    Ok(t as u32)
}

#[inline(always)]
pub(crate) fn wasm_i64_trunc_f32_s(x: f32, func_idx: u32) -> Result<i64, ContainerTrap> {
    if x.is_nan() {
        return Err(ContainerTrap::InvalidConversionToInteger { func_idx });
    }
    let t = x.trunc();
    if t < -9223372036854775808.0_f32 || t >= 9223372036854775808.0_f32 {
        return Err(ContainerTrap::IntegerOverflow { func_idx });
    }
    Ok(t as i64)
}

#[inline(always)]
pub(crate) fn wasm_i64_trunc_f32_u(x: f32, func_idx: u32) -> Result<u64, ContainerTrap> {
    if x.is_nan() {
        return Err(ContainerTrap::InvalidConversionToInteger { func_idx });
    }
    let t = x.trunc();
    if t < 0.0 || t >= 18446744073709551616.0_f32 {
        return Err(ContainerTrap::IntegerOverflow { func_idx });
    }
    Ok(t as u64)
}

#[inline(always)]
pub(crate) fn wasm_i64_trunc_f64_s(x: f64, func_idx: u32) -> Result<i64, ContainerTrap> {
    if x.is_nan() {
        return Err(ContainerTrap::InvalidConversionToInteger { func_idx });
    }
    let t = x.trunc();
    if t < -9223372036854775808.0_f64 || t >= 9223372036854775808.0_f64 {
        return Err(ContainerTrap::IntegerOverflow { func_idx });
    }
    Ok(t as i64)
}

#[inline(always)]
pub(crate) fn wasm_i64_trunc_f64_u(x: f64, func_idx: u32) -> Result<u64, ContainerTrap> {
    if x.is_nan() {
        return Err(ContainerTrap::InvalidConversionToInteger { func_idx });
    }
    let t = x.trunc();
    if t < 0.0 || t >= 18446744073709551616.0_f64 {
        return Err(ContainerTrap::IntegerOverflow { func_idx });
    }
    Ok(t as u64)
}

#[inline(always)]
fn apply_branch(stack: &mut [u64], sp: &mut usize, bt: BranchTarget) -> usize {
    let unwind = bt.unwind as usize;
    if unwind > 0 {
        let arity = bt.arity as usize;
        let dst = *sp - unwind - arity;
        let src = *sp - arity;
        for i in 0..arity {
            stack[dst + i] = stack[src + i];
        }
        *sp -= unwind;
    }
    bt.pc as usize
}

pub fn execute_vm(
    module: &ValidatedModule,
    arena: &mut ContainerArena,
    host: &mut ContainerHostCtx,
    entry_func: u32,
    args: &[u64],
    fuel: &mut u64,
) -> Result<Option<u64>, ContainerTrap> {
    let (state, step) = match start_vm_slice(module, arena, host, entry_func, args, *fuel, *fuel) {
        Ok(v) => v,
        Err(trap) => {
            if matches!(trap, ContainerTrap::OutOfFuel { .. }) {
                *fuel = 0;
            }
            return Err(trap);
        }
    };
    *fuel = state.remaining_fuel();
    match step {
        VmSliceResult::Done(rv) => Ok(rv),
        VmSliceResult::Yielded | VmSliceResult::PendingEtp => Err(ContainerTrap::OutOfFuel {
            func_idx: state.cur_func_idx,
            pc: state.pc as u32,
        }),
    }
}

pub(crate) fn start_vm_slice(
    module: &ValidatedModule,
    arena: &mut ContainerArena,
    host: &mut ContainerHostCtx,
    entry_func: u32,
    args: &[u64],
    total_fuel: u64,
    slice_fuel: u64,
) -> Result<(VmSliceState, VmSliceResult), ContainerTrap> {
    let num_imports = module.host_imports.len() as u32;
    let max_slots = arena.value_stack_slots;
    let bounds = HostMemBounds {
        rodata_end: module.rodata_end,
        current_linear_len: arena.current_linear_len,
        log_buf_off: arena.log_buf_off,
        ro_tail_end: arena.ro_tail_end,
    };

    if entry_func < num_imports {
        let hid = module.host_imports[entry_func as usize];
        let mut hargs = [0u32; 5];
        for (i, &a) in args.iter().take(5).enumerate() {
            hargs[i] = a as u32;
        }
        let res = match host.dispatch(hid, arena.linear_mem_mut(), bounds, hargs)? {
            HostDispatch::Return(v) => {
                if hid == HostFuncId::HeaderGet
                    && let Some(n) = v
                    && n > 0
                {
                    arena.mark_dirty_range(hargs[2] as usize, n as usize);
                }
                v
            }
            HostDispatch::PendingEtp(_) => Some(crate::abi::etp::ETP_ERR_DISABLED),
        };
        let st = VmSliceState {
            frames: [VmFrame::default(); MAX_CALL_DEPTH as usize],
            depth: 0,
            cur_func_idx: entry_func,
            cur_local_idx: 0,
            base: 0,
            sp: 0,
            pc: 0,
            fuel: total_fuel,
            total_fuel_rem: 0,
            slice_fuel: slice_fuel.max(1),
        };
        return Ok((st, VmSliceResult::Done(res.map(|v| (v as u32) as u64))));
    }

    let entry_local = entry_func - num_imports;
    let entry_vf = &module.funcs[entry_local as usize];
    let entry_locals = entry_vf.num_locals as usize;
    if entry_locals + entry_vf.max_stack as usize > max_slots {
        return Err(ContainerTrap::StackOverflow {
            func_idx: entry_func,
        });
    }

    {
        let stack = arena.value_stack_mut();
        for (i, &a) in args.iter().enumerate() {
            stack[i] = a;
        }
        stack[args.len()..entry_locals].fill(0);
    }

    let slice = slice_fuel.max(1);
    let initial_grant = total_fuel.min(slice);
    let mut state = VmSliceState {
        frames: [VmFrame::default(); MAX_CALL_DEPTH as usize],
        depth: 1,
        cur_func_idx: entry_func,
        cur_local_idx: entry_local,
        base: 0,
        sp: entry_locals,
        pc: 0,
        fuel: initial_grant,
        total_fuel_rem: total_fuel.saturating_sub(initial_grant),
        slice_fuel: slice,
    };

    let res = run_vm_loop(module, arena, host, &mut state)?;
    Ok((state, res))
}

pub(crate) fn resume_vm_slice(
    module: &ValidatedModule,
    arena: &mut ContainerArena,
    host: &mut ContainerHostCtx,
    state: &mut VmSliceState,
) -> Result<VmSliceResult, ContainerTrap> {
    let grant = state
        .total_fuel_rem
        .min(state.slice_fuel.saturating_sub(state.fuel));
    state.total_fuel_rem -= grant;
    state.fuel = state.fuel.saturating_add(grant);
    run_vm_loop(module, arena, host, state)
}

fn run_vm_loop(
    module: &ValidatedModule,
    arena: &mut ContainerArena,
    host: &mut ContainerHostCtx,
    state: &mut VmSliceState,
) -> Result<VmSliceResult, ContainerTrap> {
    let num_imports = module.host_imports.len() as u32;
    let max_depth = module.limits.max_call_depth.min(MAX_CALL_DEPTH) as usize;
    let max_slots = arena.value_stack_slots;
    let rodata_end = module.rodata_end;
    let linear_len = arena.linear_len;
    let mut current_linear_len = arena.current_linear_len;
    let log_buf_off = arena.log_buf_off;
    let log_buf_end = arena.log_buf_end;
    let ro_tail_end = arena.ro_tail_end;

    let frames = &mut state.frames;
    let mut depth = state.depth;
    let mut cur_func_idx = state.cur_func_idx;
    let mut cur_local_idx = state.cur_local_idx;
    let mut base = state.base;
    let mut sp = state.sp;
    let mut pc = state.pc;
    let mut slice_fuel = state.fuel;
    let total_fuel_rem = state.total_fuel_rem;

    let mut ops = module.funcs[cur_local_idx as usize].ops.as_ref();
    let mut br_tables = module.funcs[cur_local_idx as usize].br_tables.as_ref();

    // SAFETY: `linear_ptr` and `stack_ptr` point to disjoint sub-slices of `arena.region`:
    // `[0..linear_len)` and `[value_stack_off..value_stack_off + max_slots * 8)`.
    let linear_ptr = arena.linear_ptr_mut();
    let stack_ptr = arena.value_stack_mut().as_mut_ptr();

    macro_rules! pop {
        () => {{
            sp -= 1;
            // SAFETY: Validator proved operand stack height stays within `base..max_slots`.
            unsafe { *stack_ptr.add(sp) }
        }};
    }
    macro_rules! push {
        ($v:expr) => {{
            // SAFETY: Frame entry checked `base + locals + max_stack <= max_slots`.
            unsafe {
                *stack_ptr.add(sp) = $v;
            }
            sp += 1;
        }};
    }

    loop {
        let op = ops[pc];
        pc += 1;
        match op {
            Op::Nop => {}
            Op::Unreachable => {
                return Err(ContainerTrap::Unreachable {
                    func_idx: cur_func_idx,
                    pc: (pc - 1) as u32,
                });
            }
            Op::ConsumeFuel(cost) => {
                let c = cost as u64;
                if slice_fuel < c {
                    if total_fuel_rem == 0 {
                        state.fuel = 0;
                        return Err(ContainerTrap::OutOfFuel {
                            func_idx: cur_func_idx,
                            pc: (pc - 1) as u32,
                        });
                    }
                    state.depth = depth;
                    state.cur_func_idx = cur_func_idx;
                    state.cur_local_idx = cur_local_idx;
                    state.base = base;
                    state.sp = sp;
                    state.pc = pc - 1;
                    state.fuel = slice_fuel;
                    return Ok(VmSliceResult::Yielded);
                }
                slice_fuel -= c;
            }
            Op::Br(bt) => {
                // SAFETY: `stack_ptr` spans `max_slots` elements disjoint from `linear_ptr`.
                let stack = unsafe { std::slice::from_raw_parts_mut(stack_ptr, max_slots) };
                pc = apply_branch(stack, &mut sp, bt);
            }
            Op::BrIf(bt) => {
                let cond = pop!() as u32;
                if cond != 0 {
                    // SAFETY: `stack_ptr` spans `max_slots` elements disjoint from `linear_ptr`.
                    let stack = unsafe { std::slice::from_raw_parts_mut(stack_ptr, max_slots) };
                    pc = apply_branch(stack, &mut sp, bt);
                }
            }
            Op::BrTable {
                targets_off,
                targets_len,
                default,
            } => {
                let idx = pop!() as u32;
                let bt = if idx < targets_len {
                    br_tables[(targets_off + idx) as usize]
                } else {
                    default
                };
                // SAFETY: `stack_ptr` spans `max_slots` elements disjoint from `linear_ptr`.
                let stack = unsafe { std::slice::from_raw_parts_mut(stack_ptr, max_slots) };
                pc = apply_branch(stack, &mut sp, bt);
            }
            Op::Return => {
                let fty_idx = module.funcs[cur_local_idx as usize].type_idx as usize;
                let nres = module.types[fty_idx].results.len();
                if depth == 1 {
                    state.fuel = slice_fuel;
                    return Ok(VmSliceResult::Done(if nres == 0 {
                        None
                    } else {
                        Some(unsafe { *stack_ptr.add(sp - 1) })
                    }));
                }
                let res_src = sp - nres;
                for i in 0..nres {
                    // SAFETY: `base + i <= res_src + i < max_slots`.
                    unsafe {
                        *stack_ptr.add(base + i) = *stack_ptr.add(res_src + i);
                    }
                }
                sp = base + nres;
                depth -= 1;
                let caller = frames[depth - 1];
                cur_func_idx = caller.func_idx;
                cur_local_idx = caller.local_idx;
                pc = caller.pc as usize;
                base = caller.base;
                ops = module.funcs[cur_local_idx as usize].ops.as_ref();
                br_tables = module.funcs[cur_local_idx as usize].br_tables.as_ref();
            }
            Op::Call(callee) => {
                if callee < num_imports {
                    let hid = module.host_imports[callee as usize];
                    let tidx = module.import_type_indices[callee as usize] as usize;
                    let nparams = module.types[tidx].params.len();
                    let mut hargs = [0u32; 5];
                    sp -= nparams;
                    for (i, slot) in hargs.iter_mut().take(nparams).enumerate() {
                        // SAFETY: `sp + i < max_slots`.
                        *slot = unsafe { *stack_ptr.add(sp + i) } as u32;
                    }
                    // SAFETY: `linear_ptr` is disjoint from `stack_ptr`.
                    let mem = unsafe { std::slice::from_raw_parts_mut(linear_ptr, linear_len) };
                    let bounds = HostMemBounds {
                        rodata_end,
                        current_linear_len,
                        log_buf_off,
                        ro_tail_end,
                    };
                    match host.dispatch(hid, mem, bounds, hargs)? {
                        HostDispatch::Return(Some(rv)) => {
                            if hid == HostFuncId::HeaderGet && rv > 0 {
                                arena.mark_dirty_range(hargs[2] as usize, rv as usize);
                            }
                            push!((rv as u32) as u64);
                        }
                        HostDispatch::Return(None) => {}
                        HostDispatch::PendingEtp(call) => {
                            host.pending_etp = Some(call);
                            state.depth = depth;
                            state.cur_func_idx = cur_func_idx;
                            state.cur_local_idx = cur_local_idx;
                            state.base = base;
                            state.sp = sp;
                            state.pc = pc;
                            state.fuel = slice_fuel;
                            return Ok(VmSliceResult::PendingEtp);
                        }
                    }
                } else {
                    if depth >= max_depth {
                        return Err(ContainerTrap::CallDepthExceeded {
                            depth: depth as u16,
                            limit: max_depth as u16,
                        });
                    }
                    let c_local = callee - num_imports;
                    let c_vf = &module.funcs[c_local as usize];
                    let nparams = c_vf.num_params as usize;
                    let nlocals = c_vf.num_locals as usize;
                    let new_base = sp - nparams;
                    if new_base + nlocals + c_vf.max_stack as usize > max_slots {
                        return Err(ContainerTrap::StackOverflow { func_idx: callee });
                    }
                    for i in nparams..nlocals {
                        // SAFETY: Checked `new_base + nlocals <= max_slots`.
                        unsafe {
                            *stack_ptr.add(new_base + i) = 0;
                        }
                    }
                    frames[depth - 1] = VmFrame {
                        func_idx: cur_func_idx,
                        local_idx: cur_local_idx,
                        pc: pc as u32,
                        base,
                    };
                    depth += 1;
                    cur_func_idx = callee;
                    cur_local_idx = c_local;
                    base = new_base;
                    sp = new_base + nlocals;
                    pc = 0;
                    ops = c_vf.ops.as_ref();
                    br_tables = c_vf.br_tables.as_ref();
                }
            }
            Op::CallIndirect { type_idx } => {
                let elem_idx = pop!() as u32;
                let Some(Some(callee)) = module.table.get(elem_idx as usize).copied() else {
                    return Err(ContainerTrap::IndirectCallUndefined {
                        elem_idx,
                        func_idx: cur_func_idx,
                    });
                };
                let actual_tidx = module.func_type_index(callee).unwrap();
                if module.types[actual_tidx as usize] != module.types[type_idx as usize] {
                    return Err(ContainerTrap::IndirectCallTypeMismatch {
                        func_idx: cur_func_idx,
                    });
                }
                if callee < num_imports {
                    let hid = module.host_imports[callee as usize];
                    let nparams = module.types[actual_tidx as usize].params.len();
                    let mut hargs = [0u32; 5];
                    sp -= nparams;
                    for (i, slot) in hargs.iter_mut().take(nparams).enumerate() {
                        *slot = unsafe { *stack_ptr.add(sp + i) } as u32;
                    }
                    let mem = unsafe { std::slice::from_raw_parts_mut(linear_ptr, linear_len) };
                    let bounds = HostMemBounds {
                        rodata_end,
                        current_linear_len,
                        log_buf_off,
                        ro_tail_end,
                    };
                    match host.dispatch(hid, mem, bounds, hargs)? {
                        HostDispatch::Return(Some(rv)) => {
                            if hid == HostFuncId::HeaderGet && rv > 0 {
                                arena.mark_dirty_range(hargs[2] as usize, rv as usize);
                            }
                            push!((rv as u32) as u64);
                        }
                        HostDispatch::Return(None) => {}
                        HostDispatch::PendingEtp(call) => {
                            host.pending_etp = Some(call);
                            state.depth = depth;
                            state.cur_func_idx = cur_func_idx;
                            state.cur_local_idx = cur_local_idx;
                            state.base = base;
                            state.sp = sp;
                            state.pc = pc;
                            state.fuel = slice_fuel;
                            return Ok(VmSliceResult::PendingEtp);
                        }
                    }
                } else {
                    if depth >= max_depth {
                        return Err(ContainerTrap::CallDepthExceeded {
                            depth: depth as u16,
                            limit: max_depth as u16,
                        });
                    }
                    let c_local = callee - num_imports;
                    let c_vf = &module.funcs[c_local as usize];
                    let nparams = c_vf.num_params as usize;
                    let nlocals = c_vf.num_locals as usize;
                    let new_base = sp - nparams;
                    if new_base + nlocals + c_vf.max_stack as usize > max_slots {
                        return Err(ContainerTrap::StackOverflow { func_idx: callee });
                    }
                    for i in nparams..nlocals {
                        unsafe {
                            *stack_ptr.add(new_base + i) = 0;
                        }
                    }
                    frames[depth - 1] = VmFrame {
                        func_idx: cur_func_idx,
                        local_idx: cur_local_idx,
                        pc: pc as u32,
                        base,
                    };
                    depth += 1;
                    cur_func_idx = callee;
                    cur_local_idx = c_local;
                    base = new_base;
                    sp = new_base + nlocals;
                    pc = 0;
                    ops = c_vf.ops.as_ref();
                    br_tables = c_vf.br_tables.as_ref();
                }
            }
            Op::Drop => {
                sp -= 1;
            }
            Op::Select => {
                let c = pop!() as u32;
                let v2 = pop!();
                let v1 = pop!();
                push!(if c != 0 { v1 } else { v2 });
            }
            Op::LocalGet(i) => {
                // SAFETY: Validator proved `i < num_locals`.
                let v = unsafe { *stack_ptr.add(base + i as usize) };
                push!(v);
            }
            Op::LocalSet(i) => {
                let v = pop!();
                // SAFETY: Validator proved `i < num_locals`.
                unsafe {
                    *stack_ptr.add(base + i as usize) = v;
                }
            }
            Op::LocalTee(i) => {
                // SAFETY: Top of stack is live and `i < num_locals`.
                unsafe {
                    let v = *stack_ptr.add(sp - 1);
                    *stack_ptr.add(base + i as usize) = v;
                }
            }
            Op::GlobalGet(i) => push!(arena.globals[i as usize]),
            Op::GlobalSet(i) => arena.globals[i as usize] = pop!(),

            Op::I32Load(off) => {
                let base_addr = pop!() as u32;
                let a = check_load(
                    current_linear_len,
                    log_buf_off,
                    ro_tail_end,
                    base_addr,
                    off,
                    4,
                    cur_func_idx,
                )?;
                let mem = unsafe { std::slice::from_raw_parts(linear_ptr, linear_len) };
                let v = u32::from_le_bytes(mem[a..a + 4].try_into().unwrap());
                push!(v as u64);
            }
            Op::I64Load(off) => {
                let base_addr = pop!() as u32;
                let a = check_load(
                    current_linear_len,
                    log_buf_off,
                    ro_tail_end,
                    base_addr,
                    off,
                    8,
                    cur_func_idx,
                )?;
                let mem = unsafe { std::slice::from_raw_parts(linear_ptr, linear_len) };
                let v = u64::from_le_bytes(mem[a..a + 8].try_into().unwrap());
                push!(v);
            }
            Op::F32Load(off) => {
                let base_addr = pop!() as u32;
                let a = check_load(
                    current_linear_len,
                    log_buf_off,
                    ro_tail_end,
                    base_addr,
                    off,
                    4,
                    cur_func_idx,
                )?;
                let mem = unsafe { std::slice::from_raw_parts(linear_ptr, linear_len) };
                let v = u32::from_le_bytes(mem[a..a + 4].try_into().unwrap());
                push!(v as u64);
            }
            Op::F64Load(off) => {
                let base_addr = pop!() as u32;
                let a = check_load(
                    current_linear_len,
                    log_buf_off,
                    ro_tail_end,
                    base_addr,
                    off,
                    8,
                    cur_func_idx,
                )?;
                let mem = unsafe { std::slice::from_raw_parts(linear_ptr, linear_len) };
                let v = u64::from_le_bytes(mem[a..a + 8].try_into().unwrap());
                push!(v);
            }
            Op::I32Load8S(off) => {
                let base_addr = pop!() as u32;
                let a = check_load(
                    current_linear_len,
                    log_buf_off,
                    ro_tail_end,
                    base_addr,
                    off,
                    1,
                    cur_func_idx,
                )?;
                let mem = unsafe { std::slice::from_raw_parts(linear_ptr, linear_len) };
                push!(((mem[a] as i8) as i32 as u32) as u64);
            }
            Op::I32Load8U(off) => {
                let base_addr = pop!() as u32;
                let a = check_load(
                    current_linear_len,
                    log_buf_off,
                    ro_tail_end,
                    base_addr,
                    off,
                    1,
                    cur_func_idx,
                )?;
                let mem = unsafe { std::slice::from_raw_parts(linear_ptr, linear_len) };
                push!(mem[a] as u64);
            }
            Op::I32Load16S(off) => {
                let base_addr = pop!() as u32;
                let a = check_load(
                    current_linear_len,
                    log_buf_off,
                    ro_tail_end,
                    base_addr,
                    off,
                    2,
                    cur_func_idx,
                )?;
                let mem = unsafe { std::slice::from_raw_parts(linear_ptr, linear_len) };
                let v = i16::from_le_bytes([mem[a], mem[a + 1]]) as i32;
                push!((v as u32) as u64);
            }
            Op::I32Load16U(off) => {
                let base_addr = pop!() as u32;
                let a = check_load(
                    current_linear_len,
                    log_buf_off,
                    ro_tail_end,
                    base_addr,
                    off,
                    2,
                    cur_func_idx,
                )?;
                let mem = unsafe { std::slice::from_raw_parts(linear_ptr, linear_len) };
                push!(u16::from_le_bytes([mem[a], mem[a + 1]]) as u64);
            }
            Op::I64Load8S(off) => {
                let base_addr = pop!() as u32;
                let a = check_load(
                    current_linear_len,
                    log_buf_off,
                    ro_tail_end,
                    base_addr,
                    off,
                    1,
                    cur_func_idx,
                )?;
                let mem = unsafe { std::slice::from_raw_parts(linear_ptr, linear_len) };
                push!(((mem[a] as i8) as i64) as u64);
            }
            Op::I64Load8U(off) => {
                let base_addr = pop!() as u32;
                let a = check_load(
                    current_linear_len,
                    log_buf_off,
                    ro_tail_end,
                    base_addr,
                    off,
                    1,
                    cur_func_idx,
                )?;
                let mem = unsafe { std::slice::from_raw_parts(linear_ptr, linear_len) };
                push!(mem[a] as u64);
            }
            Op::I64Load16S(off) => {
                let base_addr = pop!() as u32;
                let a = check_load(
                    current_linear_len,
                    log_buf_off,
                    ro_tail_end,
                    base_addr,
                    off,
                    2,
                    cur_func_idx,
                )?;
                let mem = unsafe { std::slice::from_raw_parts(linear_ptr, linear_len) };
                push!((i16::from_le_bytes([mem[a], mem[a + 1]]) as i64) as u64);
            }
            Op::I64Load16U(off) => {
                let base_addr = pop!() as u32;
                let a = check_load(
                    current_linear_len,
                    log_buf_off,
                    ro_tail_end,
                    base_addr,
                    off,
                    2,
                    cur_func_idx,
                )?;
                let mem = unsafe { std::slice::from_raw_parts(linear_ptr, linear_len) };
                push!(u16::from_le_bytes([mem[a], mem[a + 1]]) as u64);
            }
            Op::I64Load32S(off) => {
                let base_addr = pop!() as u32;
                let a = check_load(
                    current_linear_len,
                    log_buf_off,
                    ro_tail_end,
                    base_addr,
                    off,
                    4,
                    cur_func_idx,
                )?;
                let mem = unsafe { std::slice::from_raw_parts(linear_ptr, linear_len) };
                let v = i32::from_le_bytes(mem[a..a + 4].try_into().unwrap()) as i64;
                push!(v as u64);
            }
            Op::I64Load32U(off) => {
                let base_addr = pop!() as u32;
                let a = check_load(
                    current_linear_len,
                    log_buf_off,
                    ro_tail_end,
                    base_addr,
                    off,
                    4,
                    cur_func_idx,
                )?;
                let mem = unsafe { std::slice::from_raw_parts(linear_ptr, linear_len) };
                push!(u32::from_le_bytes(mem[a..a + 4].try_into().unwrap()) as u64);
            }

            Op::I32Store(off) | Op::F32Store(off) => {
                let val = pop!() as u32;
                let base_addr = pop!() as u32;
                let a = check_store(
                    current_linear_len,
                    log_buf_off,
                    log_buf_end,
                    rodata_end,
                    base_addr,
                    off,
                    4,
                    cur_func_idx,
                )?;
                let mem = unsafe { std::slice::from_raw_parts_mut(linear_ptr, log_buf_end) };
                mem[a..a + 4].copy_from_slice(&val.to_le_bytes());
                arena.mark_dirty_range(a, 4);
            }
            Op::I64Store(off) | Op::F64Store(off) => {
                let val = pop!();
                let base_addr = pop!() as u32;
                let a = check_store(
                    current_linear_len,
                    log_buf_off,
                    log_buf_end,
                    rodata_end,
                    base_addr,
                    off,
                    8,
                    cur_func_idx,
                )?;
                let mem = unsafe { std::slice::from_raw_parts_mut(linear_ptr, log_buf_end) };
                mem[a..a + 8].copy_from_slice(&val.to_le_bytes());
                arena.mark_dirty_range(a, 8);
            }
            Op::I32Store8(off) | Op::I64Store8(off) => {
                let val = pop!() as u8;
                let base_addr = pop!() as u32;
                let a = check_store(
                    current_linear_len,
                    log_buf_off,
                    log_buf_end,
                    rodata_end,
                    base_addr,
                    off,
                    1,
                    cur_func_idx,
                )?;
                let mem = unsafe { std::slice::from_raw_parts_mut(linear_ptr, log_buf_end) };
                mem[a] = val;
                arena.mark_dirty_range(a, 1);
            }
            Op::I32Store16(off) | Op::I64Store16(off) => {
                let val = pop!() as u16;
                let base_addr = pop!() as u32;
                let a = check_store(
                    current_linear_len,
                    log_buf_off,
                    log_buf_end,
                    rodata_end,
                    base_addr,
                    off,
                    2,
                    cur_func_idx,
                )?;
                let mem = unsafe { std::slice::from_raw_parts_mut(linear_ptr, log_buf_end) };
                mem[a..a + 2].copy_from_slice(&val.to_le_bytes());
                arena.mark_dirty_range(a, 2);
            }
            Op::I64Store32(off) => {
                let val = pop!() as u32;
                let base_addr = pop!() as u32;
                let a = check_store(
                    current_linear_len,
                    log_buf_off,
                    log_buf_end,
                    rodata_end,
                    base_addr,
                    off,
                    4,
                    cur_func_idx,
                )?;
                let mem = unsafe { std::slice::from_raw_parts_mut(linear_ptr, log_buf_end) };
                mem[a..a + 4].copy_from_slice(&val.to_le_bytes());
                arena.mark_dirty_range(a, 4);
            }

            Op::MemorySize => push!(arena.current_memory_pages as u64),
            Op::MemoryGrow => {
                let delta = pop!() as u32;
                let old_pages = arena.grow_memory_pages(delta, cur_func_idx)?;
                current_linear_len = arena.current_linear_len;
                push!(old_pages as u64);
            }
            Op::MemoryCopy => {
                let len = pop!() as u32 as usize;
                let src = pop!() as u32;
                let dst = pop!() as u32;
                let s = check_load(
                    current_linear_len,
                    log_buf_off,
                    ro_tail_end,
                    src,
                    0,
                    len,
                    cur_func_idx,
                )?;
                let d = check_store(
                    current_linear_len,
                    log_buf_off,
                    log_buf_end,
                    rodata_end,
                    dst,
                    0,
                    len,
                    cur_func_idx,
                )?;
                if len > 0 {
                    let mem = unsafe { std::slice::from_raw_parts_mut(linear_ptr, linear_len) };
                    mem.copy_within(s..s + len, d);
                    arena.mark_dirty_range(d, len);
                }
            }
            Op::MemoryFill => {
                let len = pop!() as u32 as usize;
                let val = pop!() as u8;
                let dst = pop!() as u32;
                let d = check_store(
                    current_linear_len,
                    log_buf_off,
                    log_buf_end,
                    rodata_end,
                    dst,
                    0,
                    len,
                    cur_func_idx,
                )?;
                if len > 0 {
                    let mem = unsafe { std::slice::from_raw_parts_mut(linear_ptr, log_buf_end) };
                    mem[d..d + len].fill(val);
                    arena.mark_dirty_range(d, len);
                }
            }
            Op::MemoryInit(seg_idx) => {
                let len = pop!() as u32 as usize;
                let src = pop!() as u32 as usize;
                let dst = pop!() as u32;
                let seg_bytes: &[u8] = arena
                    .passive_data
                    .get(seg_idx as usize)
                    .and_then(|s| s.as_deref())
                    .unwrap_or(&[]);
                let src_end = src
                    .checked_add(len)
                    .ok_or(ContainerTrap::OutOfBoundsMemory {
                        addr: src as u64,
                        width: len as u32,
                        mem_len: seg_bytes.len() as u32,
                        func_idx: cur_func_idx,
                    })?;
                if src_end > seg_bytes.len() {
                    return Err(ContainerTrap::OutOfBoundsMemory {
                        addr: src as u64,
                        width: len as u32,
                        mem_len: seg_bytes.len() as u32,
                        func_idx: cur_func_idx,
                    });
                }
                let d = check_store(
                    current_linear_len,
                    log_buf_off,
                    log_buf_end,
                    rodata_end,
                    dst,
                    0,
                    len,
                    cur_func_idx,
                )?;
                if len > 0 {
                    let mem = unsafe { std::slice::from_raw_parts_mut(linear_ptr, log_buf_end) };
                    mem[d..d + len].copy_from_slice(&seg_bytes[src..src_end]);
                    arena.mark_dirty_range(d, len);
                }
            }
            Op::DataDrop(seg_idx) => {
                if let Some(slot) = arena.passive_data.get_mut(seg_idx as usize) {
                    *slot = None;
                }
            }

            Op::I32Const(c) => push!((c as u32) as u64),
            Op::I64Const(c) => push!(c as u64),
            Op::F32Const(bits) => push!(bits as u64),
            Op::F64Const(bits) => push!(bits),

            Op::I32Eqz => {
                let a = pop!() as u32;
                push!(u64::from(a == 0));
            }
            Op::I32Eq => {
                let b = pop!() as u32;
                let a = pop!() as u32;
                push!(u64::from(a == b));
            }
            Op::I32Ne => {
                let b = pop!() as u32;
                let a = pop!() as u32;
                push!(u64::from(a != b));
            }
            Op::I32LtS => {
                let b = pop!() as i32;
                let a = pop!() as i32;
                push!(u64::from(a < b));
            }
            Op::I32LtU => {
                let b = pop!() as u32;
                let a = pop!() as u32;
                push!(u64::from(a < b));
            }
            Op::I32GtS => {
                let b = pop!() as i32;
                let a = pop!() as i32;
                push!(u64::from(a > b));
            }
            Op::I32GtU => {
                let b = pop!() as u32;
                let a = pop!() as u32;
                push!(u64::from(a > b));
            }
            Op::I32LeS => {
                let b = pop!() as i32;
                let a = pop!() as i32;
                push!(u64::from(a <= b));
            }
            Op::I32LeU => {
                let b = pop!() as u32;
                let a = pop!() as u32;
                push!(u64::from(a <= b));
            }
            Op::I32GeS => {
                let b = pop!() as i32;
                let a = pop!() as i32;
                push!(u64::from(a >= b));
            }
            Op::I32GeU => {
                let b = pop!() as u32;
                let a = pop!() as u32;
                push!(u64::from(a >= b));
            }

            Op::I64Eqz => {
                let a = pop!();
                push!(u64::from(a == 0));
            }
            Op::I64Eq => {
                let b = pop!();
                let a = pop!();
                push!(u64::from(a == b));
            }
            Op::I64Ne => {
                let b = pop!();
                let a = pop!();
                push!(u64::from(a != b));
            }
            Op::I64LtS => {
                let b = pop!() as i64;
                let a = pop!() as i64;
                push!(u64::from(a < b));
            }
            Op::I64LtU => {
                let b = pop!();
                let a = pop!();
                push!(u64::from(a < b));
            }
            Op::I64GtS => {
                let b = pop!() as i64;
                let a = pop!() as i64;
                push!(u64::from(a > b));
            }
            Op::I64GtU => {
                let b = pop!();
                let a = pop!();
                push!(u64::from(a > b));
            }
            Op::I64LeS => {
                let b = pop!() as i64;
                let a = pop!() as i64;
                push!(u64::from(a <= b));
            }
            Op::I64LeU => {
                let b = pop!();
                let a = pop!();
                push!(u64::from(a <= b));
            }
            Op::I64GeS => {
                let b = pop!() as i64;
                let a = pop!() as i64;
                push!(u64::from(a >= b));
            }
            Op::I64GeU => {
                let b = pop!();
                let a = pop!();
                push!(u64::from(a >= b));
            }

            Op::F32Eq => {
                let b = f32::from_bits(pop!() as u32);
                let a = f32::from_bits(pop!() as u32);
                push!(u64::from(a == b));
            }
            Op::F32Ne => {
                let b = f32::from_bits(pop!() as u32);
                let a = f32::from_bits(pop!() as u32);
                push!(u64::from(a != b));
            }
            Op::F32Lt => {
                let b = f32::from_bits(pop!() as u32);
                let a = f32::from_bits(pop!() as u32);
                push!(u64::from(a < b));
            }
            Op::F32Gt => {
                let b = f32::from_bits(pop!() as u32);
                let a = f32::from_bits(pop!() as u32);
                push!(u64::from(a > b));
            }
            Op::F32Le => {
                let b = f32::from_bits(pop!() as u32);
                let a = f32::from_bits(pop!() as u32);
                push!(u64::from(a <= b));
            }
            Op::F32Ge => {
                let b = f32::from_bits(pop!() as u32);
                let a = f32::from_bits(pop!() as u32);
                push!(u64::from(a >= b));
            }

            Op::F64Eq => {
                let b = f64::from_bits(pop!());
                let a = f64::from_bits(pop!());
                push!(u64::from(a == b));
            }
            Op::F64Ne => {
                let b = f64::from_bits(pop!());
                let a = f64::from_bits(pop!());
                push!(u64::from(a != b));
            }
            Op::F64Lt => {
                let b = f64::from_bits(pop!());
                let a = f64::from_bits(pop!());
                push!(u64::from(a < b));
            }
            Op::F64Gt => {
                let b = f64::from_bits(pop!());
                let a = f64::from_bits(pop!());
                push!(u64::from(a > b));
            }
            Op::F64Le => {
                let b = f64::from_bits(pop!());
                let a = f64::from_bits(pop!());
                push!(u64::from(a <= b));
            }
            Op::F64Ge => {
                let b = f64::from_bits(pop!());
                let a = f64::from_bits(pop!());
                push!(u64::from(a >= b));
            }

            Op::I32Clz => {
                let a = pop!() as u32;
                push!(a.leading_zeros() as u64);
            }
            Op::I32Ctz => {
                let a = pop!() as u32;
                push!(a.trailing_zeros() as u64);
            }
            Op::I32Popcnt => {
                let a = pop!() as u32;
                push!(a.count_ones() as u64);
            }
            Op::I32Add => {
                let b = pop!() as u32;
                let a = pop!() as u32;
                push!(a.wrapping_add(b) as u64);
            }
            Op::I32Sub => {
                let b = pop!() as u32;
                let a = pop!() as u32;
                push!(a.wrapping_sub(b) as u64);
            }
            Op::I32Mul => {
                let b = pop!() as u32;
                let a = pop!() as u32;
                push!(a.wrapping_mul(b) as u64);
            }
            Op::I32DivS => {
                let b = pop!() as i32;
                let a = pop!() as i32;
                if b == 0 {
                    return Err(ContainerTrap::IntegerDivideByZero {
                        func_idx: cur_func_idx,
                    });
                }
                if a == i32::MIN && b == -1 {
                    return Err(ContainerTrap::IntegerOverflow {
                        func_idx: cur_func_idx,
                    });
                }
                push!((a.wrapping_div(b) as u32) as u64);
            }
            Op::I32DivU => {
                let b = pop!() as u32;
                let a = pop!() as u32;
                if b == 0 {
                    return Err(ContainerTrap::IntegerDivideByZero {
                        func_idx: cur_func_idx,
                    });
                }
                push!((a / b) as u64);
            }
            Op::I32RemS => {
                let b = pop!() as i32;
                let a = pop!() as i32;
                if b == 0 {
                    return Err(ContainerTrap::IntegerDivideByZero {
                        func_idx: cur_func_idx,
                    });
                }
                let r = if a == i32::MIN && b == -1 {
                    0
                } else {
                    a.wrapping_rem(b)
                };
                push!((r as u32) as u64);
            }
            Op::I32RemU => {
                let b = pop!() as u32;
                let a = pop!() as u32;
                if b == 0 {
                    return Err(ContainerTrap::IntegerDivideByZero {
                        func_idx: cur_func_idx,
                    });
                }
                push!((a % b) as u64);
            }
            Op::I32And => {
                let b = pop!() as u32;
                let a = pop!() as u32;
                push!((a & b) as u64);
            }
            Op::I32Or => {
                let b = pop!() as u32;
                let a = pop!() as u32;
                push!((a | b) as u64);
            }
            Op::I32Xor => {
                let b = pop!() as u32;
                let a = pop!() as u32;
                push!((a ^ b) as u64);
            }
            Op::I32Shl => {
                let b = pop!() as u32;
                let a = pop!() as u32;
                push!(a.wrapping_shl(b) as u64);
            }
            Op::I32ShrS => {
                let b = pop!() as u32;
                let a = pop!() as i32;
                push!((a.wrapping_shr(b) as u32) as u64);
            }
            Op::I32ShrU => {
                let b = pop!() as u32;
                let a = pop!() as u32;
                push!(a.wrapping_shr(b) as u64);
            }
            Op::I32Rotl => {
                let b = pop!() as u32;
                let a = pop!() as u32;
                push!(a.rotate_left(b & 31) as u64);
            }
            Op::I32Rotr => {
                let b = pop!() as u32;
                let a = pop!() as u32;
                push!(a.rotate_right(b & 31) as u64);
            }

            Op::I64Clz => {
                let a = pop!();
                push!(a.leading_zeros() as u64);
            }
            Op::I64Ctz => {
                let a = pop!();
                push!(a.trailing_zeros() as u64);
            }
            Op::I64Popcnt => {
                let a = pop!();
                push!(a.count_ones() as u64);
            }
            Op::I64Add => {
                let b = pop!();
                let a = pop!();
                push!(a.wrapping_add(b));
            }
            Op::I64Sub => {
                let b = pop!();
                let a = pop!();
                push!(a.wrapping_sub(b));
            }
            Op::I64Mul => {
                let b = pop!();
                let a = pop!();
                push!(a.wrapping_mul(b));
            }
            Op::I64DivS => {
                let b = pop!() as i64;
                let a = pop!() as i64;
                if b == 0 {
                    return Err(ContainerTrap::IntegerDivideByZero {
                        func_idx: cur_func_idx,
                    });
                }
                if a == i64::MIN && b == -1 {
                    return Err(ContainerTrap::IntegerOverflow {
                        func_idx: cur_func_idx,
                    });
                }
                push!(a.wrapping_div(b) as u64);
            }
            Op::I64DivU => {
                let b = pop!();
                let a = pop!();
                if b == 0 {
                    return Err(ContainerTrap::IntegerDivideByZero {
                        func_idx: cur_func_idx,
                    });
                }
                push!(a / b);
            }
            Op::I64RemS => {
                let b = pop!() as i64;
                let a = pop!() as i64;
                if b == 0 {
                    return Err(ContainerTrap::IntegerDivideByZero {
                        func_idx: cur_func_idx,
                    });
                }
                let r = if a == i64::MIN && b == -1 {
                    0
                } else {
                    a.wrapping_rem(b)
                };
                push!(r as u64);
            }
            Op::I64RemU => {
                let b = pop!();
                let a = pop!();
                if b == 0 {
                    return Err(ContainerTrap::IntegerDivideByZero {
                        func_idx: cur_func_idx,
                    });
                }
                push!(a % b);
            }
            Op::I64And => {
                let b = pop!();
                let a = pop!();
                push!(a & b);
            }
            Op::I64Or => {
                let b = pop!();
                let a = pop!();
                push!(a | b);
            }
            Op::I64Xor => {
                let b = pop!();
                let a = pop!();
                push!(a ^ b);
            }
            Op::I64Shl => {
                let b = pop!() as u32;
                let a = pop!();
                push!(a.wrapping_shl(b));
            }
            Op::I64ShrS => {
                let b = pop!() as u32;
                let a = pop!() as i64;
                push!(a.wrapping_shr(b) as u64);
            }
            Op::I64ShrU => {
                let b = pop!() as u32;
                let a = pop!();
                push!(a.wrapping_shr(b));
            }
            Op::I64Rotl => {
                let b = pop!() as u32;
                let a = pop!();
                push!(a.rotate_left(b & 63));
            }
            Op::I64Rotr => {
                let b = pop!() as u32;
                let a = pop!();
                push!(a.rotate_right(b & 63));
            }

            Op::F32Abs => {
                let a = pop!() as u32;
                push!((a & 0x7FFF_FFFF) as u64);
            }
            Op::F32Neg => {
                let a = pop!() as u32;
                push!((a ^ 0x8000_0000) as u64);
            }
            Op::F32Ceil => {
                let a = f32::from_bits(pop!() as u32);
                push!(a.ceil().to_bits() as u64);
            }
            Op::F32Floor => {
                let a = f32::from_bits(pop!() as u32);
                push!(a.floor().to_bits() as u64);
            }
            Op::F32Trunc => {
                let a = f32::from_bits(pop!() as u32);
                push!(a.trunc().to_bits() as u64);
            }
            Op::F32Nearest => {
                let a = f32::from_bits(pop!() as u32);
                push!(a.round_ties_even().to_bits() as u64);
            }
            Op::F32Sqrt => {
                let a = f32::from_bits(pop!() as u32);
                push!(a.sqrt().to_bits() as u64);
            }
            Op::F32Add => {
                let b = f32::from_bits(pop!() as u32);
                let a = f32::from_bits(pop!() as u32);
                push!((a + b).to_bits() as u64);
            }
            Op::F32Sub => {
                let b = f32::from_bits(pop!() as u32);
                let a = f32::from_bits(pop!() as u32);
                push!((a - b).to_bits() as u64);
            }
            Op::F32Mul => {
                let b = f32::from_bits(pop!() as u32);
                let a = f32::from_bits(pop!() as u32);
                push!((a * b).to_bits() as u64);
            }
            Op::F32Div => {
                let b = f32::from_bits(pop!() as u32);
                let a = f32::from_bits(pop!() as u32);
                push!((a / b).to_bits() as u64);
            }
            Op::F32Min => {
                let b = f32::from_bits(pop!() as u32);
                let a = f32::from_bits(pop!() as u32);
                push!(wasm_f32_min(a, b).to_bits() as u64);
            }
            Op::F32Max => {
                let b = f32::from_bits(pop!() as u32);
                let a = f32::from_bits(pop!() as u32);
                push!(wasm_f32_max(a, b).to_bits() as u64);
            }
            Op::F32Copysign => {
                let b = pop!() as u32;
                let a = pop!() as u32;
                push!(((a & 0x7FFF_FFFF) | (b & 0x8000_0000)) as u64);
            }

            Op::F64Abs => {
                let a = pop!();
                push!(a & 0x7FFF_FFFF_FFFF_FFFF);
            }
            Op::F64Neg => {
                let a = pop!();
                push!(a ^ 0x8000_0000_0000_0000);
            }
            Op::F64Ceil => {
                let a = f64::from_bits(pop!());
                push!(a.ceil().to_bits());
            }
            Op::F64Floor => {
                let a = f64::from_bits(pop!());
                push!(a.floor().to_bits());
            }
            Op::F64Trunc => {
                let a = f64::from_bits(pop!());
                push!(a.trunc().to_bits());
            }
            Op::F64Nearest => {
                let a = f64::from_bits(pop!());
                push!(a.round_ties_even().to_bits());
            }
            Op::F64Sqrt => {
                let a = f64::from_bits(pop!());
                push!(a.sqrt().to_bits());
            }
            Op::F64Add => {
                let b = f64::from_bits(pop!());
                let a = f64::from_bits(pop!());
                push!((a + b).to_bits());
            }
            Op::F64Sub => {
                let b = f64::from_bits(pop!());
                let a = f64::from_bits(pop!());
                push!((a - b).to_bits());
            }
            Op::F64Mul => {
                let b = f64::from_bits(pop!());
                let a = f64::from_bits(pop!());
                push!((a * b).to_bits());
            }
            Op::F64Div => {
                let b = f64::from_bits(pop!());
                let a = f64::from_bits(pop!());
                push!((a / b).to_bits());
            }
            Op::F64Min => {
                let b = f64::from_bits(pop!());
                let a = f64::from_bits(pop!());
                push!(wasm_f64_min(a, b).to_bits());
            }
            Op::F64Max => {
                let b = f64::from_bits(pop!());
                let a = f64::from_bits(pop!());
                push!(wasm_f64_max(a, b).to_bits());
            }
            Op::F64Copysign => {
                let b = pop!();
                let a = pop!();
                push!((a & 0x7FFF_FFFF_FFFF_FFFF) | (b & 0x8000_0000_0000_0000));
            }

            Op::I32WrapI64 => {
                let a = pop!() as u32;
                push!(a as u64);
            }
            Op::I32TruncF32S => {
                let v = wasm_i32_trunc_f32_s(f32::from_bits(pop!() as u32), cur_func_idx)?;
                push!((v as u32) as u64);
            }
            Op::I32TruncF32U => {
                let v = wasm_i32_trunc_f32_u(f32::from_bits(pop!() as u32), cur_func_idx)?;
                push!(v as u64);
            }
            Op::I32TruncF64S => {
                let v = wasm_i32_trunc_f64_s(f64::from_bits(pop!()), cur_func_idx)?;
                push!((v as u32) as u64);
            }
            Op::I32TruncF64U => {
                let v = wasm_i32_trunc_f64_u(f64::from_bits(pop!()), cur_func_idx)?;
                push!(v as u64);
            }
            Op::I64ExtendI32S => {
                let a = (pop!() as i32) as i64;
                push!(a as u64);
            }
            Op::I64ExtendI32U => {
                let a = pop!() as u32;
                push!(a as u64);
            }
            Op::I64TruncF32S => {
                let v = wasm_i64_trunc_f32_s(f32::from_bits(pop!() as u32), cur_func_idx)?;
                push!(v as u64);
            }
            Op::I64TruncF32U => {
                let v = wasm_i64_trunc_f32_u(f32::from_bits(pop!() as u32), cur_func_idx)?;
                push!(v);
            }
            Op::I64TruncF64S => {
                let v = wasm_i64_trunc_f64_s(f64::from_bits(pop!()), cur_func_idx)?;
                push!(v as u64);
            }
            Op::I64TruncF64U => {
                let v = wasm_i64_trunc_f64_u(f64::from_bits(pop!()), cur_func_idx)?;
                push!(v);
            }
            Op::F32ConvertI32S => {
                let a = (pop!() as i32) as f32;
                push!(a.to_bits() as u64);
            }
            Op::F32ConvertI32U => {
                let a = (pop!() as u32) as f32;
                push!(a.to_bits() as u64);
            }
            Op::F32ConvertI64S => {
                let a = (pop!() as i64) as f32;
                push!(a.to_bits() as u64);
            }
            Op::F32ConvertI64U => {
                let a = pop!() as f32;
                push!(a.to_bits() as u64);
            }
            Op::F32DemoteF64 => {
                let a = (f64::from_bits(pop!())) as f32;
                push!(a.to_bits() as u64);
            }
            Op::F64ConvertI32S => {
                let a = (pop!() as i32) as f64;
                push!(a.to_bits());
            }
            Op::F64ConvertI32U => {
                let a = (pop!() as u32) as f64;
                push!(a.to_bits());
            }
            Op::F64ConvertI64S => {
                let a = (pop!() as i64) as f64;
                push!(a.to_bits());
            }
            Op::F64ConvertI64U => {
                let a = pop!() as f64;
                push!(a.to_bits());
            }
            Op::F64PromoteF32 => {
                let a = (f32::from_bits(pop!() as u32)) as f64;
                push!(a.to_bits());
            }
            Op::I32ReinterpretF32 | Op::F32ReinterpretI32 => {
                let a = pop!() as u32;
                push!(a as u64);
            }
            Op::I64ReinterpretF64 | Op::F64ReinterpretI64 => {}
            Op::I32Extend8S => {
                let a = ((pop!() as i8) as i32) as u32;
                push!(a as u64);
            }
            Op::I32Extend16S => {
                let a = ((pop!() as i16) as i32) as u32;
                push!(a as u64);
            }
            Op::I64Extend8S => {
                let a = (pop!() as i8) as i64;
                push!(a as u64);
            }
            Op::I64Extend16S => {
                let a = (pop!() as i16) as i64;
                push!(a as u64);
            }
            Op::I64Extend32S => {
                let a = (pop!() as i32) as i64;
                push!(a as u64);
            }
            Op::I32TruncSatF32S => {
                let v = f32::from_bits(pop!() as u32) as i32;
                push!((v as u32) as u64);
            }
            Op::I32TruncSatF32U => {
                let v = f32::from_bits(pop!() as u32) as u32;
                push!(v as u64);
            }
            Op::I32TruncSatF64S => {
                let v = f64::from_bits(pop!()) as i32;
                push!((v as u32) as u64);
            }
            Op::I32TruncSatF64U => {
                let v = f64::from_bits(pop!()) as u32;
                push!(v as u64);
            }
            Op::I64TruncSatF32S => {
                let v = f32::from_bits(pop!() as u32) as i64;
                push!(v as u64);
            }
            Op::I64TruncSatF32U => {
                let v = f32::from_bits(pop!() as u32) as u64;
                push!(v);
            }
            Op::I64TruncSatF64S => {
                let v = f64::from_bits(pop!()) as i64;
                push!(v as u64);
            }
            Op::I64TruncSatF64U => {
                let v = f64::from_bits(pop!()) as u64;
                push!(v);
            }
        }
    }
}
