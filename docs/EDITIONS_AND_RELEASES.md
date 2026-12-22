# Velda Edge — Multi-Edition Release Architecture & Microarchitecture Guide

This document specifies the **Multi-Edition Release Architecture** of Velda Edge. It explains the technical rationale, microarchitecture targeting, hardware compatibility matrices, automated installation mechanisms, and local build configurations for each distribution tier.

---

## 1. Executive Summary & Design Philosophy

High-performance L7 reverse proxies and edge gateways spend a significant portion of CPU cycles executing:
- SIMD-accelerated string and byte-slice scanning (e.g. `memchr` for HTTP header framing, delimiter search, URI matching).
- Hashing and partition key computation (e.g. `ahash`, canary traffic distribution, consistent hashing).
- Cryptographic primitives and TLS frame processing.
- Memory block copying and buffer compaction.

### The Dilemma: Universal Baseline vs Peak Throughput
In compiled native systems (Rust, C++, Go), there is a classic trade-off:
1. **Dumbing down to the lowest common denominator (`x86-64-v1` or legacy baseline)**:
   - Compiling for maximum compatibility (CPUs from 2003+) restricts the compiler to 64-bit integer registers and SSE2 instructions.
   - 256-bit AVX2 vector pipelines, FMA (Fused Multiply-Add), and BMI1/BMI2 bit manipulation instructions remain completely disabled.
   - **Cost**: 15%–30% lower request throughput and higher CPU utilization per request on modern cloud servers.
2. **Dynamic Runtime CPU Dispatch (Fat Binaries / Multi-versioning)**:
   - Having one binary that detects CPU features at startup and branches dynamically via function pointers or `IFUNC` indirect calls.
   - **Cost**: Introduces indirect branch mispredictions, instruction cache bloat, and vtable-like calling overhead into zero-allocation hot paths where every CPU cycle matters.

### The Solution: Multi-Edition AOT Artifacts
Velda Edge adheres to **Strict AOT Performance**: zero indirect dynamic dispatch overhead in serving hot paths. We produce and distribute **specialized binary editions** on GitHub Releases and **per-CPU-edition distroless Docker tags** on GHCR:
- **`v4` (Bare-Metal AVX-512 Edition)**: Compiled with `-C target-cpu=x86-64-v4` (AVX-512F/BW/VL/DQ) for modern Xeon Scalable and AMD EPYC Zen 4+ servers.
- **`v3` (Cloud Performance Edition)**: Compiled with `-C target-cpu=x86-64-v3` (AVX2, FMA, BMI1/2) for modern cloud instances (AWS, Azure, GCP, Hetzner, modern bare-metal).
- **`v2` (Portable Compatibility Edition)**: Compiled with `-C target-cpu=x86-64-v2` (SSE4.2, Popcnt) for older VPS, legacy hypervisors, and nested virtualization environments (also used as the safe default for `linux/amd64` multi-arch tags).
- **`arm64` (Graviton & Ampere Edition)**: Compiled for `aarch64` (ARMv8-A + NEON) for modern ARM-based cloud servers (AWS Graviton, Ampere Altra, Apple Silicon).
- **`native` (Bare Metal Dedicated Build)**: Compiled locally with `-C target-cpu=native` for high-end bare-metal appliances.

---

## 2. The Edition Matrix

