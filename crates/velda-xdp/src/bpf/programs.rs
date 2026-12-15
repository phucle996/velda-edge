use std::os::fd::RawFd;

use crate::ffi::{
    BPF_B, BPF_DW, BPF_FUNC_GET_SOCKET_COOKIE, BPF_FUNC_MAP_LOOKUP_ELEM, BPF_FUNC_REDIRECT_MAP,
    BPF_FUNC_SK_REDIRECT_HASH, BPF_H, BPF_JEQ, BPF_JGT, BPF_JNE, BPF_W, XDP_DROP, XDP_PASS,
    bpf_insn,
};

struct BpfAsm {
    insns: Vec<bpf_insn>,
}

impl BpfAsm {
    fn new() -> Self {
        Self {
            insns: Vec::with_capacity(64),
        }
    }

    #[inline]
    fn push(&mut self, insn: bpf_insn) -> usize {
        let idx = self.insns.len();
        self.insns.push(insn);
        idx
    }

    #[inline]
    fn push_map_fd(&mut self, dst: u8, map_fd: RawFd) {
        let pair = bpf_insn::ld_map_fd(dst, map_fd);
        self.insns.push(pair[0]);
        self.insns.push(pair[1]);
    }

    #[inline]
    fn patch_here(&mut self, jump_idx: usize) {
        let target = self.insns.len();
        self.insns[jump_idx].off = (target - jump_idx - 1) as i16;
    }

    #[inline]
    fn finish(self) -> Vec<bpf_insn> {
        self.insns
    }
}

pub fn build_pass_filter_prog(drop_ipv4_map_fd: RawFd, stats_map_fd: RawFd) -> Vec<bpf_insn> {
    let mut a = BpfAsm::new();
    let eth_p_ip_be = u16::to_be(0x0800) as i32;

    a.push(bpf_insn::ldx_mem(BPF_W, 2, 1, 0));
    a.push(bpf_insn::ldx_mem(BPF_W, 3, 1, 4));
    a.push(bpf_insn::mov64_reg(4, 2));
    a.push(bpf_insn::add64_imm(4, 34));
    let j_short = a.push(bpf_insn::jmp_reg(BPF_JGT, 4, 3, 0));

    a.push(bpf_insn::ldx_mem(BPF_H, 4, 2, 12));
    let j_non_ipv4 = a.push(bpf_insn::jmp_imm(BPF_JNE, 4, eth_p_ip_be, 0));

    a.push(bpf_insn::ldx_mem(BPF_W, 4, 2, 26));
    a.push(bpf_insn::stx_mem(BPF_W, 10, 4, -4));

    a.push_map_fd(1, drop_ipv4_map_fd);
    a.push(bpf_insn::mov64_reg(2, 10));
    a.push(bpf_insn::add64_imm(2, -4));
    a.push(bpf_insn::call(BPF_FUNC_MAP_LOOKUP_ELEM));
    let j_not_blocked = a.push(bpf_insn::jmp_imm(BPF_JEQ, 0, 0, 0));

    a.push(bpf_insn::mov64_imm(1, 1));
    a.push(bpf_insn::atomic_add64(0, 1, 0));

    a.push(bpf_insn::st_mem(BPF_W, 10, -4, 1));
    a.push_map_fd(1, stats_map_fd);
    a.push(bpf_insn::mov64_reg(2, 10));
    a.push(bpf_insn::add64_imm(2, -4));
    a.push(bpf_insn::call(BPF_FUNC_MAP_LOOKUP_ELEM));
    let j_drop_no_stat = a.push(bpf_insn::jmp_imm(BPF_JEQ, 0, 0, 0));
    a.push(bpf_insn::ldx_mem(BPF_DW, 1, 0, 0));
    a.push(bpf_insn::add64_imm(1, 1));
    a.push(bpf_insn::stx_mem(BPF_DW, 0, 1, 0));
    a.patch_here(j_drop_no_stat);
    a.push(bpf_insn::mov64_imm(0, XDP_DROP as i32));
    a.push(bpf_insn::exit());

    a.patch_here(j_short);
    a.patch_here(j_non_ipv4);
    a.patch_here(j_not_blocked);
    a.push(bpf_insn::st_mem(BPF_W, 10, -4, 0));
    a.push_map_fd(1, stats_map_fd);
    a.push(bpf_insn::mov64_reg(2, 10));
    a.push(bpf_insn::add64_imm(2, -4));
    a.push(bpf_insn::call(BPF_FUNC_MAP_LOOKUP_ELEM));
    let j_pass_no_stat = a.push(bpf_insn::jmp_imm(BPF_JEQ, 0, 0, 0));
    a.push(bpf_insn::ldx_mem(BPF_DW, 1, 0, 0));
    a.push(bpf_insn::add64_imm(1, 1));
    a.push(bpf_insn::stx_mem(BPF_DW, 0, 1, 0));
    a.patch_here(j_pass_no_stat);
    a.push(bpf_insn::mov64_imm(0, XDP_PASS as i32));
    a.push(bpf_insn::exit());

    a.finish()
}

