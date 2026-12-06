use std::future::Future;
use std::pin::Pin;
use std::str::FromStr;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use http::header::{HeaderName, HeaderValue};
use velda_core::{Action, HeaderKey, InternalStatus, L7Request};
use velda_etp::{EtpBackend, EtpInstance};

use super::arena::{ContiguousKeyStore, SharedInjectedHeaders, encode_sha256_hex, sha256_words};
use super::cache::{ApiKeyCache, CacheLookupKind, ColdOutcome};
use super::config::{ApiKeyAuthConfig, ApiKeyMode, MAX_API_KEY_LEN};
use super::inflight::{InFlightCoordinator, revalidate_on_shadow};
use super::providers::{ApiKeyCallParams, validate_attached_etp};
use super::validation::validate_api_key_auth_config;
use crate::capability::{AccessLevel, Direction, PluginCapability, SupportedProtocols};
use crate::config::PluginConfig;
use crate::error::PluginError;
use crate::pre_upstream::PreUpstreamPlugin;

#[repr(C, align(64))]
pub struct ApiKeyAuthPlugin {
    cache: Arc<ApiKeyCache>,
    local_store: ContiguousKeyStore,
    in_flight: Arc<InFlightCoordinator>,
    attached_etp: OnceLock<EtpBackend>,
    call_params: Arc<ApiKeyCallParams>,
    etp_id: Option<Box<str>>,
    header_key: HeaderKey,
    strip_prefix: Option<Box<str>>,
    query_param: Option<Box<str>>,
    mode: ApiKeyMode,
    hide_credentials: bool,
    fail_open: bool,
    pub id: String,
    pub config: ApiKeyAuthConfig,
}

impl ApiKeyAuthPlugin {
    pub fn from_config(config: &PluginConfig) -> Result<Self, PluginError> {
        let cfg = validate_api_key_auth_config(&config.id, &config.config)?;
        Self::new(&config.id, cfg)
    }

    pub fn new(id: impl Into<String>, mut cfg: ApiKeyAuthConfig) -> Result<Self, PluginError> {
        let id_str = id.into();
        let hname = HeaderName::from_str(&cfg.header_name).map_err(|e| {
            PluginError::Config(format!(
                "Invalid header_name '{}' for plugin '{id_str}': {e}",
                cfg.header_name
            ))
        })?;

        let local_store = match cfg.mode {
            ApiKeyMode::Local => ContiguousKeyStore::compile(&cfg.keys)?,
            ApiKeyMode::External => ContiguousKeyStore::compile(&[])?,
        };
        cfg.keys = Vec::new();

        let is_external = cfg.mode == ApiKeyMode::External;
        let cache = Arc::new(ApiKeyCache::new(
            cfg.cache_ttl_secs,
            cfg.negative_ttl_secs,
            cfg.cache_slots_per_core,
            is_external,
        ));

        let call_params = Arc::new(ApiKeyCallParams {
            key_prefix: cfg.key_prefix.clone().into_boxed_str(),
            table_name: cfg.table_name.clone().into_boxed_str(),
            request_timeout: Duration::from_millis(cfg.request_timeout_ms),
        });

        Ok(Self {
            cache,
            local_store,
            in_flight: Arc::new(InFlightCoordinator::new()),
            attached_etp: OnceLock::new(),
            call_params,
            etp_id: cfg
                .etp_id
                .as_deref()
                .map(|s| s.to_string().into_boxed_str()),
            header_key: HeaderKey::from_name(hname),
            strip_prefix: cfg
                .strip_prefix
                .as_deref()
                .map(|s| s.to_string().into_boxed_str()),
            query_param: cfg
                .query_param
                .as_deref()
                .map(|s| s.to_string().into_boxed_str()),
            mode: cfg.mode,
            hide_credentials: cfg.hide_credentials,
            fail_open: cfg.fallback_behavior == "allow",
            id: id_str,
            config: cfg,
        })
    }

    pub fn with_etp(self, instance: &EtpInstance) -> Result<Self, PluginError> {
        self.attach_etp(instance)?;
        Ok(self)
    }

