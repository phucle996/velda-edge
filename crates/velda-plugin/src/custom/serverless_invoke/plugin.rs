use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use http::StatusCode;
use http::header::HeaderValue;
use tokio::sync::{mpsc, watch};
use velda_core::{Action, L7Request, L7Response};
use velda_etp::{EtpBackend, EtpInstance, StreamPool};

use crate::capability::{AccessLevel, PluginCapability, SupportedProtocols};
use crate::config::PluginConfig;
use crate::custom::serverless_invoke::config::{
    InvocationMode, ServerlessFallback, ServerlessInvokeConfig,
};
use crate::custom::serverless_invoke::providers::{
    BakedProvider, FaasInvocationInput, decode_faas_response, invoke_baked,
};
use crate::error::PluginError;
use crate::pre_upstream::PreUpstreamPlugin;
use crate::task::TaskHandle;

struct AttachedFaas {
    provider: BakedProvider,
    pool: Arc<StreamPool>,
}

pub struct ServerlessInvokePlugin {
    id: String,
    config: ServerlessInvokeConfig,
    forward_allow_lower: Vec<String>,
    strip_lower: Vec<String>,
    attached: OnceLock<AttachedFaas>,
    async_tx: Option<mpsc::Sender<FaasInvocationInput>>,
    async_rx: Mutex<Option<mpsc::Receiver<FaasInvocationInput>>>,
}

impl ServerlessInvokePlugin {
    pub fn from_config(plugin: &PluginConfig) -> Result<Self, PluginError> {
        let mut raw = plugin.config.clone();
        crate::custom::serverless_invoke::validation::validate_serverless_invoke_config(
            &plugin.id, &mut raw,
        )?;
        let config: ServerlessInvokeConfig = serde_json::from_value(raw).map_err(|e| {
            PluginError::Config(format!("serverless_invoke plugin '{}': {e}", plugin.id))
        })?;
        let forward_allow_lower = config
            .forward_headers
            .iter()
            .map(|h| h.trim().to_ascii_lowercase())
            .filter(|h| !h.is_empty())
            .collect();
        let strip_lower = config
            .strip_headers
            .iter()
            .map(|h| h.trim().to_ascii_lowercase())
            .filter(|h| !h.is_empty())
            .collect();

        let (async_tx, async_rx) = if config.invocation_mode == InvocationMode::Async {
            let (tx, rx) = mpsc::channel(config.async_queue_capacity);
            (Some(tx), Some(rx))
        } else {
            (None, None)
        };

        Ok(Self {
            id: plugin.id.clone(),
            config,
            forward_allow_lower,
            strip_lower,
            attached: OnceLock::new(),
            async_tx,
            async_rx: Mutex::new(async_rx),
        })
    }

    fn extract_input(&self, req: &L7Request) -> Result<FaasInvocationInput, Action> {
        let body_bytes = if self.config.forward_request_body {
            if req.body.len() > self.config.max_request_body_bytes {
                return Err(Action::Respond(
                    L7Response::from_bytes(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        b"{\"error\":\"request body exceeds serverless_invoke limit\"}".to_vec(),
                    )
                    .with_header(
                        http::header::CONTENT_TYPE,
                        HeaderValue::from_static("application/json"),
                    ),
                ));
            }
            req.body.to_bytes()
        } else {
            bytes::Bytes::new()
        };

        let mut headers = Vec::with_capacity(16);
        for (name, value) in req.headers.iter() {
            let key = name.as_str();
            let key_lower = key.to_ascii_lowercase();
            if self.strip_lower.iter().any(|s| s == &key_lower) {
                continue;
            }
            if !self.forward_allow_lower.is_empty()
                && !self.forward_allow_lower.iter().any(|a| a == &key_lower)
            {
                continue;
            }
            if let Ok(vs) = value.to_str() {
                headers.push((key.to_string(), vs.to_string()));
            }
        }

        let client_ip = req.state.client_ip.to_string();
        Ok(FaasInvocationInput {
            method: req.method.as_str().to_string(),
            path: req.uri.path().to_string(),
            query: req.uri.query().unwrap_or("").to_string(),
            headers,
            body: body_bytes,
            client_ip,
            epoch_sec: req.ingress_time_sec(),
        })
    }