| Edition Name | Release Asset Suffix | Docker Tag Suffix | ISA Target Level | Required CPU Extensions | Target Cloud & Virtualization Platforms |
|:---|:---|:---|:---|:---|:---|
| **Bare-Metal AVX-512 (`v4`)** | `linux-amd64-v4.tar.gz` | `-amd64-v4` | `x86-64-v4` | **AVX-512F/BW/CD/DQ/VL**, AVX2, FMA, BMI1/2 | Intel Xeon Scalable (Ice Lake / Sapphire Rapids+), AMD EPYC Zen 4+ (Genoa/Turin) |
| **Cloud Performance (`v3`)** | `linux-amd64-v3.tar.gz` | `-amd64-v3` | `x86-64-v3` | **AVX2**, **FMA**, **BMI1**, **BMI2**, SSE4.2, Popcnt | AWS EC2 (`c5`/`m5`/`c6i`/`c7i`), Azure (`Dv3+`), GCP (`N2`/`C2`), Hetzner modern nodes |
| **Portable Baseline (`v2`)** | `linux-amd64-v2.tar.gz`<br>`linux-amd64.tar.gz` | `-amd64-v2`<br>*(default `amd64`)* | `x86-64-v2` | **SSE4.2**, **Popcnt**, SSSE3, SSE3, CX16 | Generic VPS, QEMU default `qemu64`, nested hypervisors |
| **ARM64 / Graviton** | `linux-arm64.tar.gz` | `-arm64`<br>*(default `arm64`)* | `aarch64` | **NEON**, ARMv8-A | AWS Graviton2/3/4, Oracle Ampere A1, GCP Tau T2A, Apple Silicon Linux VMs |
| **Bare Metal Dedicated** | *(Local Build Only)* | *(Local Build Only)* | `native` | Full Host-Specific Pipeline | Dedicated bare-metal edge appliances |

---

## 3. Microarchitecture Comparison: `v3` vs `v2`

```text
x86-64-v2 (Portable Baseline)                x86-64-v3 (Cloud Performance)
┌─────────────────────────────────┐          ┌────────────────────────────────────────────────────────┐
│ 128-bit XMM Vector Registers    │          │ 256-bit YMM Vector Registers                           │
│ [ XMM0 ................. XMM15 ]│          │ [ YMM0 ........................................ YMM15 ]│
├─────────────────────────────────┤          ├────────────────────────────────────────────────────────┤
│ SSE4.2 String Search (16 bytes) │          │ AVX2 Vectorized Byte Search (32 bytes per instruction) │
│ Popcnt, CMPXCHG16B              │          │ BMI1 / BMI2 (Bit Manipulation: ANDN, BEXTR, BLSI, RORX)│
│ Baseline Glibc compatibility    │          │ FMA (Fused Multiply-Add), MOVBE                        │
└─────────────────────────────────┘          └────────────────────────────────────────────────────────┘
```

### Key Acceleration Pathways in `v3`:
1. **Vectorized Delimiter & Header Scanning (`memchr`)**:
   - `v2`: Scans up to 16 bytes per clock cycle using 128-bit SSE4.2 registers.
   - `v3`: Scans 32 bytes per clock cycle using 256-bit AVX2 registers (`_mm256_cmpeq_epi8`), cutting header boundary and carriage return searches in half.
2. **Bit Manipulation Accelerations (BMI1 / BMI2)**:
   - Bitwise mask extraction and shift instructions (`pext`, `pdep`, `tzcnt`, `andn`) execute in single clock cycles without clobbering general-purpose condition codes.
   - Accelerates WAF byte-token evaluation and CIDR prefix matching in IP filtering.
3. **Branch-Free Fast Hashing (`ahash`)**:
   - Uses AES-NI and AVX2 vector pipelines to hash user IDs, header values, and IP addresses with zero memory allocations and sub-nanosecond latencies.

---

## 4. Cloud & Hypervisor Compatibility Guide

### 4.1 Major Cloud Providers

