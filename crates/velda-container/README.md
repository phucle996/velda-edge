# velda-container

Stateless WebAssembly (`.wasm`) serverless edge runtime for **Velda Edge**, executing compiled artifacts directly as HTTP route targets on edge worker cores.

## Module Layout

| Module | Responsibility |
|---|---|
| `wasm/` | Wasm binary decoding (`decode.rs`) and static validation (`validate.rs`) rejecting unsupported opcodes and invalid control/memory invariants ahead of compilation. |
| `engine/` | Native x86-64 ahead-of-time JIT compiler (`engine/x86_64/asm.rs`, `codegen.rs`) and VM invocation wrapper (`vm.rs`) with runtime-hardcoded fuel metering. |
| `sandbox/` | Hardware-enforced virtual address space isolation (`layout.rs`, `mmu.rs`) using `PROT_NONE` guard regions and static bounds invariants preventing out-of-bounds memory escapes. |
| `runtime/` | Per-core instance pooling (`pool.rs`), dirty-page arena reset between requests (`arena.rs`), HTTP request/response exchange (`exchange.rs`, `http.rs`). |
| `abi/` | Host ABI boundary (`host.rs`, `env.rs`, `etp.rs`, `meta.rs`) exposing sealed `ctx.env` variables and explicit ETP allowlist access (`velda::connect(etp_id)`). |
| `limits.rs` / `error.rs` | Deterministic runtime execution bounds (fuel, memory ceiling, trap classification — always fail-closed). |

## Design Invariants

- **Stateless by Construction**: Dirty linear memory pages are reset between invocations via per-core arenas so state never leaks across requests.
- **Fail-Closed Traps**: Fuel exhaustion, invalid memory access, or host ABI violations terminate execution immediately and return an error response.
- **Explicit Capability Surface**: Containers have no ambient filesystem, socket, or environment access — only sealed `ctx.env` entries and explicitly allowlisted ETP IDs.