    fn error_action(&self, status: StatusCode, msg: &str) -> Action {
        match self.config.fallback_behavior {
            ServerlessFallback::FailOpen => Action::Continue,
            ServerlessFallback::FailClosed => {
                let body = serde_json::json!({ "error": msg }).to_string();
                Action::Respond(
                    L7Response::from_bytes(status, body.into_bytes()).with_header(
                        http::header::CONTENT_TYPE,
                        HeaderValue::from_static("application/json"),
                    ),
                )
            }
        }
    }

    #[inline]
    pub fn id(&self) -> &str {
        &self.id
    }

    #[inline]
    pub fn code_task_weight(&self) -> u8 {
        if self.config.invocation_mode == InvocationMode::Async {
            10
        } else {
            0
        }
    }

    #[inline]
    pub fn input_task_weight(&self) -> u8 {
        self.config.task_weight
    }

    #[inline]
    pub fn run_in_background(&self) -> bool {
        self.config.run_in_background
    }

    #[inline]
    pub fn etp_id_str(&self) -> Option<&str> {
        Some(&self.config.etp_id)
    }

    pub fn compute_capability(&self) -> PluginCapability {
        if self.config.forward_request_body {
            PluginCapability::new(AccessLevel::Read, AccessLevel::Read)
        } else {
            PluginCapability::header_only(AccessLevel::Read)
        }
    }

    fn extract_response_input(
        &self,
        req_state: &velda_core::RequestState,
        resp: &L7Response,
    ) -> Option<FaasInvocationInput> {
        let body_bytes = if self.config.forward_request_body {
            if resp.body.len() > self.config.max_request_body_bytes {
                return None;
            }
            resp.body.to_bytes()
        } else {
            bytes::Bytes::new()
        };

        let mut headers = Vec::with_capacity(16);
        headers.push((
            "x-velda-response-status".to_string(),
            resp.status.as_u16().to_string(),
        ));
        for (name, value) in resp.headers.iter() {
            let key = name.as_str();
            let key_lower = key.to_ascii_lowercase();
            if self.strip_lower.iter().any(|s| s == &key_lower) {
                continue;
            }
            if !self.forward_allow_lower.is_empty()
                && !self.forward_allow_lower.iter().any(|a| a == &key_lower)
            {
                continue;
            }
            if let Ok(vs) = value.to_str() {
                headers.push((key.to_string(), vs.to_string()));
            }
        }

        Some(FaasInvocationInput {
            method: req_state.method.as_str().to_string(),
            path: "/".to_string(),
            query: String::new(),
            headers,
            body: body_bytes,
            client_ip: req_state.client_ip.to_string(),
            epoch_sec: 0,
        })
    }

    pub fn try_on_response(
        &self,
        req_state: &velda_core::RequestState,
        resp: &mut L7Response,
    ) -> Option<()> {
        if self.config.invocation_mode != InvocationMode::Async {
            return None;
        }
        let Some(input) = self.extract_response_input(req_state, resp) else {
            return Some(());
        };
        if let Some(tx) = &self.async_tx {
            let _ = tx.try_send(input);
        }
        Some(())
    }

    pub async fn on_response_async(
        &self,
        req_state: &velda_core::RequestState,
        resp: &mut L7Response,
    ) {
        if self.try_on_response(req_state, resp).is_some() {
            return;
        }
        let Some(input) = self.extract_response_input(req_state, resp) else {
            return;
        };
        let Some(attached) = self.attached.get() else {
            return;
        };
        let timeout = Duration::from_millis(self.config.timeout_ms);
        if let Ok(Ok(wire_resp)) = tokio::time::timeout(
            timeout,
            invoke_baked(
                &attached.pool,
                &attached.provider,
                self.config.max_response_body_bytes,
                &input,
            ),
        )
        .await
        {
            *resp = decode_faas_response(&self.config, &attached.provider, wire_resp);
        }
    }