| Provider | Instance Types | Recommended Edition | Notes |
|:---|:---|:---|:---|
| **Amazon Web Services (AWS)** | `c5`, `c6i`, `m5`, `m6i`, `t3`, `t3a`, `r5`, `c7i` | **`v3`** | Haswell/Skylake/Cascade Lake/Ice Lake CPUs fully support AVX2/BMI2. |
| | `c6g`, `c7g`, `m6g`, `m7g`, `t4g` | **`arm64`** | AWS Graviton instances require ARM64 NEON builds. |
| | `t2`, `c4`, `m4` (Legacy) | **`v2`** or **`v3`** | `m4`/`c4` (Haswell) supports `v3`. `t2` on older hosts should use `v2`. |
| **Microsoft Azure** | `Dv3`, `Dv4`, `Dv5`, `Fsv2`, `Esv3` | **`v3`** | 100% AVX2/BMI2 compliant. |
| | `Dpsv5`, `Epsv5` (Ampere Altra) | **`arm64`** | Azure ARM instances require ARM64 NEON builds. |
| **Google Cloud Platform (GCP)** | `N2`, `N2D`, `C2`, `C2D`, `C3` | **`v3`** | Cascade Lake, Milan, Ice Lake, Sapphire Rapids support `v3`. |
| | `T2A` (Ampere Altra) | **`arm64`** | GCP Tau ARM instances require ARM64 NEON builds. |
| | `E2`, `N1` (Shared/Legacy) | **`v2`** | Older N1 sandybridge/ivybridge backends lack AVX2; use `v2`. |
| **Hetzner Cloud** | `CX22`, `CX32`, `CPX`, `AX` (AMD EPYC) | **`v3`** | AMD EPYC Zen 2/Zen 3/Zen 4 instances fully support `v3`. |
| | `CAX` (Ampere Altra) | **`arm64`** | ARM instances require ARM64 NEON builds. |
| **DigitalOcean & Linode** | Premium Intel / Premium AMD Droplets | **`v3`** | Modern hypervisor passthrough enables AVX2. |
| | Basic / Legacy Droplets | **`v2`** | Basic hypervisors may mask AVX2; use `v2` for safety. |

### 4.2 Private Cloud & Hypervisors (Proxmox, VMware, KVM)
- **QEMU / KVM**: If the virtual machine CPU model is set to the default `qemu64`, AVX2 and BMI2 instructions are masked by the hypervisor! Running a `v3` binary on `qemu64` will cause `SIGILL` (Illegal Instruction: 4).
  - *Fix*: Set the VM CPU model to `host` or `host-passthrough` in Proxmox / virt-manager to unlock `v3`, or simply install the **`v2` (Portable)** edition.
- **VMware ESXi**: Supported if Hardware Compatibility is version 10+ and the host hardware is Haswell or newer with EVC (Enhanced vMotion Compatibility) set to Haswell or higher.

### 4.3 How to Check Your Host Machine's Capability
Run the following one-line command on any Linux machine:
```bash
if grep -qw avx512f /proc/cpuinfo && grep -qw avx512bw /proc/cpuinfo && grep -qw avx512vl /proc/cpuinfo; then
    echo "Host supports: x86-64-v4 (Bare-Metal AVX-512 Edition)"
elif grep -qw avx2 /proc/cpuinfo && grep -qw bmi2 /proc/cpuinfo; then
    echo "Host supports: x86-64-v3 (Cloud Performance Edition)"
else
    echo "Host supports: x86-64-v2 (Portable Compatibility Edition)"
fi
```

---

## 5. Selecting an Edition (Docker GHCR & Bare Metal)

### 5.1 Pre-Built Distroless Docker Images (GHCR)
Every release publishes multi-arch default tags (`:latest`, `:0.1.0`, `:0.1` combining `amd64-v2` + `arm64`) alongside dedicated per-CPU-edition tags:

```bash
# Default multi-arch (safe on any x86-64 or ARM64 host)
./deploy/docker/init.sh

# Cloud Performance Edition (AVX2 / BMI2)
VELDA_IMAGE_TAG=latest-amd64-v3 ./deploy/docker/init.sh

# Bare-Metal AVX-512 Edition
VELDA_IMAGE_TAG=latest-amd64-v4 ./deploy/docker/init.sh
```

### 5.2 Bare Metal / VM (`deploy/velda-ctl.sh`)
Use [`deploy/velda-ctl.sh`](../deploy/velda-ctl.sh) to build and install systemd units directly on a Linux host (see [Self-Hosting & Operations](SELF_HOSTING.md)):

```bash
# Build with default x86-64-v3 (or override via RUSTFLAGS)
RUSTFLAGS="-C target-cpu=native" ./deploy/velda-ctl.sh build
sudo ./deploy/velda-ctl.sh install --role all
```

