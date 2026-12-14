pub mod ipc;

use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use crate::SyncError;
use crate::domain::{ai, container, etp, listener, plugin, route, upstream};

pub use ipc::{IpcNotifier, SyncNotification, notify_cycle_completed, send_notification};

fn io_with_path(op: &str, path: &Path, err: std::io::Error) -> SyncError {
    SyncError::Io(std::io::Error::new(
        err.kind(),
        format!("{op} '{}': {err}", path.display()),
    ))
}

pub(crate) fn write_atomic(target: &Path, content: &[u8]) -> Result<(), SyncError> {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| io_with_path("create_dir_all", parent, e))?;
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let tmp_path = parent.join(format!(".{file_name}.tmp.{}", std::process::id()));
    {
        let mut file = File::create(&tmp_path).map_err(|e| io_with_path("create", &tmp_path, e))?;
        file.write_all(content)
            .map_err(|e| io_with_path("write", &tmp_path, e))?;
        file.sync_all()
            .map_err(|e| io_with_path("sync", &tmp_path, e))?;
    }
    fs::rename(&tmp_path, target).map_err(|e| io_with_path("rename", target, e))?;
    Ok(())
}

pub(crate) fn persist_domain_artifacts(
    storage_dir: &Path,
    domain: &str,
    json_bytes: &[u8],
    bin_bytes: &[u8],
) -> Result<(), SyncError> {
    write_atomic(
        &storage_dir.join("config").join(format!("{domain}.json")),
        json_bytes,
    )?;
    write_atomic(
        &storage_dir.join("runtime").join(format!("{domain}.bin")),
        bin_bytes,
    )
}

pub(crate) fn load_lkg_listeners(storage_dir: &Path) -> Vec<listener::ListenerConfig> {
    let lkg = storage_dir.join("runtime/listeners.bin");
    fs::read(&lkg)
        .ok()
        .and_then(|bytes| listener::unpack_listeners_from_binary(&bytes).ok())
        .map(|(_, list)| list)
        .unwrap_or_default()
}

pub(crate) fn load_lkg_upstreams(storage_dir: &Path) -> Vec<upstream::UpstreamConfig> {
    let lkg = storage_dir.join("runtime/upstreams.bin");
    fs::read(&lkg)
        .ok()
        .and_then(|bytes| upstream::unpack_upstreams_from_binary(&bytes).ok())
        .map(|(_, list)| list)
        .unwrap_or_default()
}

pub(crate) fn load_lkg_routes(storage_dir: &Path) -> Vec<route::RouteConfig> {
    let lkg = storage_dir.join("runtime/routes.bin");
    fs::read(&lkg)
        .ok()
        .and_then(|bytes| route::unpack_routes_from_binary(&bytes).ok())
        .map(|(_, list)| list)
        .unwrap_or_default()
}

pub(crate) fn load_lkg_plugins(storage_dir: &Path) -> Vec<plugin::PluginConfig> {
    let lkg = storage_dir.join("runtime/plugins.bin");
    fs::read(&lkg)
        .ok()
        .and_then(|bytes| plugin::unpack_plugins_from_binary(&bytes).ok())
        .map(|(_, list)| list)
        .unwrap_or_default()
}

pub(crate) fn load_lkg_etps(storage_dir: &Path) -> Vec<etp::EtpSyncConfig> {
    let lkg = storage_dir.join("runtime/etp.bin");
    fs::read(&lkg)
        .ok()
        .and_then(|bytes| etp::unpack_etps(&bytes).ok())
        .map(|f| f.etps)
        .unwrap_or_default()
}

pub(crate) fn load_lkg_containers(storage_dir: &Path) -> Vec<container::ContainerSyncConfig> {
    let lkg = storage_dir.join("runtime/containers.bin");
    fs::read(&lkg)
        .ok()
        .and_then(|bytes| container::unpack_containers_from_binary(&bytes).ok())
        .map(|(_, list)| list)
        .unwrap_or_default()
}

pub(crate) fn load_lkg_ai(storage_dir: &Path) -> ai::AiGatewaySyncConfig {
    let lkg = storage_dir.join("runtime/ai.bin");
    fs::read(&lkg)
        .ok()
        .and_then(|bytes| ai::unpack_ai_from_binary(&bytes).ok())
        .map(|(_, cfg)| cfg)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn persist_and_write_atomic() {
        let tmp = tempdir().unwrap();
        persist_domain_artifacts(tmp.path(), "routes", b"{}", b"BIN").unwrap();
        assert_eq!(
            fs::read(tmp.path().join("config/routes.json")).unwrap(),
            b"{}"
        );
        assert_eq!(
            fs::read(tmp.path().join("runtime/routes.bin")).unwrap(),
            b"BIN"
        );
    }
}
