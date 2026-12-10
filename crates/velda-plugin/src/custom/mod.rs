use std::sync::Arc;

use tokio::sync::watch;
use velda_core::{Action, HeaderWorkspace, L7Request, L7Response, RequestState};

use crate::capability::{PluginCapability, SupportedProtocols};
use crate::config::PluginConfig;
use crate::error::PluginError;
use crate::post_response::PostResponsePlugin;
use crate::pre_route::PreRoutePlugin;
use crate::pre_upstream::PreUpstreamPlugin;
use crate::task::TaskHandle;

pub mod container;
pub mod serverless_invoke;

pub use container::{
    ACTION_CONTINUE, ACTION_REJECT, ACTION_RESPOND, BodyMode, CTX_HEADER_LEN, ContainerLimits,
    ContainerOutcome, CustomContainerConfig, CustomContainerPlugin, CustomFailMode,
    DEFAULT_CALL_DEPTH, DEFAULT_CODE_BYTES, DEFAULT_FUEL_LIMIT, DEFAULT_HEAP_BYTES,
    DEFAULT_LOG_BYTES, DEFAULT_RODATA_BYTES, DEFAULT_STACK_BYTES, HeaderMode, MAX_BODY_CLONE_BYTES,
    MAX_FUEL_LIMIT, MAX_HEADER_CLONE_BYTES, MAX_LOG_BYTES, MAX_WASM_BINARY_BYTES, META_SCRATCH_LEN,
    MIN_FUEL_LIMIT, MIN_MUT_LOG_LEN, OP_BODY_SET, OP_HEADER_DEL, OP_HEADER_SET, OP_REJECT,
    OP_RESPOND, OP_SET_STATUS, PHASE_POST_RESPONSE, PHASE_PRE_ROUTE, PHASE_PRE_UPSTREAM,
    VELDA_ABI_VERSION, VELDA_META_MAGIC, VELDA_META_SECTION, ValidatedModule, VeldaMeta,
    artifacts_dir, decode_and_validate, embed_velda_meta_section, is_valid_sha256_hex,
    set_artifacts_dir, validate_custom_container_config,
};
pub use serverless_invoke::{
    InvocationMode, PayloadFormat, ServerlessFallback, ServerlessInvokeConfig,
    ServerlessInvokePlugin,
};

#[derive(Clone)]
pub enum CustomPlugin {
    Container(Arc<CustomContainerPlugin>),
    ServerlessInvoke(Arc<ServerlessInvokePlugin>),
}

impl CustomPlugin {
    #[inline]
    pub fn id(&self) -> &str {
        match self {
            Self::Container(p) => p.id(),
            Self::ServerlessInvoke(p) => p.id(),
        }
    }

    #[inline]
    pub fn code_task_weight(&self) -> u8 {
        match self {
            Self::Container(p) => p.code_task_weight(),
            Self::ServerlessInvoke(p) => p.code_task_weight(),
        }
    }

    #[inline]
    pub fn input_task_weight(&self) -> u8 {
        match self {
            Self::Container(p) => p.input_task_weight(),
            Self::ServerlessInvoke(p) => p.input_task_weight(),
        }
    }

    #[inline]
    pub fn run_in_background(&self) -> bool {
        match self {
            Self::Container(p) => p.run_in_background(),
            Self::ServerlessInvoke(p) => p.run_in_background(),
        }
    }

    #[inline]
    pub fn capability(&self) -> PluginCapability {
        match self {
            Self::Container(p) => p.compute_capability(),
            Self::ServerlessInvoke(p) => p.compute_capability(),
        }
    }

    #[inline]
    pub fn supported_protocols(&self) -> SupportedProtocols {
        match self {
            Self::Container(_) | Self::ServerlessInvoke(_) => SupportedProtocols::ALL_HTTP,
        }
    }

    #[inline]
    pub fn etp_id(&self) -> Option<&str> {
        match self {
            Self::Container(_) => None,
            Self::ServerlessInvoke(p) => p.etp_id_str(),
        }
    }