pub fn build_af_xdp_redirect_prog(
    xsk_map_fd: RawFd,
    filter_map_fd: RawFd,
    stats_map_fd: RawFd,
) -> Vec<bpf_insn> {
    let mut a = BpfAsm::new();
    let eth_p_ip_be = u16::to_be(0x0800) as i32;

    a.push(bpf_insn::mov64_reg(6, 1));
    a.push(bpf_insn::ldx_mem(BPF_W, 2, 6, 0));
    a.push(bpf_insn::ldx_mem(BPF_W, 3, 6, 4));
    a.push(bpf_insn::mov64_reg(4, 2));
    a.push(bpf_insn::add64_imm(4, 42));
    let j_short = a.push(bpf_insn::jmp_reg(BPF_JGT, 4, 3, 0));

    a.push(bpf_insn::ldx_mem(BPF_H, 4, 2, 12));
    let j_non_ipv4 = a.push(bpf_insn::jmp_imm(BPF_JNE, 4, eth_p_ip_be, 0));

    a.push(bpf_insn::ldx_mem(BPF_B, 4, 2, 14));
    a.push(bpf_insn::and64_imm(4, 0x0f));
    let j_ip_opts = a.push(bpf_insn::jmp_imm(BPF_JNE, 4, 5, 0));

    a.push(bpf_insn::ldx_mem(BPF_B, 7, 2, 23));
    a.push(bpf_insn::ldx_mem(BPF_H, 8, 2, 36));

    a.push(bpf_insn::st_mem(BPF_W, 10, -4, 0));
    a.push_map_fd(1, filter_map_fd);
    a.push(bpf_insn::mov64_reg(2, 10));
    a.push(bpf_insn::add64_imm(2, -4));
    a.push(bpf_insn::call(BPF_FUNC_MAP_LOOKUP_ELEM));
    let j_no_proto = a.push(bpf_insn::jmp_imm(BPF_JEQ, 0, 0, 0));
    a.push(bpf_insn::ldx_mem(BPF_W, 1, 0, 0));
    let j_disabled = a.push(bpf_insn::jmp_imm(BPF_JEQ, 1, 0, 0));
    let j_proto_mismatch = a.push(bpf_insn::jmp_reg(BPF_JNE, 7, 1, 0));

    a.push(bpf_insn::st_mem(BPF_W, 10, -4, 1));
    a.push_map_fd(1, filter_map_fd);
    a.push(bpf_insn::mov64_reg(2, 10));
    a.push(bpf_insn::add64_imm(2, -4));
    a.push(bpf_insn::call(BPF_FUNC_MAP_LOOKUP_ELEM));
    let j_no_port = a.push(bpf_insn::jmp_imm(BPF_JEQ, 0, 0, 0));
    a.push(bpf_insn::ldx_mem(BPF_W, 1, 0, 0));
    let j_port_mismatch = a.push(bpf_insn::jmp_reg(BPF_JNE, 8, 1, 0));

    a.push(bpf_insn::st_mem(BPF_W, 10, -4, 1));
    a.push_map_fd(1, stats_map_fd);
    a.push(bpf_insn::mov64_reg(2, 10));
    a.push(bpf_insn::add64_imm(2, -4));
    a.push(bpf_insn::call(BPF_FUNC_MAP_LOOKUP_ELEM));
    let j_redir_no_stat = a.push(bpf_insn::jmp_imm(BPF_JEQ, 0, 0, 0));
    a.push(bpf_insn::ldx_mem(BPF_DW, 1, 0, 0));
    a.push(bpf_insn::add64_imm(1, 1));
    a.push(bpf_insn::stx_mem(BPF_DW, 0, 1, 0));
    a.patch_here(j_redir_no_stat);

    a.push_map_fd(1, xsk_map_fd);
    a.push(bpf_insn::ldx_mem(BPF_W, 2, 6, 16));
    a.push(bpf_insn::mov64_imm(3, XDP_PASS as i32));
    a.push(bpf_insn::call(BPF_FUNC_REDIRECT_MAP));
    a.push(bpf_insn::exit());

    for j in [
        j_short,
        j_non_ipv4,
        j_ip_opts,
        j_no_proto,
        j_disabled,
        j_proto_mismatch,
        j_no_port,
        j_port_mismatch,
    ] {
        a.patch_here(j);
    }
    a.push(bpf_insn::st_mem(BPF_W, 10, -4, 0));
    a.push_map_fd(1, stats_map_fd);
    a.push(bpf_insn::mov64_reg(2, 10));
    a.push(bpf_insn::add64_imm(2, -4));
    a.push(bpf_insn::call(BPF_FUNC_MAP_LOOKUP_ELEM));
    let j_pass_no_stat = a.push(bpf_insn::jmp_imm(BPF_JEQ, 0, 0, 0));
    a.push(bpf_insn::ldx_mem(BPF_DW, 1, 0, 0));
    a.push(bpf_insn::add64_imm(1, 1));
    a.push(bpf_insn::stx_mem(BPF_DW, 0, 1, 0));
    a.patch_here(j_pass_no_stat);
    a.push(bpf_insn::mov64_imm(0, XDP_PASS as i32));
    a.push(bpf_insn::exit());

    a.finish()
}