---

## 6. Building from Source via Cargo

You can compile any edition directly using standard Cargo and the `RUSTFLAGS` environment variable:

```bash
# 1. Bare-Metal AVX-512 Edition (v4)
RUSTFLAGS="-C target-cpu=x86-64-v4" cargo build --release -p velda-edge -p velda-sync -p velda-container

# 2. Cloud Performance Edition (v3)
RUSTFLAGS="-C target-cpu=x86-64-v3" cargo build --release -p velda-edge -p velda-sync -p velda-container

# 3. Portable Compatibility Edition (v2)
RUSTFLAGS="-C target-cpu=x86-64-v2" cargo build --release -p velda-edge -p velda-sync -p velda-container

# 4. Dedicated Bare Metal (Native Host)
RUSTFLAGS="-C target-cpu=native" cargo build --release -p velda-edge -p velda-sync -p velda-container

# 5. ARM64 (Cross-compile)
cargo build --release --target aarch64-unknown-linux-gnu -p velda-edge -p velda-sync -p velda-container
```

---

## 7. GitHub Actions Release Artifacts

Every official GitHub release tag (`v*`) publishes the following tarballs and GHCR images:

| Asset Name | Contents | Target Use Case |
|:---|:---|:---|
| `velda-edge-linux-amd64-v4.tar.gz` | `velda-edge`, `velda-sync`, `velda-container` (`x86-64-v4`) | Xeon Scalable / AMD EPYC Zen 4+ bare metal |
| `velda-edge-linux-amd64-v3.tar.gz` | `velda-edge`, `velda-sync`, `velda-container` (`x86-64-v3`) | AWS, Azure, GCP, Hetzner modern x86-64 |
| `velda-edge-linux-amd64-v2.tar.gz` | `velda-edge`, `velda-sync`, `velda-container` (`x86-64-v2`) | Generic VPS, legacy hypervisors, QEMU |
| `velda-edge-linux-amd64.tar.gz` | Alias of `amd64-v2` | Safe default for automation |
| `velda-edge-linux-arm64.tar.gz` | `velda-edge`, `velda-sync`, `velda-container` (`aarch64`) | AWS Graviton, Ampere Altra, ARM64 VMs |
| `velda-control-plane-linux-{amd64,amd64-v2,amd64-v3,amd64-v4,arm64}.tar.gz` | `velda-cp` (embedded Console UI) + matching `velda-container` CLI | Matching Control Plane bundle per CPU edition |
| `velda-edge_<ver>_<edition>.deb` | Debian/Ubuntu package (`velda-edge`, `velda-sync`, systemd units, `99-velda.conf` sysctl, env templates) | `sudo dpkg -i` on Ubuntu / Debian hosts (`amd64-v2`, `amd64-v3`, `amd64-v4`, `arm64`) |
| `velda-edge-<ver>-1.<rpm_edition>.rpm` | Fedora/RHEL/Rocky/Alma package (`velda-edge`, `velda-sync`, systemd units, `99-velda.conf`, env templates) | `sudo dnf install` on RPM-based hosts (`x86_64-v2`, `x86_64-v3`, `x86_64-v4`, `aarch64`) |
| `velda-control-plane_<ver>_<edition>.deb` | Debian/Ubuntu package (`velda-cp` + embedded UI, `velda-container`, `velda-cp.service`, env template) | `sudo dpkg -i` on Ubuntu / Debian hosts (zero file overlap with `velda-edge`) |
| `velda-control-plane-<ver>-1.<rpm_edition>.rpm` | Fedora/RHEL/Rocky/Alma package (`velda-cp` + embedded UI, `velda-container`, `velda-cp.service`, env template) | `sudo dnf install` on RPM-based hosts (zero file overlap with `velda-edge`) |
| `SHA256SUMS` | SHA-256 checksums for all `.tar.gz`, `.deb`, and `.rpm` assets | Artifact integrity verification |
