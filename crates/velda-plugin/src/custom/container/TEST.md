# `custom_container` — Verification & Test Report

---

## 1. Commands

```bash
cargo test -p velda-plugin -- custom
cargo test -p velda-plugin-sim
cargo clippy -p velda-plugin -p velda-plugin-sim --all-targets -- -D warnings
```

---

## 2. Verified Unit Test Cases

### `velda-plugin` (`custom::tests`)
| Test | Verifies | Result |
| :--- | :--- | :---: |
| `custom::tests::reject_forbidden_wasi_import` | Rejects Wasm module importing `wasi_snapshot_preview1::fd_open` via default-deny import allowlist. | **PASS** |
| `custom::tests::reject_incomplete_custom_container_config` | Rejects `CustomContainerConfig` missing mandatory fields (zero silent fallback). | **PASS** |
| `custom::tests::ref_mut_header_and_differential_overwrite` | Pre-warms slot on current core, executes `ref_mut` header set + `body.clone(65536)` across both `pre_route` and `post_response`. | **PASS** |

### `velda-plugin-sim` (`directives::tests`)
| Test | Verifies | Result |
| :--- | :--- | :---: |
| `directives::tests::parse_directives_strict` | Parses mandatory `#velda.header.*` / `#velda.body.*` directives in bytes, rejects missing directives and forbidden `#velda.phase(...)`. | **PASS** |
| `directives::tests::source_guard_blocks_host_reads` | Blocks `include_bytes!`, `include_str!`, `env!`, `#include "/..."`, `#embed`, and `//go:embed`. | **PASS** |

---

## 3. Verified Live E2E & Chrome QA Scenarios

- Live `CP → PR Merge → velda-sync pull-on-miss AOT .cwasm → velda-edge`: WebDAV `PROPFIND+XML`, `413` oversize body guard, Differential Overwrite (`60 KiB → 1 KiB`), 1 plugin attached across all 3 traffic phases + WAT FIFO, `PURGE` `403`/`200`.
- Chrome Console QA (`http://127.0.0.1:8080`): Custom Wasm AOT Studio compile/simulate/save + generic `Custom Phase Task Scheduling` panel (`task_weight = 0`, background phase `1..=100` validation) — 0 console errors, 0 failed 4xx/5xx responses.
