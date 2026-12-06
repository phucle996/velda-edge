use std::future::Future;
use std::pin::Pin;
use std::str::FromStr;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use http::header::{HeaderName, HeaderValue};
use velda_core::{Action, HeaderKey, InternalStatus, L7Request};
use velda_etp::{EtpBackend, EtpInstance};

use super::cache::{CacheLookupKind, ColdOutcome, IntrospectionCache, MAX_OAUTH2_TOKEN_BYTES};
use super::inflight::{InFlightCoordinator, revalidate_on_shadow};
use super::providers::{AuthMethod, IntrospectionCallParams, validate_attached_etp};
use super::validation::Oauth2IntrospectionConfig;
use crate::capability::{AccessLevel, Direction, PluginCapability, SupportedProtocols};
use crate::config::PluginConfig;
use crate::error::PluginError;
use crate::pre_upstream::PreUpstreamPlugin;

const KEY_COOKIE: HeaderKey = HeaderKey::from_static("cookie");
const WWW_AUTH_MISSING: HeaderValue = HeaderValue::from_static("Bearer realm=\"velda-edge\"");
const WWW_AUTH_INVALID: HeaderValue = HeaderValue::from_static("Bearer error=\"invalid_token\"");
const WWW_AUTH_SCOPE: HeaderValue = HeaderValue::from_static("Bearer error=\"insufficient_scope\"");

#[repr(C, align(64))]
pub struct Oauth2IntrospectionPlugin {
    cache: Arc<IntrospectionCache>,
    in_flight: Arc<InFlightCoordinator>,
    attached_etp: OnceLock<EtpBackend>,
    call_params: Arc<IntrospectionCallParams>,
    fail_open: bool,
    hide_credentials: bool,
    token_headers: Box<[HeaderKey]>,
    token_cookies: Box<[Box<str>]>,
    token_query_params: Box<[Box<str>]>,
    claims_to_headers: Arc<[(Box<str>, HeaderKey)]>,
    required_scopes: Arc<[String]>,
    etp_id: Box<str>,
    id: String,
}

impl Oauth2IntrospectionPlugin {
    pub fn new(
        id: impl Into<String>,
        config: Oauth2IntrospectionConfig,
    ) -> Result<Self, PluginError> {
        let id_str = id.into();

        let mut token_headers = Vec::with_capacity(config.token_headers.len());
        for h in &config.token_headers {
            let hname = HeaderName::from_str(h).map_err(|e| {
                PluginError::Config(format!(
                    "Invalid token_header '{h}' for plugin '{id_str}': {e}"
                ))
            })?;
            token_headers.push(HeaderKey::from_name(hname));
        }

        let mut claims_to_headers = Vec::with_capacity(config.claims_to_headers.len());
        for mapping in &config.claims_to_headers {
            let hname = HeaderName::from_str(&mapping.header).map_err(|e| {
                PluginError::Config(format!(
                    "Invalid target header '{}' in claims_to_headers for plugin '{id_str}': {e}",
                    mapping.header
                ))
            })?;
            claims_to_headers.push((
                mapping.claim.clone().into_boxed_str(),
                HeaderKey::from_name(hname),
            ));
        }

        let call_params = Arc::new(IntrospectionCallParams {
            path_override: config
                .path
                .as_deref()
                .map(|s| s.to_string().into_boxed_str()),
            client_id: config
                .client_id
                .as_deref()
                .map(|s| s.to_string().into_boxed_str()),
            client_secret: config
                .client_secret
                .as_deref()
                .map(|s| s.to_string().into_boxed_str()),
            auth_method: AuthMethod::from_validated(&config.auth_method),
            token_type_hint: if config.token_type_hint == "none" {
                None
            } else {
                Some(config.token_type_hint.clone().into_boxed_str())
            },
            request_timeout: Duration::from_millis(config.request_timeout_ms),
            prebaked_auth: OnceLock::new(),
        });

        let cache = Arc::new(IntrospectionCache::new(
            config.cache_ttl_seconds,
            config.negative_cache_ttl_seconds,
        ));

        Ok(Self {
            cache,
            in_flight: Arc::new(InFlightCoordinator::new()),
            attached_etp: OnceLock::new(),
            call_params,
            fail_open: config.fallback_behavior == "allow",
            hide_credentials: config.hide_credentials,
            token_headers: token_headers.into_boxed_slice(),
            token_cookies: config
                .token_cookies
                .iter()
                .map(|s| s.clone().into_boxed_str())
                .collect::<Vec<_>>()
                .into_boxed_slice(),
            token_query_params: config
                .token_query_params
                .iter()
                .map(|s| s.clone().into_boxed_str())
                .collect::<Vec<_>>()
                .into_boxed_slice(),
            claims_to_headers: Arc::from(claims_to_headers.into_boxed_slice()),
            required_scopes: Arc::from(config.required_scopes.into_boxed_slice()),
            etp_id: config.etp_id.into_boxed_str(),
            id: id_str,
        })
    }