    #[inline]
    fn extract_raw_key<'a>(&self, req: &'a L7Request) -> Option<(&'a [u8], bool)> {
        if let Some(val) = req.headers.get_prehashed(&self.header_key) {
            let trimmed = val.as_bytes().trim_ascii();
            if let Some(pfx) = self.strip_prefix.as_deref() {
                let pfx_b = pfx.as_bytes();
                if trimmed.len() >= pfx_b.len()
                    && trimmed[..pfx_b.len()].eq_ignore_ascii_case(pfx_b)
                {
                    let rest = trimmed[pfx_b.len()..].trim_ascii();
                    if !rest.is_empty() {
                        return Some((rest, true));
                    }
                }
                return None;
            }
            if !trimmed.is_empty() {
                return Some((trimmed, true));
            }
            return None;
        }

        if let Some(qp) = self.query_param.as_deref()
            && let Some(query_str) = req.uri.query()
        {
            for pair in query_str.split('&') {
                if let Some((k, v)) = pair.split_once('=')
                    && k == qp
                {
                    let trimmed = v.as_bytes().trim_ascii();
                    if !trimmed.is_empty() {
                        return Some((trimmed, false));
                    }
                }
            }
        }

        None
    }

    #[inline]
    fn apply_headers_and_hide(
        &self,
        req: &mut L7Request,
        from_header: bool,
        headers: Option<&SharedInjectedHeaders>,
    ) {
        if self.hide_credentials && from_header {
            req.headers.remove(&self.header_key.name);
        }
        if let Some(pairs) = headers {
            apply_injected_slice(req, pairs);
        }
    }

    #[cold]
    #[inline(never)]
    fn dispatch_stale_revalidation(
        &self,
        origin_lane: usize,
        req: &L7Request,
        fp: u128,
        tag7: u8,
        now: u64,
    ) {
        if self
            .cache
            .mark_revalidating_on_lane(origin_lane, fp, tag7, now)
            && let Some((raw_key, _)) = self.extract_raw_key(req)
        {
            let key_hex = encode_sha256_hex(raw_key);
            self.dispatch_shadow_revalidation(origin_lane, fp, tag7, key_hex);
        }
    }

    #[cold]
    #[inline(never)]
    fn resolve_local_cold_miss(
        &self,
        origin_lane: usize,
        req: &mut L7Request,
        fp: u128,
        tag7: u8,
        now: u64,
    ) -> Action {
        let Some((raw_key, from_header)) = self.extract_raw_key(req) else {
            return Action::Status(InternalStatus::Unauthorized);
        };
        let digest = sha256_words(raw_key);
        if let Some(matched) = self.local_store.lookup(&digest, now) {
            let hdrs_opt = matched.headers.cloned();
            let rec_exp = (matched.expires_at > 0).then_some(matched.expires_at);
            let outcome = ColdOutcome::Allow(hdrs_opt);
            self.cache
                .commit_outcome_on_lane(origin_lane, fp, tag7, rec_exp, &outcome, now);
            if let ColdOutcome::Allow(ref hdrs) = outcome {
                self.apply_headers_and_hide(req, from_header, hdrs.as_ref());
            }
            Action::Continue
        } else {
            self.cache.commit_outcome_on_lane(
                origin_lane,
                fp,
                tag7,
                None,
                &ColdOutcome::Unauthorized,
                now,
            );
            Action::Status(InternalStatus::Unauthorized)
        }
    }

    fn dispatch_shadow_revalidation(
        &self,
        origin_lane: usize,
        fp: u128,
        tag7: u8,
        key_hex: [u8; 64],
    ) {
        let Some(etp) = self.attached_etp.get().cloned() else {
            self.cache
                .finish_revalidation_on_lane(origin_lane, fp, tag7);
            return;
        };
        let params = Arc::clone(&self.call_params);
        let cache = Arc::clone(&self.cache);

        let task = crate::Task {
            name: "api_key_revalidate",
            task_weight: 1,
            fut: async move {
                revalidate_on_shadow(&etp, &params, &cache, origin_lane, fp, tag7, &key_hex).await;
            },
        };
        if crate::hook::try_dispatch_shadow(task).is_err() {
            self.cache
                .finish_revalidation_on_lane(origin_lane, fp, tag7);
        }
    }
}

#[inline]
fn apply_injected_slice(req: &mut L7Request, pairs: &[(HeaderKey, HeaderValue)]) {
    req.headers.reserve(pairs.len());
    for (key, val) in pairs {
        req.headers.insert_prehashed(key, val.clone());
    }
}

impl PreUpstreamPlugin for ApiKeyAuthPlugin {
    #[inline(always)]
    fn id(&self) -> &str {
        &self.id
    }

