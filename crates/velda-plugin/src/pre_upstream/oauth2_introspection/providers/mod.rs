use std::fmt::Write as _;
use std::sync::OnceLock;
use std::time::Duration;

use base64::prelude::*;
use velda_core::HeaderKey;
use velda_etp::{EtpBackend, EtpInstance};

use super::cache::{ColdOutcome, IntrospectionCache};
use crate::error::PluginError;

mod auth0;
mod authelia;
mod cognito;
mod entra_id;
mod hydra;
mod keycloak;
mod oidc;
mod okta;
mod vault;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AuthMethod {
    Basic,
    Post,
    None,
}

impl AuthMethod {
    #[inline]
    pub(super) fn from_validated(s: &str) -> Self {
        match s {
            "client_secret_post" => Self::Post,
            "none" => Self::None,
            _ => Self::Basic,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct PrebakedClientAuth {
    basic_header_line: Option<Box<str>>,
    post_creds_suffix: Option<Box<str>>,
}

#[derive(Debug, Clone)]
pub(super) struct IntrospectionCallParams {
    pub path_override: Option<Box<str>>,
    pub client_id: Option<Box<str>>,
    pub client_secret: Option<Box<str>>,
    pub auth_method: AuthMethod,
    pub token_type_hint: Option<Box<str>>,
    pub request_timeout: Duration,
    pub prebaked_auth: OnceLock<PrebakedClientAuth>,
}

impl IntrospectionCallParams {
    #[inline(always)]
    fn prebaked_basic_header(&self) -> Option<&str> {
        self.prebaked_auth
            .get()
            .and_then(|a| a.basic_header_line.as_deref())
    }

    #[inline(always)]
    fn prebaked_post_suffix(&self) -> Option<&str> {
        self.prebaked_auth
            .get()
            .and_then(|a| a.post_creds_suffix.as_deref())
    }
}

pub(super) struct IntrospectionCall<'a> {
    pub backend: &'a EtpBackend,
    pub params: &'a IntrospectionCallParams,
    pub cache: &'a IntrospectionCache,
    pub claims_to_headers: &'a [(Box<str>, HeaderKey)],
    pub required_scopes: &'a [String],
    pub token: &'a str,
    pub fp: u128,
    pub target_lane: usize,
}

#[inline]
fn is_supported_oauth2_etp(backend: &EtpBackend) -> bool {
    matches!(
        backend,
        EtpBackend::Keycloak(_)
            | EtpBackend::Hydra(_)
            | EtpBackend::Authelia(_)
            | EtpBackend::Okta(_)
            | EtpBackend::Oidc(_)
            | EtpBackend::Auth0(_)
            | EtpBackend::EntraId(_)
            | EtpBackend::Cognito(_)
            | EtpBackend::Vault(_)
    )
}

pub(super) fn validate_attached_etp(
    plugin_id: &str,
    etp: &EtpInstance,
    params: &IntrospectionCallParams,
) -> Result<(), PluginError> {
    if !is_supported_oauth2_etp(&etp.backend) {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}' cannot attach unsupported ETP '{}' of kind '{}'",
            etp.id, etp.kind
        )));
    }

    if params.auth_method == AuthMethod::None {
        return Ok(());
    }

    let (etp_cid, etp_csec) = match &etp.backend {
        EtpBackend::Keycloak(p) => (
            p.config.client_id.as_deref(),
            p.config.client_secret.as_deref(),
        ),
        EtpBackend::Hydra(p) => (
            p.config.client_id.as_deref(),
            p.config.client_secret.as_deref(),
        ),
        EtpBackend::Authelia(p) => (
            p.config.client_id.as_deref(),
            p.config.client_secret.as_deref(),
        ),
        EtpBackend::Okta(p) => (
            p.config.client_id.as_deref(),
            p.config.client_secret.as_deref(),
        ),
        EtpBackend::Oidc(p) => (
            p.config.client_id.as_deref(),
            p.config.client_secret.as_deref(),
        ),
        EtpBackend::Auth0(p) => {
            if params.path_override.is_none() {
                return Ok(());
            }
            (
                p.config.client_id.as_deref(),
                p.config.client_secret.as_deref(),
            )
        }
        EtpBackend::EntraId(p) => {
            if params.path_override.is_none() {
                return Ok(());
            }
            (
                p.config.client_id.as_deref(),
                p.config.client_secret.as_deref(),
            )
        }
        EtpBackend::Cognito(p) => {
            if params.path_override.is_none() {
                return Ok(());
            }
            (
                p.config.client_id.as_deref(),
                p.config.client_secret.as_deref(),
            )
        }
        EtpBackend::Vault(_) => return Ok(()),
        _ => unreachable!(),
    };

    let eff_cid = params
        .client_id
        .as_deref()
        .or(etp_cid)
        .filter(|s| !s.trim().is_empty());
    let eff_csec = params
        .client_secret
        .as_deref()
        .or(etp_csec)
        .filter(|s| !s.trim().is_empty());

    if eff_cid.is_none() || eff_csec.is_none() {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}' requires client_id and client_secret (in plugin config or ETP '{}') when auth_method != 'none'",
            etp.id
        )));
    }
    if let (Some(cid), Some(csec)) = (eff_cid, eff_csec) {
        let mut baked = PrebakedClientAuth::default();
        match params.auth_method {
            AuthMethod::Basic => {
                let b64 = BASE64_STANDARD.encode(format!("{cid}:{csec}").as_bytes());
                baked.basic_header_line = Some(format!("Authorization: Basic {b64}\r\n").into());
            }
            AuthMethod::Post => {
                let mut enc = String::with_capacity(28 + cid.len() * 2 + csec.len() * 2);
                enc.push_str("&client_id=");
                append_url_encoded(&mut enc, cid);
                enc.push_str("&client_secret=");
                append_url_encoded(&mut enc, csec);
                baked.post_creds_suffix = Some(enc.into());
            }
            AuthMethod::None => {}
        }
        let _ = params.prebaked_auth.set(baked);
    }
    Ok(())
}