pub fn build_sockmap_verdict_prog(sockhash_fd: RawFd, stats_map_fd: RawFd) -> Vec<bpf_insn> {
    let mut a = BpfAsm::new();

    a.push(bpf_insn::mov64_reg(6, 1));
    a.push(bpf_insn::call(BPF_FUNC_GET_SOCKET_COOKIE));
    a.push(bpf_insn::stx_mem(BPF_DW, 10, 0, -8));

    a.push(bpf_insn::st_mem(BPF_W, 10, -12, 0));
    a.push_map_fd(1, stats_map_fd);
    a.push(bpf_insn::mov64_reg(2, 10));
    a.push(bpf_insn::add64_imm(2, -12));
    a.push(bpf_insn::call(BPF_FUNC_MAP_LOOKUP_ELEM));
    let j_no_stat = a.push(bpf_insn::jmp_imm(BPF_JEQ, 0, 0, 0));
    a.push(bpf_insn::ldx_mem(BPF_DW, 1, 0, 0));
    a.push(bpf_insn::add64_imm(1, 1));
    a.push(bpf_insn::stx_mem(BPF_DW, 0, 1, 0));
    a.patch_here(j_no_stat);

    a.push(bpf_insn::mov64_reg(1, 6));
    a.push_map_fd(2, sockhash_fd);
    a.push(bpf_insn::mov64_reg(3, 10));
    a.push(bpf_insn::add64_imm(3, -8));
    a.push(bpf_insn::mov64_imm(4, 0));
    a.push(bpf_insn::call(BPF_FUNC_SK_REDIRECT_HASH));
    a.push(bpf_insn::exit());

    a.finish()
}
