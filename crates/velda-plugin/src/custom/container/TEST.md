# `custom_container` — Verification & Test Report

---

## 1. Commands

```bash
cargo test -p velda-container
cargo test -p velda-plugin -- custom
cargo clippy -p velda-container -p velda-plugin --all-targets -- -D warnings
(cd control-plane && go test ./internal/container/... ./internal/platform/secretbox/...)
```

---

## 2. Verified Unit Test Cases

### `velda-container`
| Test | Verifies | Result |
| :--- | :--- | :---: |
| `seal::tests::seal_roundtrip_and_aad` | `edge:v1:` AES-256-GCM unseal + AAD binding to variable name. | **PASS** |
| `seal::tests::baked_env_table_layout` | Contiguous read-only `BakedEnvTable` layout + wipe-on-drop. | **PASS** |
| `runtime::tests::fuel_slice_native_and_vm` | Native x86-64 64B fiber stack-swap & Portable VM parity across cooperative yields and `OutOfFuel`. | **PASS** |
| `runtime::tests::zero_hostcall_log_buf_and_trap_preserve` | Zero-hostcall log buffer flushed even after guest trap. | **PASS** |

### `velda-plugin` (`custom::tests`)
| Test | Verifies | Result |
| :--- | :--- | :---: |
| `custom::tests::reject_forbidden_wasi_import` | Rejects `.wasm` importing `wasi_snapshot_preview1::fd_open`. | **PASS** |
| `custom::tests::reject_incomplete_custom_container_config` | Rejects `CustomContainerConfig` missing mandatory fields. | **PASS** |
| `custom::tests::ref_mut_header_and_differential_overwrite` | Per-core prewarm, `ref_mut` header set + `body.clone(65536)` across `pre_route` and `post_response`. | **PASS** |
| `custom::tests::heavy_sliced_pool_429_and_lru` | Heavy `fuel-slice` concurrency pool (`u64` bitmask), HTTP `429` backpressure, and LRU idle page reclaim. | **PASS** |

### `control-plane/internal/container`
| Test | Verifies | Result |
| :--- | :--- | :---: |
| `TestManifestAndContractEmbed` | `velda.toml` parsing and pure-Go `velda_meta` custom section embedding. | **PASS** |
| `TestUploadGitHubReleaseAndSimulate` | Multipart CI push, GitHub Release HTTPS import + SHA-256 verification, and `edge:v1:` sealed `env` simulation via `velda-container`. | **PASS** |