    pub fn spawn_task_with_weight(
        self: Arc<Self>,
        handle: &TaskHandle,
        mut shutdown: watch::Receiver<bool>,
        weight: u8,
    ) -> Option<tokio::task::JoinHandle<()>> {
        if weight == 0 {
            return None;
        }
        let maybe_rx = if self.config.invocation_mode == InvocationMode::Async {
            self.async_rx.lock().ok()?.take()
        } else {
            None
        };
        let plugin = self;
        Some(crate::task::spawn_task(
            handle,
            crate::task::Task {
                name: "serverless_invoke_bg",
                task_weight: weight,
                fut: async move {
                    let Some(mut rx) = maybe_rx else {
                        while shutdown.changed().await.is_ok() {
                            if *shutdown.borrow() {
                                break;
                            }
                        }
                        return;
                    };
                    let timeout = Duration::from_millis(plugin.config.timeout_ms);
                    loop {
                        tokio::select! {
                            biased;
                            changed = shutdown.changed() => {
                                if changed.is_err() || *shutdown.borrow() {
                                    break;
                                }
                            }
                            maybe_job = rx.recv() => {
                                let Some(job) = maybe_job else { break; };
                                let Some(attached) = plugin.attached.get() else { continue; };
                                if let Err(err) = tokio::time::timeout(
                                    timeout,
                                    invoke_baked(
                                        &attached.pool,
                                        &attached.provider,
                                        plugin.config.max_response_body_bytes,
                                        &job,
                                    ),
                                ).await {
                                    tracing::warn!(
                                        plugin = %plugin.id,
                                        etp = %plugin.config.etp_id,
                                        error = %err,
                                        "serverless_invoke async invocation timed out"
                                    );
                                }
                            }
                        }
                    }
                },
            },
        ))
    }
}

impl PreUpstreamPlugin for ServerlessInvokePlugin {
    fn id(&self) -> &str {
        &self.id
    }

    fn on_upstream_request(&self, req: &mut L7Request, targets: &mut u32) -> Action {
        self.try_on_upstream_request(req, targets)
            .unwrap_or_else(|| self.error_action(StatusCode::BAD_GATEWAY, "async runtime required"))
    }

    fn try_on_upstream_request(&self, req: &mut L7Request, _targets: &mut u32) -> Option<Action> {
        if self.config.invocation_mode != InvocationMode::Async {
            return None;
        }
        let input = match self.extract_input(req) {
            Ok(i) => i,
            Err(action) => return Some(action),
        };
        let Some(tx) = &self.async_tx else {
            return Some(
                self.error_action(StatusCode::SERVICE_UNAVAILABLE, "async queue disabled"),
            );
        };
        match tx.try_send(input) {
            Ok(()) => Some(Action::Respond(
                L7Response::from_bytes(
                    StatusCode::ACCEPTED,
                    b"{\"accepted\":true,\"mode\":\"async\"}".to_vec(),
                )
                .with_header(
                    http::header::CONTENT_TYPE,
                    HeaderValue::from_static("application/json"),
                ),
            )),
            Err(_) => Some(
                self.error_action(StatusCode::TOO_MANY_REQUESTS, "serverless async queue full"),
            ),
        }
    }