    #[inline]
    pub fn attach_etp(&self, instance: &velda_etp::EtpInstance) -> Result<(), PluginError> {
        match self {
            Self::Container(_) => Ok(()),
            Self::ServerlessInvoke(p) => PreUpstreamPlugin::attach_etp(p.as_ref(), instance),
        }
    }

    #[inline]
    pub fn as_container(&self) -> Option<&Arc<CustomContainerPlugin>> {
        match self {
            Self::Container(p) => Some(p),
            Self::ServerlessInvoke(_) => None,
        }
    }

    #[inline]
    pub fn ptr_id(&self) -> usize {
        match self {
            Self::Container(p) => Arc::as_ptr(p) as usize,
            Self::ServerlessInvoke(p) => Arc::as_ptr(p) as usize,
        }
    }

    #[inline]
    pub fn try_on_pre_route(&self, req: &mut L7Request) -> Option<Action> {
        match self {
            Self::Container(p) => Some(PreRoutePlugin::on_request(p.as_ref(), req)),
            Self::ServerlessInvoke(p) => {
                let mut unused = 0u32;
                PreUpstreamPlugin::try_on_upstream_request(p.as_ref(), req, &mut unused)
            }
        }
    }

    pub async fn on_pre_route_async(&self, req: &mut L7Request) -> Action {
        match self {
            Self::Container(p) => PreRoutePlugin::on_request(p.as_ref(), req),
            Self::ServerlessInvoke(p) => {
                let mut unused = 0u32;
                PreUpstreamPlugin::on_upstream_request_async(p.as_ref(), req, &mut unused).await
            }
        }
    }

    #[inline]
    pub fn try_on_pre_upstream(&self, req: &mut L7Request, targets: &mut u32) -> Option<Action> {
        match self {
            Self::Container(p) => Some(PreUpstreamPlugin::on_upstream_request(
                p.as_ref(),
                req,
                targets,
            )),
            Self::ServerlessInvoke(p) => {
                PreUpstreamPlugin::try_on_upstream_request(p.as_ref(), req, targets)
            }
        }
    }

    pub async fn on_pre_upstream_async(&self, req: &mut L7Request, targets: &mut u32) -> Action {
        match self {
            Self::Container(p) => PreUpstreamPlugin::on_upstream_request(p.as_ref(), req, targets),
            Self::ServerlessInvoke(p) => {
                PreUpstreamPlugin::on_upstream_request_async(p.as_ref(), req, targets).await
            }
        }
    }

    #[inline]
    pub fn try_on_post_response(
        &self,
        req_state: &RequestState,
        req_headers: &HeaderWorkspace,
        resp: &mut L7Response,
    ) -> Option<()> {
        match self {
            Self::Container(p) => {
                PostResponsePlugin::on_response(p.as_ref(), req_state, req_headers, resp);
                Some(())
            }
            Self::ServerlessInvoke(p) => p.try_on_response(req_state, resp),
        }
    }

    pub async fn on_post_response_async(
        &self,
        req_state: &RequestState,
        req_headers: &HeaderWorkspace,
        resp: &mut L7Response,
    ) {
        match self {
            Self::Container(p) => {
                PostResponsePlugin::on_response(p.as_ref(), req_state, req_headers, resp);
            }
            Self::ServerlessInvoke(p) => {
                p.on_response_async(req_state, resp).await;
            }
        }
    }

    pub fn spawn_task_with_weight(
        self,
        handle: &TaskHandle,
        shutdown: watch::Receiver<bool>,
        weight: u8,
    ) -> Option<tokio::task::JoinHandle<()>> {
        match self {
            Self::Container(p) => p.spawn_task_with_weight(handle, shutdown, weight),
            Self::ServerlessInvoke(p) => p.spawn_task_with_weight(handle, shutdown, weight),
        }
    }
}

#[inline]
pub fn owns_kind(kind: &str) -> bool {
    matches!(kind, "custom_container" | "serverless_invoke")
}