fn append_url_encoded(out: &mut String, input: &str) {
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
}

pub(super) async fn execute(call: &IntrospectionCall<'_>) -> (Option<u64>, ColdOutcome) {
    match call.backend {
        EtpBackend::Keycloak(pool) => keycloak::execute(pool, call).await,
        EtpBackend::Hydra(pool) => hydra::execute(pool, call).await,
        EtpBackend::Authelia(pool) => authelia::execute(pool, call).await,
        EtpBackend::Okta(pool) => okta::execute(pool, call).await,
        EtpBackend::Oidc(pool) => oidc::execute(pool, call).await,
        EtpBackend::Auth0(pool) => auth0::execute(pool, call).await,
        EtpBackend::EntraId(pool) => entra_id::execute(pool, call).await,
        EtpBackend::Cognito(pool) => cognito::execute(pool, call).await,
        EtpBackend::Vault(pool) => vault::execute(pool, call).await,
        _ => (None, ColdOutcome::Unavailable),
    }
}

pub(super) async fn revalidate(call: &IntrospectionCall<'_>) {
    match call.backend {
        EtpBackend::Keycloak(pool) => keycloak::revalidate(pool, call).await,
        EtpBackend::Hydra(pool) => hydra::revalidate(pool, call).await,
        EtpBackend::Authelia(pool) => authelia::revalidate(pool, call).await,
        EtpBackend::Okta(pool) => okta::revalidate(pool, call).await,
        EtpBackend::Oidc(pool) => oidc::revalidate(pool, call).await,
        EtpBackend::Auth0(pool) => auth0::revalidate(pool, call).await,
        EtpBackend::EntraId(pool) => entra_id::revalidate(pool, call).await,
        EtpBackend::Cognito(pool) => cognito::revalidate(pool, call).await,
        EtpBackend::Vault(pool) => vault::revalidate(pool, call).await,
        _ => call
            .cache
            .finish_revalidation_on_lane(call.target_lane, call.fp),
    }
}