    fn on_upstream_request_async<'a>(
        &'a self,
        req: &'a mut L7Request,
        targets: &'a mut u32,
    ) -> Pin<Box<dyn Future<Output = Action> + Send + 'a>> {
        if let Some(action) = self.try_on_upstream_request(req, targets) {
            return Box::pin(async move { action });
        }

        Box::pin(async move {
            let input = match self.extract_input(req) {
                Ok(i) => i,
                Err(action) => return action,
            };
            let Some(attached) = self.attached.get() else {
                return self.error_action(
                    StatusCode::BAD_GATEWAY,
                    "serverless ETP backend not attached",
                );
            };
            let timeout = Duration::from_millis(self.config.timeout_ms);
            match tokio::time::timeout(
                timeout,
                invoke_baked(
                    &attached.pool,
                    &attached.provider,
                    self.config.max_response_body_bytes,
                    &input,
                ),
            )
            .await
            {
                Ok(Ok(wire_resp)) => Action::Respond(decode_faas_response(
                    &self.config,
                    &attached.provider,
                    wire_resp,
                )),
                Ok(Err(err)) => {
                    tracing::warn!(
                        plugin = %self.id,
                        etp = %self.config.etp_id,
                        error = %err,
                        "serverless_invoke ETP call failed"
                    );
                    self.error_action(StatusCode::BAD_GATEWAY, "serverless invocation failed")
                }
                Err(_) => {
                    tracing::warn!(
                        plugin = %self.id,
                        etp = %self.config.etp_id,
                        timeout_ms = self.config.timeout_ms,
                        "serverless_invoke ETP call timed out"
                    );
                    self.error_action(
                        StatusCode::GATEWAY_TIMEOUT,
                        "serverless invocation timed out",
                    )
                }
            }
        })
    }

    fn capability(&self) -> PluginCapability {
        if self.config.forward_request_body {
            PluginCapability::new(AccessLevel::Read, AccessLevel::Read)
        } else {
            PluginCapability::header_only(AccessLevel::Read)
        }
    }

    fn supported_protocols(&self) -> SupportedProtocols {
        SupportedProtocols::ALL_HTTP
    }

    fn task_weight(&self) -> u8 {
        self.code_task_weight()
    }

    fn etp_id(&self) -> Option<&str> {
        Some(&self.config.etp_id)
    }

    fn attach_etp(&self, instance: &EtpInstance) -> Result<(), PluginError> {
        let Some((cfg, pool)) = instance.backend.as_faas() else {
            return Err(PluginError::Config(format!(
                "serverless_invoke plugin '{}' cannot attach non-serverless ETP '{}' (kind '{}')",
                self.id,
                instance.id,
                instance.kind.as_str()
            )));
        };
        let provider = BakedProvider::bake(&self.config, cfg)?;
        let _ = self.attached.set(AttachedFaas {
            provider,
            pool: Arc::clone(pool),
        });
        Ok(())
    }

    fn spawn_task(
        self: Arc<Self>,
        handle: &TaskHandle,
        shutdown: watch::Receiver<bool>,
    ) -> Option<tokio::task::JoinHandle<()>> {
        let w = self.code_task_weight();
        self.spawn_task_with_weight(handle, shutdown, w)
    }
}

