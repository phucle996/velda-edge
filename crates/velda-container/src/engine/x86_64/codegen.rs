use super::asm::CodeBuf;
use super::{
    NativeModule, OFF_CALL_DEPTH, OFF_CURRENT_LINEAR_LEN, OFF_DIRTY_BITMAP, OFF_FUEL,
    OFF_GLOBALS_PTR, OFF_GUEST_RSP, OFF_HOST_CALL_RSP, OFF_HOST_TRAMPOLINE, OFF_LBASE,
    OFF_LOG_BUF_END, OFF_LOG_BUF_OFF, OFF_MAX_CALL_DEPTH, OFF_MEM_BASE, OFF_RO_TAIL_END,
    OFF_RODATA_END, OFF_STACK_LIMIT, OFF_TABLE_LEN, OFF_TABLE_PTRS, OFF_TABLE_TYPES,
    OFF_TOTAL_FUEL_REM, OFF_TRAMPOLINE_RSP, OFF_TRAP_ARG0, OFF_TRAP_ARG1, OFF_TRAP_FUNC,
    OFF_TRAP_KIND, OFF_VSP, SlowOp, TRAP_CALL_DEPTH, TRAP_DIV_BY_ZERO, TRAP_INDIRECT_TYPE,
    TRAP_INDIRECT_UNDEF, TRAP_INT_OVERFLOW, TRAP_OOB_MEMORY, TRAP_OUT_OF_FUEL, TRAP_RODATA_WRITE,
    TRAP_STACK_OVERFLOW, TRAP_UNREACHABLE,
};
use crate::error::ContainerError;
use crate::sandbox::GuardedCodeMap;
use crate::wasm::decode::HostFuncId;
use crate::wasm::validate::{Op, ValidatedModule};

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
    cb.emit(&[0x48, 0x89, 0xA3]); // mov [rbx + OFF_HOST_CALL_RSP], rsp
    cb.emit_i32(OFF_HOST_CALL_RSP);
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
    cb.emit(&[0x48, 0x89, 0xA3]); // mov [rbx + OFF_HOST_CALL_RSP], rsp
    cb.emit_i32(OFF_HOST_CALL_RSP);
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
            HostFuncId::HeaderGet => 0u32,
            HostFuncId::HeaderSet => 1u32,
            HostFuncId::HeaderDel => 2u32,
            HostFuncId::EtpCall => 3u32,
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
        cb.emit_call_via_host_stack(OFF_HOST_TRAMPOLINE);
        // mov r13, [rbx + OFF_VSP]
        cb.emit(&[0x4C, 0x8B, 0xAB]);
        cb.emit_i32(OFF_VSP);
        if hid == HostFuncId::EtpCall {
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
                    if pc + 1 < vf.ops.len() {
                        let j = cb.jmp_rel32();
                        epilogue_jumps.push(j);
                    }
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
                    if module.table.is_empty() {
                        cb.mov_rbx_disp32_rax(OFF_TRAP_ARG0);
                        cb.emit_trap_jump(trap_exit, TRAP_INDIRECT_UNDEF, func_idx, None);
                    } else {
                        // Spectre v1 guard: save original elem_idx in rsi, speculatively clamp OOB index to 0.
                        // mov rsi, rax; xor r8d, r8d; cmp rax, [rbx + OFF_TABLE_LEN]; cmovae rax, r8; jb in_bounds
                        cb.emit(&[0x48, 0x89, 0xC6, 0x45, 0x31, 0xC0, 0x48, 0x3B, 0x83]);
                        cb.emit_i32(OFF_TABLE_LEN);
                        cb.emit(&[0x49, 0x0F, 0x43, 0xC0]);
                        let j_in = cb.jcc_rel32(0x82);
                        cb.emit(&[0x48, 0x89, 0xB3]);
                        cb.emit_i32(OFF_TRAP_ARG0);
                        cb.emit_trap_jump(trap_exit, TRAP_INDIRECT_UNDEF, func_idx, None);
                        let in_bounds = cb.pos();
                        cb.patch_rel32(j_in, in_bounds);
                        // mov rdx, [rbx + OFF_TABLE_PTRS]; mov rcx, [rdx + rax*8]; test rcx, rcx; jnz defined
                        cb.emit(&[0x48, 0x8B, 0x93]);
                        cb.emit_i32(OFF_TABLE_PTRS);
                        cb.emit(&[0x48, 0x8B, 0x0C, 0xC2, 0x48, 0x85, 0xC9]);
                        let j_def = cb.jcc_rel32(0x85);
                        cb.emit(&[0x48, 0x89, 0xB3]);
                        cb.emit_i32(OFF_TRAP_ARG0);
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
                    // Spectre v1 guard: keep exact faulting addr in rsi; cmov clamps OOB rax -> 0 on speculative path.
                    cb.emit(&[
                        0x48,
                        0x89,
                        0xC6,
                        0x45,
                        0x31,
                        0xC0,
                        0x48,
                        0x8D,
                        0x50,
                        width as u8,
                        0x48,
                        0x3B,
                        0x93,
                    ]);
                    cb.emit_i32(OFF_CURRENT_LINEAR_LEN);
                    cb.emit(&[0x49, 0x0F, 0x47, 0xC0]);
                    let j_ok_fast = cb.jcc_rel32(0x86);
                    cb.emit(&[0x48, 0x89, 0xF0, 0x48, 0x3B, 0x83]);
                    cb.emit_i32(OFF_LOG_BUF_OFF);
                    cb.emit(&[0x49, 0x0F, 0x42, 0xC0]);
                    let j_oob = cb.jcc_rel32(0x82);
                    cb.emit(&[0x48, 0x3B, 0x93]);
                    cb.emit_i32(OFF_RO_TAIL_END);
                    cb.emit(&[0x49, 0x0F, 0x47, 0xC0]);
                    let j_ok_aux = cb.jcc_rel32(0x86);
                    let oob = cb.pos();
                    cb.patch_rel32(j_oob, oob);
                    cb.emit(&[0x48, 0x89, 0xB3]);
                    cb.emit_i32(OFF_TRAP_ARG0);
                    cb.emit(&[0x48, 0xC7, 0x83]);
                    cb.emit_i32(OFF_TRAP_ARG1);
                    cb.emit_i32(width as i32);
                    cb.emit_trap_jump(trap_exit, TRAP_OOB_MEMORY, func_idx, None);
                    let ok = cb.pos();
                    cb.patch_rel32(j_ok_fast, ok);
                    cb.patch_rel32(j_ok_aux, ok);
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
                    // Spectre v1 guard: preserve rcx (store value) and exact faulting addr in rsi; cmov clamps OOB rax -> 0.
                    cb.emit(&[
                        0x48,
                        0x89,
                        0xC6,
                        0x45,
                        0x31,
                        0xC0,
                        0x48,
                        0x8D,
                        0x50,
                        width as u8,
                        0x48,
                        0x3B,
                        0x93,
                    ]);
                    cb.emit_i32(OFF_CURRENT_LINEAR_LEN);
                    cb.emit(&[0x49, 0x0F, 0x47, 0xC0]);
                    let j_ok_fast = cb.jcc_rel32(0x86);
                    cb.emit(&[0x48, 0x89, 0xF0, 0x48, 0x3B, 0x83]);
                    cb.emit_i32(OFF_LOG_BUF_OFF);
                    cb.emit(&[0x49, 0x0F, 0x42, 0xC0]);
                    let j_oob = cb.jcc_rel32(0x82);
                    cb.emit(&[0x48, 0x3B, 0x93]);
                    cb.emit_i32(OFF_LOG_BUF_END);
                    cb.emit(&[0x49, 0x0F, 0x47, 0xC0]);
                    let j_ok_log = cb.jcc_rel32(0x86);
                    let oob = cb.pos();
                    cb.patch_rel32(j_oob, oob);
                    cb.emit(&[0x48, 0x89, 0xB3]);
                    cb.emit_i32(OFF_TRAP_ARG0);
                    cb.emit(&[0x48, 0xC7, 0x83]);
                    cb.emit_i32(OFF_TRAP_ARG1);
                    cb.emit_i32(width as i32);
                    cb.emit_trap_jump(trap_exit, TRAP_OOB_MEMORY, func_idx, None);
                    let ok = cb.pos();
                    cb.patch_rel32(j_ok_fast, ok);
                    cb.patch_rel32(j_ok_log, ok);

                    match width {
                        1 => cb.emit(&[0x41, 0x88, 0x0C, 0x04]), // mov [r12 + rax], cl
                        2 => cb.emit(&[0x66, 0x41, 0x89, 0x0C, 0x04]), // mov [r12 + rax], cx
                        4 => cb.emit(&[0x41, 0x89, 0x0C, 0x04]), // mov [r12 + rax], ecx
                        8 => cb.emit(&[0x49, 0x89, 0x0C, 0x04]), // mov [r12 + rax], rcx
                        _ => unreachable!(),
                    }
                    // Mark dirty bitmap bit(s) using single-uop register `bts` + `or` (avoids microcoded `bts [mem], reg`).
                    // mov rsi, [rbx + OFF_DIRTY_BITMAP]
                    cb.emit(&[0x48, 0x8B, 0xB3]);
                    cb.emit_i32(OFF_DIRTY_BITMAP);
                    // mov rdi, rax; shr rdi, 12; mov rdx, rdi; shr rdx, 6; xor r8d, r8d; bts r8, rdi; or [rsi + rdx*8], r8
                    cb.emit(&[
                        0x48, 0x89, 0xC7, 0x48, 0xC1, 0xEF, 0x0C, 0x48, 0x89, 0xFA, 0x48, 0xC1,
                        0xEA, 0x06, 0x45, 0x31, 0xC0, 0x49, 0x0F, 0xAB, 0xF8, 0x4C, 0x09, 0x04,
                        0xD6,
                    ]);
                    if width > 1 {
                        // lea r9, [rax + width - 1]; shr r9, 12; cmp r9, rdi; je same_page
                        cb.emit(&[
                            0x4C,
                            0x8D,
                            0x48,
                            (width - 1) as u8,
                            0x49,
                            0xC1,
                            0xE9,
                            0x0C,
                            0x49,
                            0x39,
                            0xF9,
                        ]);
                        let j_same = cb.jcc_rel32(0x84);
                        // mov rdx, r9; shr rdx, 6; xor r8d, r8d; bts r8, r9; or [rsi + rdx*8], r8
                        cb.emit(&[
                            0x4C, 0x89, 0xCA, 0x48, 0xC1, 0xEA, 0x06, 0x45, 0x31, 0xC0, 0x4D, 0x0F,
                            0xAB, 0xC8, 0x4C, 0x09, 0x04, 0xD6,
                        ]);
                        let same = cb.pos();
                        cb.patch_rel32(j_same, same);
                    }
                }

                Op::MemorySize => {
                    cb.emit(&[0x48, 0x8B, 0x83]);
                    cb.emit_i32(OFF_CURRENT_LINEAR_LEN);
                    cb.emit(&[0x48, 0xC1, 0xE8, 16]);
                    cb.push_vsp_rax();
                }
                Op::MemoryGrow => cb.emit_slow_call(SlowOp::MemoryGrow, 0, func_idx, trap_exit),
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
                    let u = c as u64;
                    if u <= u32::MAX as u64 {
                        cb.bytes.push(0xB8);
                        cb.emit_u32(u as u32);
                    } else {
                        cb.emit(&[0x48, 0xB8]);
                        cb.emit_u64(u);
                    }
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
                    // cdq; idiv ecx (writing eax zero-extends to rax)
                    cb.emit(&[0x99, 0xF7, 0xF9]);
                    cb.push_vsp_rax();
                }
                Op::I32DivU => {
                    cb.pop_two_vsp_rax_rcx();
                    cb.emit(&[0x85, 0xC9]);
                    let j_nz = cb.jcc_rel32(0x85);
                    cb.emit_trap_jump(trap_exit, TRAP_DIV_BY_ZERO, func_idx, None);
                    let nz = cb.pos();
                    cb.patch_rel32(j_nz, nz);
                    // xor edx, edx; div ecx (writing eax zero-extends to rax)
                    cb.emit(&[0x31, 0xD2, 0xF7, 0xF1]);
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

    let code_map = GuardedCodeMap::seal(&cb.bytes)?;
    let code_ptr = code_map.as_ptr();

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
        code_map,
        entry_trampoline_off,
        fiber_entry_trampoline_off,
        fiber_resume_trampoline_off,
        func_offsets: func_offsets.into_boxed_slice(),
        table_ptrs: table_ptrs.into_boxed_slice(),
        table_canon_types: table_canon_types.into_boxed_slice(),
    })
}