pub fn parse_custom_task_weight(
    plugin_id: &str,
    config: &serde_json::Value,
) -> Result<u8, PluginError> {
    let Some(obj) = config.as_object() else {
        return Err(PluginError::Config(format!(
            "Custom plugin '{plugin_id}' config must be a JSON object"
        )));
    };
    let Some(val) = obj.get("task_weight") else {
        return Err(PluginError::Config(format!(
            "Custom plugin '{plugin_id}' requires mandatory 'task_weight' (0..={})",
            crate::task::MAX_TASK_WEIGHT
        )));
    };
    let Some(raw) = val.as_u64() else {
        return Err(PluginError::Config(format!(
            "Custom plugin '{plugin_id}' 'task_weight' must be an integer in 0..={}",
            crate::task::MAX_TASK_WEIGHT
        )));
    };
    if raw > crate::task::MAX_TASK_WEIGHT as u64 {
        return Err(PluginError::Config(format!(
            "Custom plugin '{plugin_id}' 'task_weight' ({raw}) exceeds max {}",
            crate::task::MAX_TASK_WEIGHT
        )));
    }
    Ok(raw as u8)
}

pub fn parse_custom_run_in_background(
    plugin_id: &str,
    config: &serde_json::Value,
) -> Result<bool, PluginError> {
    let Some(obj) = config.as_object() else {
        return Err(PluginError::Config(format!(
            "Custom plugin '{plugin_id}' config must be a JSON object"
        )));
    };
    match obj.get("run_in_background") {
        Some(serde_json::Value::Bool(b)) => Ok(*b),
        _ => Err(PluginError::Config(format!(
            "Custom plugin '{plugin_id}' requires boolean 'run_in_background'"
        ))),
    }
}

pub fn task_descriptor(
    config: &PluginConfig,
) -> Result<crate::task::PluginTaskDescriptor, PluginError> {
    let input_weight = parse_custom_task_weight(&config.id, &config.config)?;
    let is_background_phase = parse_custom_run_in_background(&config.id, &config.config)?;
    let code_weight = match config.kind.as_str() {
        "custom_container" => 0,
        "serverless_invoke" => {
            let is_async = config
                .config
                .as_object()
                .and_then(|m| m.get("invocation_mode"))
                .and_then(|v| v.as_str())
                .is_some_and(|s| s.eq_ignore_ascii_case("async"));
            if is_async { 10 } else { 0 }
        }
        other => {
            return Err(PluginError::Config(format!(
                "Unsupported custom plugin kind '{other}' for plugin '{}'",
                config.id
            )));
        }
    };
    Ok(crate::task::PluginTaskDescriptor {
        is_custom: true,
        is_background_phase,
        plane: crate::task::TaskPlane::Shadow,
        code_weight,
        input_weight,
    })
}