    #[inline(always)]
    fn task_weight(&self) -> u8 {
        0
    }

    #[inline(always)]
    fn etp_id(&self) -> Option<&str> {
        self.etp_id.as_deref()
    }

    fn attach_etp(&self, instance: &EtpInstance) -> Result<(), PluginError> {
        if self.mode != ApiKeyMode::External {
            return Ok(());
        }
        validate_attached_etp(&self.id, instance)?;
        let _ = self.attached_etp.set(instance.backend.clone());
        Ok(())
    }

    fn on_upstream_request(&self, req: &mut L7Request, targets: &mut u32) -> Action {
        if let Some(action) = self.try_on_upstream_request(req, targets) {
            return action;
        }
        if self.fail_open {
            Action::Continue
        } else {
            Action::Status(InternalStatus::UpstreamError)
        }
    }

    fn try_on_upstream_request(&self, req: &mut L7Request, _targets: &mut u32) -> Option<Action> {
        self.cache.prefetch_control_header();

        let (from_header, fp, tag7, lane_idx) = {
            let Some((raw_key, from_header)) = self.extract_raw_key(req) else {
                return Some(Action::Status(InternalStatus::Unauthorized));
            };
            if raw_key.len() > MAX_API_KEY_LEN {
                return Some(Action::Status(InternalStatus::Unauthorized));
            }
            let (fp, tag7) = self.cache.hash_key(raw_key);
            let lane_idx = self.cache.current_lane_idx();
            self.cache.prefetch_bucket_on_lane(lane_idx, fp);
            (from_header, fp, tag7, lane_idx)
        };

        let now = req.ingress_time_sec();
        let status = self
            .cache
            .lookup_and_apply_on_lane(lane_idx, fp, tag7, now, |pairs| {
                apply_injected_slice(req, pairs);
            });

        match status {
            CacheLookupKind::Hit => {
                if self.hide_credentials && from_header {
                    req.headers.remove(&self.header_key.name);
                }
                Some(Action::Continue)
            }
            CacheLookupKind::Stale => {
                if self.mode == ApiKeyMode::External {
                    self.dispatch_stale_revalidation(lane_idx, req, fp, tag7, now);
                }
                if self.hide_credentials && from_header {
                    req.headers.remove(&self.header_key.name);
                }
                Some(Action::Continue)
            }
            CacheLookupKind::Unauthorized => Some(Action::Status(InternalStatus::Unauthorized)),
            CacheLookupKind::Miss => {
                if self.mode == ApiKeyMode::External {
                    return None;
                }
                Some(self.resolve_local_cold_miss(lane_idx, req, fp, tag7, now))
            }
        }
    }