    #[cfg(test)]
    fn with_etp(self, instance: &EtpInstance) -> Result<Self, PluginError> {
        self.attach_etp(instance)?;
        Ok(self)
    }

    pub fn from_config(config: &PluginConfig) -> Result<Self, PluginError> {
        let cfg =
            super::validation::validate_oauth2_introspection_config(&config.id, &config.config)?;
        Self::new(&config.id, cfg)
    }

    #[cold]
    #[inline(never)]
    fn reject_missing_token(req: &mut L7Request) -> Action {
        req.headers
            .insert_bypass(http::header::WWW_AUTHENTICATE, WWW_AUTH_MISSING);
        Action::Status(InternalStatus::Unauthorized)
    }

    #[cold]
    #[inline(never)]
    fn reject_invalid_token(req: &mut L7Request) -> Action {
        req.headers
            .insert_bypass(http::header::WWW_AUTHENTICATE, WWW_AUTH_INVALID);
        Action::Status(InternalStatus::Unauthorized)
    }

    #[cold]
    #[inline(never)]
    fn reject_insufficient_scope(req: &mut L7Request) -> Action {
        req.headers
            .insert_bypass(http::header::WWW_AUTHENTICATE, WWW_AUTH_SCOPE);
        Action::Status(InternalStatus::Forbidden)
    }

    #[inline]
    fn extract_token<'r, 's>(
        &'s self,
        req: &'r L7Request,
    ) -> Option<(&'r str, Option<&'s HeaderKey>)> {
        for key in &self.token_headers {
            for val in req.headers.get_all_prehashed(key) {
                let Ok(s) = val.to_str() else {
                    continue;
                };
                let trimmed = s.trim_ascii();
                if trimmed.is_empty() {
                    continue;
                }
                if trimmed
                    .as_bytes()
                    .get(..7)
                    .is_some_and(|p| p.eq_ignore_ascii_case(b"bearer "))
                    && let Some(rest) = trimmed.get(7..)
                {
                    let token = rest.trim_ascii();
                    if !token.is_empty() {
                        return Some((token, Some(key)));
                    }
                } else {
                    return Some((trimmed, Some(key)));
                }
            }
        }

        if !self.token_cookies.is_empty() {
            for val in req.headers.get_all_prehashed(&KEY_COOKIE) {
                let Ok(cookie_str) = val.to_str() else {
                    continue;
                };
                for target_cookie in &self.token_cookies {
                    for pair in cookie_str.split(';') {
                        if let Some((k, v)) = pair.trim_ascii().split_once('=')
                            && k.trim_ascii() == target_cookie.as_ref()
                        {
                            let token = v.trim_ascii();
                            if !token.is_empty() {
                                return Some((token, None));
                            }
                        }
                    }
                }
            }
        }

        if !self.token_query_params.is_empty()
            && let Some(query_str) = req.uri.query()
        {
            for target_param in &self.token_query_params {
                for pair in query_str.split('&') {
                    if let Some((k, v)) = pair.split_once('=')
                        && k == target_param.as_ref()
                    {
                        let token = v.trim_ascii();
                        if !token.is_empty() {
                            return Some((token, None));
                        }
                    }
                }
            }
        }

        None
    }

    #[inline]
    fn apply_allow(
        &self,
        req: &mut L7Request,
        matched_header: Option<&HeaderKey>,
        headers: Option<&Arc<[(HeaderKey, HeaderValue)]>>,
    ) -> Action {
        if self.hide_credentials
            && let Some(key) = matched_header
        {
            req.headers.remove(&key.name);
        }
        if let Some(pairs) = headers {
            req.headers.reserve(pairs.len());
            for (key, val) in pairs.iter() {
                req.headers.insert_prehashed(key, val.clone());
            }
        }
        Action::Continue
    }