pub fn instantiate(config: &PluginConfig) -> Result<CustomPlugin, PluginError> {
    match config.kind.as_str() {
        "custom_container" => Ok(CustomPlugin::Container(container::instantiate(config)?)),
        "serverless_invoke" => Ok(CustomPlugin::ServerlessInvoke(Arc::new(
            ServerlessInvokePlugin::from_config(config)?,
        ))),
        other => Err(PluginError::Config(format!(
            "Unsupported custom plugin kind '{other}' for plugin '{}'",
            config.id
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::{StatusCode, Uri, Version};
    use velda_core::{
        Action, Body, HeaderWorkspace, HttpMethod, L7Request, L7Response, RequestState,
    };

    fn make_wat_plugin(body_wat: &str, arena_len: usize, meta: VeldaMeta) -> Vec<u8> {
        let total_pages = (65536 + arena_len).div_ceil(65536);
        let wat_src = format!(
            r#"(module
                (import "velda" "header_get" (func $hdr_get (param i32 i32 i32 i32) (result i32)))
                (import "velda" "header_set" (func $hdr_set (param i32 i32 i32 i32) (result i32)))
                (import "velda" "header_del" (func $hdr_del (param i32 i32) (result i32)))
                (import "velda" "param_get"  (func $param_get (param i32 i32 i32 i32) (result i32)))
                (memory (export "memory") {total_pages} {total_pages})
                (func (export "velda_arena_ptr") (result i32) (i32.const 65536))
                (func (export "velda_arena_len") (result i32) (i32.const {arena_len}))
                {body_wat}
            )"#
        );
        let raw = wat::parse_str(&wat_src).expect("valid wat");
        embed_velda_meta_section(&raw, &meta).expect("embed meta")
    }

    #[test]
    fn reject_forbidden_wasi_import() {
        let wat_src = r#"(module
            (import "wasi_snapshot_preview1" "fd_open" (func $fd (param i32) (result i32)))
            (memory (export "memory") 2 2)
            (func (export "velda_arena_ptr") (result i32) (i32.const 65536))
            (func (export "velda_arena_len") (result i32) (i32.const 32768))
            (func (export "velda_handle") (param i32) (result i32) (i32.const 0))
        )"#;
        let meta = VeldaMeta {
            abi_version: 1,
            header_mode: HeaderMode::None,
            body_mode: BodyMode::None,
            header_max_bytes: 0,
            body_max_bytes: 0,
        };
        let wasm = embed_velda_meta_section(&wat::parse_str(wat_src).unwrap(), &meta).unwrap();
        let err = decode_and_validate(&wasm, ContainerLimits::default())
            .unwrap_err()
            .to_string();
        assert!(err.contains("forbidden import"), "unexpected err: {err}");
    }

    #[test]
    fn reject_incomplete_custom_container_config() {
        let missing_w = serde_json::json!({
            "artifact_sha256": "a".repeat(64)
        });
        let err = validate_custom_container_config("missing-w", &missing_w)
            .unwrap_err()
            .to_string();
        assert!(err.contains("missing field"), "unexpected err: {err}");
    }

    #[test]
    fn ref_mut_header_and_differential_overwrite() {
        let meta = VeldaMeta {
            abi_version: 1,
            header_mode: HeaderMode::RefMut,
            body_mode: BodyMode::Clone,
            header_max_bytes: 0,
            body_max_bytes: 65536,
        };
        let arena_len = meta.min_arena_bytes() + 4096;
        let body_wat = r#"
            (data (i32.const 1024) "x-wasm-ran")
            (data (i32.const 1040) "yes")
            (func (export "velda_handle") (param $ctx i32) (result i32)
                (drop (call $hdr_set (i32.const 1024) (i32.const 10) (i32.const 1040) (i32.const 3)))
                (i32.const 0)
            )
        "#;
        let wasm = make_wat_plugin(body_wat, arena_len, meta);
        let cfg = CustomContainerConfig {
            artifact_sha256: "a".repeat(64),
            task_weight: 0,
            run_in_background: false,
            fail_mode: CustomFailMode::FailClosed,
            params: Default::default(),
            env: Default::default(),
            secrets: Default::default(),
            max_rodata_bytes: DEFAULT_RODATA_BYTES,
            max_stack_bytes: DEFAULT_STACK_BYTES,
            max_heap_bytes: DEFAULT_HEAP_BYTES,
            max_log_bytes: DEFAULT_LOG_BYTES,
            max_call_depth: DEFAULT_CALL_DEPTH,
            max_fuel: DEFAULT_FUEL_LIMIT,
            slice_fuel: 50_000,
            max_concurrency_per_core: 8,
            idle_ttl_ms: 60_000,
            max_code_bytes: DEFAULT_CODE_BYTES,
        };
        let plugin = CustomContainerPlugin::from_wasm_bytes("test-container", cfg, &wasm).unwrap();
        plugin.prewarm_current_core().unwrap();

        let mut req = L7Request::new(
            HttpMethod::POST,
            Uri::from_static("/items"),
            Version::HTTP_11,
            HeaderWorkspace::default(),
            Body::from_bytes(vec![b'A'; 4096]),
        );
        assert!(matches!(plugin.on_request(&mut req), Action::Continue));
        assert_eq!(
            req.headers.get("x-wasm-ran").and_then(|v| v.to_str().ok()),
            Some("yes")
        );

        let mut resp = L7Response::new(
            StatusCode::OK,
            Version::HTTP_11,
            HeaderWorkspace::default(),
            Body::from_bytes(b"ok".as_slice()),
        );
        plugin.on_response(&RequestState::default(), &req.headers, &mut resp);
        assert_eq!(
            resp.headers.get("x-wasm-ran").and_then(|v| v.to_str().ok()),
            Some("yes")
        );
    }

    #[test]
    fn heavy_sliced_pool_429_and_lru() {
        let meta = VeldaMeta {
            abi_version: 1,
            header_mode: HeaderMode::None,
            body_mode: BodyMode::None,
            header_max_bytes: 0,
            body_max_bytes: 0,
        };
        let arena_len = meta.min_arena_bytes();
        let body_wat = r#"
            (func (export "velda_handle") (param $ctx i32) (result i32)
                (local $i i32)
                (local.set $i (i32.const 400))
                (loop $l
                    (local.set $i (i32.sub (local.get $i) (i32.const 1)))
                    (br_if $l (local.get $i))
                )
                (i32.const 0)
            )
        "#;
        let wasm = make_wat_plugin(body_wat, arena_len, meta);
        let cfg = CustomContainerConfig {
            artifact_sha256: "b".repeat(64),
            task_weight: 0,
            run_in_background: false,
            fail_mode: CustomFailMode::FailClosed,
            params: Default::default(),
            env: Default::default(),
            secrets: Default::default(),
            max_rodata_bytes: DEFAULT_RODATA_BYTES,
            max_stack_bytes: DEFAULT_STACK_BYTES,
            max_heap_bytes: DEFAULT_HEAP_BYTES,
            max_log_bytes: DEFAULT_LOG_BYTES,
            max_call_depth: DEFAULT_CALL_DEPTH,
            max_fuel: 50_000,
            slice_fuel: 1_000,
            max_concurrency_per_core: 2,
            idle_ttl_ms: 100,
            max_code_bytes: DEFAULT_CODE_BYTES,
        };
        let plugin = std::sync::Arc::new(
            CustomContainerPlugin::from_wasm_bytes("heavy-fn", cfg, &wasm).unwrap(),
        );
        assert!(plugin.is_heavy_sliced());

        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        rt.block_on(async {
            let mut r1 = L7Request::new(
                HttpMethod::Get,
                Uri::from_static("/h1"),
                Version::HTTP_11,
                HeaderWorkspace::default(),
                Body::Empty,
            );
            let mut r2 = L7Request::new(
                HttpMethod::Get,
                Uri::from_static("/h2"),
                Version::HTTP_11,
                HeaderWorkspace::default(),
                Body::Empty,
            );
            let mut r3 = L7Request::new(
                HttpMethod::Get,
                Uri::from_static("/h3"),
                Version::HTTP_11,
                HeaderWorkspace::default(),
                Body::Empty,
            );
            let (mut t1, mut t2, mut t3) = (0u32, 0u32, 0u32);

            assert!(plugin.try_on_upstream_request(&mut r1, &mut t1).is_none());

            let (a1, a2, a3) = tokio::join!(
                plugin.on_upstream_request_async(&mut r1, &mut t1),
                plugin.on_upstream_request_async(&mut r2, &mut t2),
                plugin.on_upstream_request_async(&mut r3, &mut t3),
            );
            let mut continues = 0;
            let mut too_many = 0;
            for a in [a1, a2, a3] {
                match a {
                    Action::Continue => continues += 1,
                    Action::Respond(resp) if resp.status == StatusCode::TOO_MANY_REQUESTS => {
                        too_many += 1
                    }
                    other => panic!("unexpected action: {other:?}"),
                }
            }
            assert_eq!(continues, 2);
            assert_eq!(too_many, 1);

            let far_future = velda_core::clock::coarse_millis() + 10_000;
            assert_eq!(plugin.reclaim_idle_current_core(far_future), 2);
        });
    }
}
