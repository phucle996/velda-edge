use super::{
    OFF_GUEST_RSP, OFF_HOST_CALL_RSP, OFF_SLOW_TRAMPOLINE, OFF_TRAP_ARG0, OFF_TRAP_FUNC,
    OFF_TRAP_KIND, OFF_VSP, SlowOp,
};
use crate::wasm::validate::BranchTarget;

pub(super) struct CodeBuf {
    pub(super) bytes: Vec<u8>,
}

impl CodeBuf {
    pub(super) fn new(cap: usize) -> Self {
        Self {
            bytes: Vec::with_capacity(cap),
        }
    }

    #[inline]
    pub(super) fn pos(&self) -> usize {
        self.bytes.len()
    }

    #[inline]
    pub(super) fn emit(&mut self, slice: &[u8]) {
        self.bytes.extend_from_slice(slice);
    }

    #[inline]
    pub(super) fn emit_u32(&mut self, v: u32) {
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    pub(super) fn emit_i32(&mut self, v: i32) {
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    pub(super) fn emit_u64(&mut self, v: u64) {
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    pub(super) fn patch_rel32(&mut self, disp_pos: usize, target: usize) {
        let rel = (target as isize) - ((disp_pos + 4) as isize);
        self.bytes[disp_pos..disp_pos + 4].copy_from_slice(&(rel as i32).to_le_bytes());
    }

    #[inline]
    pub(super) fn jmp_rel32(&mut self) -> usize {
        self.bytes.push(0xE9);
        let p = self.pos();
        self.emit_i32(0);
        p
    }

    #[inline]
    pub(super) fn jcc_rel32(&mut self, cc: u8) -> usize {
        self.emit(&[0x0F, cc]);
        let p = self.pos();
        self.emit_i32(0);
        p
    }

    #[inline]
    pub(super) fn call_rel32(&mut self) -> usize {
        self.bytes.push(0xE8);
        let p = self.pos();
        self.emit_i32(0);
        p
    }

    #[inline]
    pub(super) fn pop_vsp_rax(&mut self) {
        // sub r13, 8; mov rax, [r13]
        self.emit(&[0x49, 0x83, 0xED, 0x08, 0x49, 0x8B, 0x45, 0x00]);
    }

    #[inline]
    pub(super) fn pop_two_vsp_rax_rcx(&mut self) {
        // sub r13, 16; mov rax, [r13]; mov rcx, [r13 + 8]
        self.emit(&[
            0x49, 0x83, 0xED, 0x10, 0x49, 0x8B, 0x45, 0x00, 0x49, 0x8B, 0x4D, 0x08,
        ]);
    }

    #[inline]
    pub(super) fn push_vsp_rax(&mut self) {
        // mov [r13], rax; add r13, 8
        self.emit(&[0x49, 0x89, 0x45, 0x00, 0x49, 0x83, 0xC5, 0x08]);
    }

    #[inline]
    pub(super) fn mov_rbx_disp32_store_u32(&mut self, off: i32, imm: u32) {
        // mov dword ptr [rbx + disp32], imm32
        self.emit(&[0xC7, 0x83]);
        self.emit_i32(off);
        self.emit_u32(imm);
    }

    #[inline]
    pub(super) fn mov_rbx_disp32_rax(&mut self, off: i32) {
        // mov [rbx + disp32], rax
        self.emit(&[0x48, 0x89, 0x83]);
        self.emit_i32(off);
    }

    #[inline]
    pub(super) fn emit_trap_jump(
        &mut self,
        trap_exit: usize,
        kind: u32,
        func_idx: u32,
        arg0: Option<u32>,
    ) {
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

    pub(super) fn emit_branch_adjust(&mut self, bt: BranchTarget) {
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

    pub(super) fn emit_effective_addr_rax(&mut self, off: u32) {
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

    pub(super) fn emit_call_via_host_stack(&mut self, fn_ptr_off: i32) {
        // mov r10, [rbx + OFF_HOST_CALL_RSP]; test r10, r10; jz on_host
        self.emit(&[0x4C, 0x8B, 0x93]);
        self.emit_i32(OFF_HOST_CALL_RSP);
        self.emit(&[0x4D, 0x85, 0xD2]);
        let j_on_host = self.jcc_rel32(0x84);
        // mov [rbx + OFF_GUEST_RSP], rsp; mov rsp, r10
        self.emit(&[0x48, 0x89, 0xA3]);
        self.emit_i32(OFF_GUEST_RSP);
        self.emit(&[0x4C, 0x89, 0xD4]);
        let on_host = self.pos();
        self.patch_rel32(j_on_host, on_host);
        // call [rbx + fn_ptr_off]
        self.emit(&[0xFF, 0x93]);
        self.emit_i32(fn_ptr_off);
        // mov r10, [rbx + OFF_HOST_CALL_RSP]; test r10, r10; jz done
        self.emit(&[0x4C, 0x8B, 0x93]);
        self.emit_i32(OFF_HOST_CALL_RSP);
        self.emit(&[0x4D, 0x85, 0xD2]);
        let j_done = self.jcc_rel32(0x84);
        // mov rsp, [rbx + OFF_GUEST_RSP]
        self.emit(&[0x48, 0x8B, 0xA3]);
        self.emit_i32(OFF_GUEST_RSP);
        let done = self.pos();
        self.patch_rel32(j_done, done);
    }

    pub(super) fn emit_slow_call(&mut self, op: SlowOp, imm: u32, func_idx: u32, trap_exit: usize) {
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
        self.emit_call_via_host_stack(OFF_SLOW_TRAMPOLINE);
        // mov r13, [rbx + OFF_VSP]
        self.emit(&[0x4C, 0x8B, 0xAB]);
        self.emit_i32(OFF_VSP);
        // test eax, eax; jnz trap_exit
        self.emit(&[0x85, 0xC0]);
        let j = self.jcc_rel32(0x85);
        self.patch_rel32(j, trap_exit);
    }
}