    fn dispatch_shadow_revalidation(&self, token: &str, fp: u128) {
        let Some(etp) = self.attached_etp.get().cloned() else {
            self.cache.finish_revalidation(fp);
            return;
        };
        let origin_lane = self.cache.current_lane_idx();
        let params = Arc::clone(&self.call_params);
        let cache = Arc::clone(&self.cache);
        let claims_to_headers = Arc::clone(&self.claims_to_headers);
        let required_scopes = Arc::clone(&self.required_scopes);
        let token_owned = token.to_string();

        let task = crate::Task {
            name: "oauth2_revalidate",
            task_weight: 1,
            fut: async move {
                revalidate_on_shadow(
                    &etp,
                    &params,
                    &cache,
                    &claims_to_headers,
                    &required_scopes,
                    &token_owned,
                    fp,
                    origin_lane,
                )
                .await;
            },
        };

        if crate::hook::try_dispatch_shadow(task).is_err() {
            self.cache.finish_revalidation_on_lane(origin_lane, fp);
        }
    }
}

impl PreUpstreamPlugin for Oauth2IntrospectionPlugin {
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
        Some(&self.etp_id)
    }

    fn attach_etp(&self, instance: &EtpInstance) -> Result<(), PluginError> {
        validate_attached_etp(&self.id, instance, &self.call_params)?;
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

    #[inline]
    fn try_on_upstream_request(&self, req: &mut L7Request, _targets: &mut u32) -> Option<Action> {
        self.cache.prefetch_control_l1();

        let (fp, matched_header) = {
            let Some((token, matched_header)) = self.extract_token(req) else {
                return Some(Self::reject_missing_token(req));
            };
            if token.len() > MAX_OAUTH2_TOKEN_BYTES {
                return Some(Self::reject_invalid_token(req));
            }
            if !self.cache.is_enabled() {
                return None;
            }
            (self.cache.token_to_u128(token), matched_header)
        };

        let now = req.ingress_time_sec();
        let status = self.cache.lookup_and_apply(fp, now, |pairs| {
            req.headers.reserve(pairs.len());
            for (key, val) in pairs {
                req.headers.insert_prehashed(key, val.clone());
            }
        });

        match status {
            CacheLookupKind::Hit => {
                if self.hide_credentials
                    && let Some(key) = matched_header
                {
                    req.headers.remove(&key.name);
                }
                Some(Action::Continue)
            }
            CacheLookupKind::Stale => {
                if self.cache.mark_revalidating(fp, now)
                    && let Some((token, _)) = self.extract_token(req)
                {
                    self.dispatch_shadow_revalidation(token, fp);
                }
                if self.hide_credentials
                    && let Some(key) = matched_header
                {
                    req.headers.remove(&key.name);
                }
                Some(Action::Continue)
            }
            CacheLookupKind::Forbidden => Some(Self::reject_insufficient_scope(req)),
            CacheLookupKind::Unauthorized => Some(Self::reject_invalid_token(req)),
            CacheLookupKind::Miss => None,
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

            let Some((token, matched_header)) = self.extract_token(req) else {
                return Self::reject_missing_token(req);
            };
            if token.len() > MAX_OAUTH2_TOKEN_BYTES {
                return Self::reject_invalid_token(req);
            }
            let fp = self.cache.token_to_u128(token);
            let token_owned = token.to_string();

            let Some(etp) = self.attached_etp.get() else {
                return if self.fail_open {
                    Action::Continue
                } else {
                    Action::Status(InternalStatus::UpstreamError)
                };
            };

            let outcome = self
                .in_flight
                .introspect_coalesced(
                    etp,
                    &self.call_params,
                    &self.cache,
                    &self.claims_to_headers,
                    &self.required_scopes,
                    &token_owned,
                    fp,
                )
                .await;

            match outcome {
                ColdOutcome::Allow(headers) => {
                    self.apply_allow(req, matched_header, headers.as_ref())
                }
                ColdOutcome::Forbidden => Self::reject_insufficient_scope(req),
                ColdOutcome::Unauthorized => Self::reject_invalid_token(req),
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
    use std::net::SocketAddr;
    use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use velda_core::{Body, HeaderWorkspace};
    use velda_etp::registry::build_instance;
    use velda_etp::{EtpEntryConfig, EtpKind, EtpPoolSettings, EtpTransportSecurity};

    async fn spawn_mock_idp(
        calls: Arc<AtomicUsize>,
        resp_fn: impl Fn(usize, &str) -> (u16, String) + Send + Sync + 'static,
        chunked: bool,
    ) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let resp_fn = Arc::new(resp_fn);

        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let calls = Arc::clone(&calls);
                let resp_fn = Arc::clone(&resp_fn);
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    while let Ok(n) = sock.read(&mut buf).await {
                        if n == 0 {
                            break;
                        }
                        let req_str = String::from_utf8_lossy(&buf[..n]);
                        let seq = calls.fetch_add(1, AtomicOrdering::SeqCst) + 1;
                        let (status, body) = resp_fn(seq, &req_str);
                        let reason = if status == 200 { "OK" } else { "Error" };
                        let wire = if chunked {
                            format!(
                                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: keep-alive\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n",
                                body.len()
                            )
                        } else {
                            format!(
                                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{body}",
                                body.len()
                            )
                        };
                        if sock.write_all(wire.as_bytes()).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });

        addr
    }

    fn make_etp(id: &str, kind: EtpKind, host: &str, port: u16) -> EtpInstance {
        build_instance(&EtpEntryConfig {
            id: id.into(),
            kind,
            security: EtpTransportSecurity::Plain,
            pool: EtpPoolSettings {
                pool_size: 2,
                connect_timeout_ms: 2000,
                idle_timeout_ms: 30_000,
            },
            tls: None,
            settings: serde_json::json!({ "host": host, "port": port }),
        })
        .unwrap()
    }

    fn base_config(
        etp_id: &str,
        path: Option<&str>,
        auth_method: &str,
        cache_ttl_seconds: u64,
    ) -> Oauth2IntrospectionConfig {
        serde_json::from_value(serde_json::json!({
            "etp_id": etp_id,
            "path": path,
            "client_id": if auth_method == "none" { serde_json::Value::Null } else { serde_json::json!("velda-gw") },
            "client_secret": if auth_method == "none" { serde_json::Value::Null } else { serde_json::json!("gw-secret-12345") },
            "auth_method": auth_method,
            "token_headers": ["x-access-token", "authorization"],
            "token_cookies": ["access_token"],
            "token_query_params": ["token"],
            "token_type_hint": "access_token",
            "cache_ttl_seconds": cache_ttl_seconds,
            "negative_cache_ttl_seconds": 10,
            "request_timeout_ms": 2000,
            "required_scopes": ["read"],
            "claims_to_headers": [{ "claim": "sub", "header": "x-user-id" }],
            "hide_credentials": true,
            "fallback_behavior": "reject"
        }))
        .unwrap()
    }

    fn bearer_req(token: &str) -> L7Request {
        let mut h = HeaderWorkspace::empty(4);
        h.insert(
            http::header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {token}")).unwrap(),
        );
        L7Request::new(
            Method::GET,
            Uri::from_static("/orders"),
            Version::HTTP_11,
            h,
            Body::Empty,
        )
    }

    #[tokio::test]
    async fn introspect_and_cache() {
        set_current_worker_lane(0);
        let calls = Arc::new(AtomicUsize::new(0));
        let addr = spawn_mock_idp(
            Arc::clone(&calls),
            |_seq, req| {
                assert!(req.contains("POST /realms/app/protocol/openid-connect/token/introspect"));
                assert!(req.contains("Authorization: Basic "));
                (
                    200,
                    r#"{"active":true,"sub":"usr_777","scope":"read orders","exp":2500000000}"#
                        .into(),
                )
            },
            true,
        )
        .await;

        let etp = make_etp(
            "kc-main",
            EtpKind::Keycloak,
            &addr.ip().to_string(),
            addr.port(),
        );
        let cfg = base_config(
            "kc-main",
            Some("/realms/app/protocol/openid-connect/token/introspect"),
            "client_secret_basic",
            300,
        );
        let plugin = Arc::new(
            Oauth2IntrospectionPlugin::new("oauth2", cfg)
                .unwrap()
                .with_etp(&etp)
                .unwrap(),
        );
        let chain: Vec<Arc<dyn PreUpstreamPlugin>> = vec![plugin];

        let mut req1 = bearer_req("tok_chunked_1");
        let mut up = 1;
        assert!(matches!(
            run_pre_upstream_plugins_async(&chain, &mut req1, &mut up).await,
            Action::Continue
        ));
        assert_eq!(calls.load(AtomicOrdering::SeqCst), 1);
        assert_eq!(req1.headers.get("x-user-id").unwrap(), "usr_777");
        assert!(req1.headers.get("authorization").is_none());

        let mut req2 = bearer_req("tok_chunked_1");
        assert!(matches!(
            chain[0].try_on_upstream_request(&mut req2, &mut up),
            Some(Action::Continue)
        ));
        assert_eq!(calls.load(AtomicOrdering::SeqCst), 1);
        assert_eq!(req2.headers.get("x-user-id").unwrap(), "usr_777");
    }

    #[tokio::test]
    async fn coalesce_cold_miss() {
        set_current_worker_lane(0);
        let calls = Arc::new(AtomicUsize::new(0));
        let addr = spawn_mock_idp(
            Arc::clone(&calls),
            |_seq, _req| {
                (
                    200,
                    r#"{"active":true,"sub":"sf_user","scope":"read","exp":2500000000}"#.into(),
                )
            },
            false,
        )
        .await;

        let etp = make_etp(
            "hydra-sf",
            EtpKind::Hydra,
            &addr.ip().to_string(),
            addr.port(),
        );
        let plugin = Arc::new(
            Oauth2IntrospectionPlugin::new("oauth2", base_config("hydra-sf", None, "none", 60))
                .unwrap()
                .with_etp(&etp)
                .unwrap(),
        );

        let mut futs = Vec::new();
        for _ in 0..16 {
            let p = Arc::clone(&plugin);
            futs.push(tokio::spawn(async move {
                let mut req = bearer_req("shared_cold_token");
                let mut up = 1;
                assert!(matches!(
                    p.on_upstream_request_async(&mut req, &mut up).await,
                    Action::Continue
                ));
                assert_eq!(req.headers.get("x-user-id").unwrap(), "sf_user");
            }));
        }
        for f in futs {
            f.await.unwrap();
        }
        assert!(calls.load(AtomicOrdering::SeqCst) <= 2);
    }

    #[tokio::test]
    async fn scope_and_fallback() {
        set_current_worker_lane(0);
        let calls = Arc::new(AtomicUsize::new(0));
        let addr = spawn_mock_idp(
            Arc::clone(&calls),
            |_seq, _req| {
                (
                    200,
                    r#"{"active":true,"sub":"viewer","scope":"profile","exp":2500000000}"#.into(),
                )
            },
            false,
        )
        .await;

        let etp = make_etp(
            "oidc-scope",
            EtpKind::Oidc,
            &addr.ip().to_string(),
            addr.port(),
        );
        let plugin = Oauth2IntrospectionPlugin::new(
            "oauth2",
            base_config("oidc-scope", None, "client_secret_basic", 60),
        )
        .unwrap()
        .with_etp(&etp)
        .unwrap();

        let mut up = 1;
        let mut req = bearer_req("low_scope_tok");
        assert!(matches!(
            plugin.on_upstream_request_async(&mut req, &mut up).await,
            Action::Status(InternalStatus::Forbidden)
        ));
        assert_eq!(
            req.headers.get("www-authenticate").unwrap(),
            "Bearer error=\"insufficient_scope\""
        );
        assert!(matches!(
            plugin.try_on_upstream_request(&mut bearer_req("low_scope_tok"), &mut up),
            Some(Action::Status(InternalStatus::Forbidden))
        ));
        assert_eq!(calls.load(AtomicOrdering::SeqCst), 1);

        let dead_etp = make_etp("dead-idp", EtpKind::Authelia, "127.0.0.1", 1);
        let dead_cfg = base_config("dead-idp", None, "client_secret_basic", 60);
        let fail_closed = Oauth2IntrospectionPlugin::new("oauth2-closed", dead_cfg.clone())
            .unwrap()
            .with_etp(&dead_etp)
            .unwrap();
        assert!(matches!(
            fail_closed
                .on_upstream_request_async(&mut bearer_req("tok"), &mut up)
                .await,
            Action::Status(InternalStatus::UpstreamError)
        ));

        let mut open_cfg = dead_cfg;
        open_cfg.fallback_behavior = "allow".into();
        let fail_open = Oauth2IntrospectionPlugin::new("oauth2-open", open_cfg)
            .unwrap()
            .with_etp(&dead_etp)
            .unwrap();
        assert!(matches!(
            fail_open
                .on_upstream_request_async(&mut bearer_req("tok"), &mut up)
                .await,
            Action::Continue
        ));
    }
}