#[allow(dead_code)]
fn _assert_backend_exhaustiveness(b: &EtpBackend) -> bool {
    b.as_faas().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use velda_core::Body;
    use velda_etp::{EtpEntryConfig, EtpKind, EtpPoolSettings, EtpTransportSecurity};

    #[tokio::test]
    async fn sync_aws_lambda_api_gateway_v2() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = sock.read(&mut buf).await.unwrap();
            let req_text = String::from_utf8_lossy(&buf[..n]);
            assert!(req_text.starts_with(
                "POST /2015-03-31/functions/orders-fn/invocations?Qualifier=prod HTTP/1.1"
            ));
            assert!(req_text.contains("AWS4-HMAC-SHA256"));
            assert!(req_text.contains("X-Amz-Invocation-Type: RequestResponse"));
            assert!(req_text.contains("\"rawPath\":\"/v1/orders\""));

            let lambda_resp =
                r#"{"statusCode":201,"headers":{"x-lambda":"ok"},"body":"{\"order_id\":42}"}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{lambda_resp}",
                lambda_resp.len()
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
        });

        let entry = EtpEntryConfig {
            id: "etp-lambda".into(),
            kind: EtpKind::AwsLambda,
            security: EtpTransportSecurity::Plain,
            pool: EtpPoolSettings::default(),
            tls: None,
            settings: serde_json::json!({
                "host": "127.0.0.1",
                "port": addr.port(),
                "region": "us-east-1",
                "access_key_id": "AKIA_TEST",
                "secret_access_key": "SECRET_TEST",
                "default_function": "orders-fn"
            }),
        };
        let inst = velda_etp::registry::build_instance(&entry).unwrap();

        let plugin = ServerlessInvokePlugin::from_config(&PluginConfig {
            id: "faas-orders".into(),
            kind: "serverless_invoke".into(),
            config: serde_json::json!({
                "etp_id": "etp-lambda",
                "task_weight": 0,
                "run_in_background": false,
                "function_name": null,
                "qualifier": "prod",
                "path_override": null,
                "invocation_mode": "sync",
                "payload_format": "api_gateway_v2",
                "timeout_ms": 5000,
                "max_request_body_bytes": 1048576,
                "max_response_body_bytes": 4194304,
                "forward_request_body": true,
                "forward_headers": [],
                "strip_headers": [],
                "extra_headers": {},
                "fallback_behavior": "fail_closed",
                "async_queue_capacity": 1024
            }),
        })
        .unwrap();
        plugin.attach_etp(&inst).unwrap();

        let mut req = L7Request::new(
            http::Method::POST,
            "/v1/orders?currency=USD".parse().unwrap(),
            http::Version::HTTP_11,
            velda_core::HeaderWorkspace::default(),
            Body::from_bytes(b"{\"item\":\"gpu\"}".as_slice()),
        );
        let mut targets = 0u32;
        let action = plugin
            .on_upstream_request_async(&mut req, &mut targets)
            .await;
        match action {
            Action::Respond(resp) => {
                assert_eq!(resp.status, StatusCode::CREATED);
                assert_eq!(
                    resp.headers.get("x-lambda").and_then(|v| v.to_str().ok()),
                    Some("ok")
                );
                assert_eq!(resp.body.as_slice(), b"{\"order_id\":42}");
            }
            other => panic!("expected Respond, got {other:?}"),
        }

        server.await.unwrap();
    }

    #[tokio::test]
    async fn async_openfaas_returns_202() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let (done_tx, done_rx) = tokio::sync::oneshot::channel::<String>();
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = sock.read(&mut buf).await.unwrap();
            let text = String::from_utf8_lossy(&buf[..n]).into_owned();
            let _ = sock
                .write_all(b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\n\r\n")
                .await;
            let _ = done_tx.send(text);
        });

        let entry = EtpEntryConfig {
            id: "etp-openfaas".into(),
            kind: EtpKind::OpenFaaS,
            security: EtpTransportSecurity::Plain,
            pool: EtpPoolSettings::default(),
            tls: None,
            settings: serde_json::json!({
                "host": "127.0.0.1",
                "port": addr.port(),
                "hmac_secret": "top-secret"
            }),
        };
        let inst = velda_etp::registry::build_instance(&entry).unwrap();

        let plugin = Arc::new(
            ServerlessInvokePlugin::from_config(&PluginConfig {
                id: "faas-async".into(),
                kind: "serverless_invoke".into(),
                config: serde_json::json!({
                    "etp_id": "etp-openfaas",
                    "task_weight": 0,
                    "run_in_background": false,
                    "function_name": "image-resize",
                    "qualifier": null,
                    "path_override": null,
                    "invocation_mode": "async",
                    "payload_format": "raw_http",
                    "timeout_ms": 5000,
                    "max_request_body_bytes": 1048576,
                    "max_response_body_bytes": 4194304,
                    "forward_request_body": true,
                    "forward_headers": [],
                    "strip_headers": [],
                    "extra_headers": {},
                    "fallback_behavior": "fail_closed",
                    "async_queue_capacity": 1024
                }),
            })
            .unwrap(),
        );
        plugin.attach_etp(&inst).unwrap();

        let (stop_tx, stop_rx) = watch::channel(false);
        let handle = crate::task::current_task_handle();
        let worker = plugin.clone().spawn_task(&handle, stop_rx).unwrap();

        let mut req = L7Request::new(
            http::Method::POST,
            "/resize".parse().unwrap(),
            http::Version::HTTP_11,
            velda_core::HeaderWorkspace::default(),
            Body::from_bytes(b"img-bytes".as_slice()),
        );
        let mut targets = 0u32;
        let action = plugin
            .try_on_upstream_request(&mut req, &mut targets)
            .unwrap();
        match action {
            Action::Respond(resp) => assert_eq!(resp.status, StatusCode::ACCEPTED),
            other => panic!("expected 202 Respond, got {other:?}"),
        }

        let received = tokio::time::timeout(Duration::from_secs(2), done_rx)
            .await
            .unwrap()
            .unwrap();
        assert!(received.starts_with("POST /async-function/image-resize HTTP/1.1"));
        assert!(received.contains("X-Hub-Signature: sha256="));

        let _ = stop_tx.send(true);
        let _ = worker.await;
    }
}
