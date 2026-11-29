//! Symmetrical Gateway Thread Substrate (`velda_edge::gateway`).
//!
//! ```text
//! ┌────────────────────────────────────────────────────────────────────────────────────────┐
//! │                     VELDA EDGE GATEWAY THREAD ARCHITECTURE (2N + 1)                    │
//! ├────────────────────────────────────────────────────────────────────────────────────────┤
//! │  wire.rs (Composition Substrate ──► RunningGateway Handles)                            │
//! │    ├── frontline.rs  ──► N x velda-worker-{i} (SCHED_OTHER, Core-Pinned)               │
//! │    │                       └─► Traffic ingress shards only (zero background tasks)     │
//! │    ├── shadow.rs     ──► N x velda-shadow-{i} (SCHED_IDLE, Core-Pinned)                │
//! │    │                       └─► ShadowHandle (TaskHandle) + prewarm/discovery/flush     │
//! │    └── supervisor.rs ──► 1 x velda-supervisor (SCHED_OTHER, Unpinned)                  │
//! │                            └─► SupervisorHandle (TaskHandle) + shutdown drain          │
//! └────────────────────────────────────────────────────────────────────────────────────────┘
//! ```
//!
//! Pure execution substrate with zero knowledge of plugins, IPC, overload, or heartbeats.
//! Higher layers and plugins hand off weighted concrete `Task<F>` workloads directly through
//! [`ShadowHandle`] and [`SupervisorHandle`].

pub mod frontline;
pub mod shadow;
pub mod supervisor;
pub mod wire;

pub use frontline::spawn_frontline_worker;
pub use shadow::{ShadowHandle, spawn_shadow_worker};
pub use supervisor::{SupervisorHandle, spawn_supervisor};
pub use wire::{RunningGateway, start_gateway};