    fn on_upstream_request_async<'a>(
        &'a self,
        req: &'a mut L7Request,
        targets: &'a mut u32,
    ) -> Pin<Box<dyn Future<Output = Action> + Send + 'a>> {
        Box::pin(async move {
            if let Some(action) = self.try_on_upstream_request(req, targets) {
                return action;
            }

            let (raw_key, from_header) = match self.extract_raw_key(req) {
                Some((k, fh)) if k.len() <= MAX_API_KEY_LEN => (k, fh),
                _ => return Action::Status(InternalStatus::Unauthorized),
            };
            let (fp, tag7) = self.cache.hash_key(raw_key);
            let key_hex = encode_sha256_hex(raw_key);

            let Some(etp) = self.attached_etp.get() else {
                return if self.fail_open {
                    Action::Continue
                } else {
                    Action::Status(InternalStatus::UpstreamError)
                };
            };

            let outcome = self
                .in_flight
                .lookup_coalesced(etp, &self.call_params, &self.cache, fp, tag7, &key_hex)
                .await;

            match outcome {
                ColdOutcome::Allow(hdrs) => {
                    self.apply_headers_and_hide(req, from_header, hdrs.as_ref());
                    Action::Continue
                }
                ColdOutcome::Unauthorized => Action::Status(InternalStatus::Unauthorized),
                ColdOutcome::Unavailable => {
                    if self.fail_open {
                        Action::Continue
                    } else {
                        Action::Status(InternalStatus::UpstreamError)
                    }
                }
            }
        })
    }

    #[inline(always)]
    fn capability(&self) -> PluginCapability {
        PluginCapability::header_only(AccessLevel::Write)
    }

    #[inline(always)]
    fn supported_protocols(&self) -> SupportedProtocols {
        SupportedProtocols::ALL_L7
    }

    #[inline(always)]
    fn direction(&self) -> Direction {
        Direction::Request
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hook::set_current_worker_lane;
    use crate::pre_upstream::run_pre_upstream_plugins_async;
    use http::{Method, Uri, Version};
    use serde_json::json;
    use std::net::SocketAddr;
    use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use velda_core::{Body, HeaderWorkspace};
    use velda_etp::registry::build_instance;
    use velda_etp::{EtpEntryConfig, EtpKind, EtpPoolSettings, EtpTransportSecurity};

    fn make_req(uri_str: &str, headers: &[(&str, &str)], epoch_sec: u64) -> L7Request {
        let mut ws = HeaderWorkspace::empty(16);
        for (k, v) in headers {
            ws.insert_bypass(
                HeaderName::from_str(k).unwrap(),
                HeaderValue::from_str(v).unwrap(),
            );
        }
        let mut req = L7Request::new(
            Method::GET,
            uri_str.parse::<Uri>().unwrap(),
            Version::HTTP_11,
            ws,
            Body::Empty,
        );
        req.ingress_time_nanos = epoch_sec * 1_000_000_000;
        req
    }

    #[test]
    fn verify_local_key() {
        set_current_worker_lane(0);
        let long_key = "k".repeat(4096);
        let cfg = PluginConfig {
            id: "api_key_auth".to_string(),
            kind: "api_key_auth".to_string(),
            config: json!({
                "mode": "local",
                "header_name": "authorization",
                "strip_prefix": "Bearer ",
                "query_param": "api_key",
                "hide_credentials": true,
                "cache_ttl_secs": 300,
                "negative_ttl_secs": 30,
                "cache_slots_per_core": 256,
                "keys": [
                    {
                        "key": "secret-tenant-a",
                        "expires_at": 0,
                        "inject_headers": { "x-tenant-id": "tenant-a", "x-tier": "enterprise" }
                    },
                    {
                        "key": long_key,
                        "expires_at": 1_800_000_500u64,
                        "inject_headers": { "x-tenant-id": "long-tenant" }
                    }
                ]
            }),
        };

        let plugin = ApiKeyAuthPlugin::from_config(&cfg).unwrap();
        let mut targets = 0u32;

        let mut r1 = make_req(
            "/v1/orders",
            &[
                ("authorization", "bearer secret-tenant-a"),
                ("x-tenant-id", "attacker"),
            ],
            1_800_000_000,
        );
        assert!(matches!(
            plugin.on_upstream_request(&mut r1, &mut targets),
            Action::Continue
        ));
        assert!(r1.headers.get("authorization").is_none());
        assert_eq!(r1.headers.get("x-tenant-id").unwrap(), "tenant-a");
        assert_eq!(r1.headers.get("x-tier").unwrap(), "enterprise");

        let mut r_query = make_req(
            &format!("/v1/orders?api_key={}", "k".repeat(4096)),
            &[],
            1_800_000_400,
        );
        assert!(matches!(
            plugin.on_upstream_request(&mut r_query, &mut targets),
            Action::Continue
        ));
        assert_eq!(r_query.headers.get("x-tenant-id").unwrap(), "long-tenant");

        let mut r_exp = make_req(
            "/v1/orders",
            &[("authorization", &format!("Bearer {}", "k".repeat(4096)))],
            1_800_000_600,
        );
        assert!(matches!(
            plugin.on_upstream_request(&mut r_exp, &mut targets),
            Action::Status(InternalStatus::Unauthorized)
        ));

        let mut r_big = make_req(
            "/v1/orders",
            &[("authorization", &format!("Bearer {}", "z".repeat(4097)))],
            1_800_000_000,
        );
        assert!(matches!(
            plugin.on_upstream_request(&mut r_big, &mut targets),
            Action::Status(InternalStatus::Unauthorized)
        ));
    }

    async fn spawn_mock_redis(
        calls: Arc<AtomicUsize>,
        expected_key: String,
        body_json: String,
    ) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let calls = Arc::clone(&calls);
                let expected = expected_key.clone();
                let payload = body_json.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    while let Ok(n) = sock.read(&mut buf).await {
                        if n == 0 {
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(25)).await;
                        calls.fetch_add(1, AtomicOrdering::SeqCst);
                        let req_str = String::from_utf8_lossy(&buf[..n]);
                        let resp = if req_str.contains(&expected) {
                            format!("${}\r\n{payload}\r\n", payload.len())
                        } else {
                            "$-1\r\n".to_string()
                        };
                        if sock.write_all(resp.as_bytes()).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        addr
    }

    #[tokio::test]
    async fn verify_external_key() {
        set_current_worker_lane(0);
        let raw_key = "sk-ext-redis-001";
        let hex64 = std::str::from_utf8(&encode_sha256_hex(raw_key.as_bytes()))
            .unwrap()
            .to_string();
        let calls = Arc::new(AtomicUsize::new(0));
        let addr = spawn_mock_redis(
            Arc::clone(&calls),
            format!("velda:api_keys:{hex64}"),
            r#"{"active":true,"inject_headers":{"x-tenant-id":"ext-acme"}}"#.to_string(),
        )
        .await;
        let etp = build_instance(&EtpEntryConfig {
            id: "redis-auth".to_string(),
            kind: EtpKind::Redis,
            security: EtpTransportSecurity::Plain,
            tls: None,
            pool: EtpPoolSettings {
                pool_size: 4,
                connect_timeout_ms: 1000,
                idle_timeout_ms: 30_000,
            },
            settings: json!({
                "mode": "standalone",
                "host": addr.ip().to_string(),
                "port": addr.port()
            }),
        })
        .unwrap();

        let cfg = PluginConfig {
            id: "api_key_auth".to_string(),
            kind: "api_key_auth".to_string(),
            config: json!({
                "mode": "external",
                "etp_id": "redis-auth",
                "header_name": "x-api-key",
                "hide_credentials": true,
                "cache_ttl_secs": 120,
                "negative_ttl_secs": 15,
                "key_prefix": "velda:api_keys"
            }),
        };
        let plugin = Arc::new(
            ApiKeyAuthPlugin::from_config(&cfg)
                .unwrap()
                .with_etp(&etp)
                .unwrap(),
        );
        let plugins: Vec<Arc<dyn PreUpstreamPlugin>> = vec![plugin.clone()];

        let mut futs = Vec::new();
        for _ in 0..8 {
            let p_ref = plugins.clone();
            futs.push(tokio::spawn(async move {
                let mut req = make_req(
                    "/api/v1/data",
                    &[("x-api-key", raw_key)],
                    velda_core::clock::coarse_sec(),
                );
                let mut targets = 0u32;
                let action = run_pre_upstream_plugins_async(&p_ref, &mut req, &mut targets).await;
                (action, req)
            }));
        }
        for f in futs {
            let (action, req) = f.await.unwrap();
            assert!(matches!(action, Action::Continue));
            assert!(req.headers.get("x-api-key").is_none());
            assert_eq!(req.headers.get("x-tenant-id").unwrap(), "ext-acme");
        }
        assert_eq!(calls.load(AtomicOrdering::SeqCst), 1);

        let mut targets = 0u32;
        let mut req_hot = make_req(
            "/api/v1/data",
            &[("x-api-key", raw_key)],
            velda_core::clock::coarse_sec(),
        );
        assert!(matches!(
            plugin.try_on_upstream_request(&mut req_hot, &mut targets),
            Some(Action::Continue)
        ));
        assert_eq!(calls.load(AtomicOrdering::SeqCst), 1);

        let mut req_bad = make_req(
            "/api/v1/data",
            &[("x-api-key", "sk-unknown")],
            velda_core::clock::coarse_sec(),
        );
        assert!(matches!(
            run_pre_upstream_plugins_async(&plugins, &mut req_bad, &mut targets).await,
            Action::Status(InternalStatus::Unauthorized)
        ));
        assert_eq!(calls.load(AtomicOrdering::SeqCst), 2);

        let allow_cfg = PluginConfig {
            id: "api_key_auth".to_string(),
            kind: "api_key_auth".to_string(),
            config: json!({
                "mode": "external",
                "etp_id": "missing-etp",
                "header_name": "x-api-key",
                "fallback_behavior": "allow"
            }),
        };
        let allow_plugin: Arc<dyn PreUpstreamPlugin> =
            Arc::new(ApiKeyAuthPlugin::from_config(&allow_cfg).unwrap());
        let mut req_open = make_req(
            "/items",
            &[("x-api-key", "any-key")],
            velda_core::clock::coarse_sec(),
        );
        assert!(matches!(
            run_pre_upstream_plugins_async(&[allow_plugin], &mut req_open, &mut targets).await,
            Action::Continue
        ));
    }
}
