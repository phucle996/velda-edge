use std::path::{Path, PathBuf};

use velda_sync::domain::ai::{self, AiGatewaySyncConfig};
use velda_sync::domain::container::{self, ContainerSyncConfig};
use velda_sync::domain::etp::{self, EtpSyncConfig};
use velda_sync::domain::listener::{self, ListenerConfig};
use velda_sync::domain::plugin::{self, PluginConfig};
use velda_sync::domain::route::{self, RouteConfig};
use velda_sync::domain::tls::{self, TlsConfig};
use velda_sync::domain::upstream::{self, UpstreamConfig};

use crate::error::EdgeError;

#[derive(Debug, Clone)]
pub struct EdgeConfig {
    pub storage_dir: PathBuf,
    pub socket_path: PathBuf,
}

impl Default for EdgeConfig {
    fn default() -> Self {
        let storage_dir = std::env::var("VELDA_STORAGE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/var/lib/velda"));

        let socket_path = std::env::var("VELDA_SOCKET_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/run/velda/edge.sock"));

        Self {
            storage_dir,
            socket_path,
        }
    }
}

impl EdgeConfig {
    pub fn new(storage_dir: impl Into<PathBuf>, socket_path: impl Into<PathBuf>) -> Self {
        Self {
            storage_dir: storage_dir.into(),
            socket_path: socket_path.into(),
        }
    }

    pub fn runtime_dir(&self) -> PathBuf {
        self.storage_dir.join("runtime")
    }
}

pub fn load_listeners(runtime_dir: &Path) -> Result<Vec<ListenerConfig>, EdgeError> {
    let path = runtime_dir.join("listeners.bin");
    if !path.exists() {
        return Ok(Vec::new());
    }
    let bytes = std::fs::read(&path)?;
    let (_header, listeners) = listener::unpack_listeners_from_binary(&bytes)?;
    Ok(listeners)
}

pub(crate) fn load_routes(runtime_dir: &Path) -> Result<Vec<RouteConfig>, EdgeError> {
    let path = runtime_dir.join("routes.bin");
    if !path.exists() {
        return Ok(Vec::new());
    }
    let bytes = std::fs::read(&path)?;
    let (_header, routes) = route::unpack_routes_from_binary(&bytes)?;
    Ok(routes)
}

pub(crate) fn load_upstreams(runtime_dir: &Path) -> Result<Vec<UpstreamConfig>, EdgeError> {
    let path = runtime_dir.join("upstreams.bin");
    if !path.exists() {
        return Ok(Vec::new());
    }
    let bytes = std::fs::read(&path)?;
    let (_header, upstreams) = upstream::unpack_upstreams_from_binary(&bytes)?;
    Ok(upstreams)
}

pub(crate) fn load_plugins(runtime_dir: &Path) -> Result<Vec<PluginConfig>, EdgeError> {
    let path = runtime_dir.join("plugins.bin");
    if !path.exists() {
        return Ok(Vec::new());
    }
    let bytes = std::fs::read(&path)?;
    let (_header, plugins) = plugin::unpack_plugins_from_binary(&bytes)?;
    Ok(plugins)
}

pub(crate) fn load_tls(runtime_dir: &Path) -> Result<Vec<TlsConfig>, EdgeError> {
    let path = runtime_dir.join("tls.bin");
    if !path.exists() {
        return Ok(Vec::new());
    }
    let bytes = std::fs::read(&path)?;
    let (_header, tls) = tls::unpack_tls_from_binary(&bytes)?;
    Ok(tls)
}

pub(crate) fn load_etps(runtime_dir: &Path) -> Result<Vec<EtpSyncConfig>, EdgeError> {
    let path = runtime_dir.join("etp.bin");
    if !path.exists() {
        return Ok(Vec::new());
    }
    let bytes = std::fs::read(&path)?;
    let file = etp::unpack_etps(&bytes)?;
    Ok(file.etps)
}

pub(crate) fn load_containers(runtime_dir: &Path) -> Result<Vec<ContainerSyncConfig>, EdgeError> {
    let path = runtime_dir.join("containers.bin");
    if !path.exists() {
        return Ok(Vec::new());
    }
    let bytes = std::fs::read(&path)?;
    let (_header, containers) = container::unpack_containers_from_binary(&bytes)?;
    Ok(containers)
}

pub(crate) fn load_ai(runtime_dir: &Path) -> Result<AiGatewaySyncConfig, EdgeError> {
    let path = runtime_dir.join("ai.bin");
    if !path.exists() {
        return Ok(AiGatewaySyncConfig::default());
    }
    let bytes = std::fs::read(&path)?;
    let (_header, ai) = ai::unpack_ai_from_binary(&bytes)?;
    Ok(ai)
}
