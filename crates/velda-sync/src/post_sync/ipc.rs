use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use tokio::net::UnixStream;

use crate::SyncError;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncNotification {
    #[serde(default)]
    pub manifest_revision: Option<u64>,
    #[serde(default)]
    pub bin_path: String,
    #[serde(default)]
    pub changed_domains: Vec<String>,
    #[serde(default)]
    pub domain_revisions: HashMap<String, u64>,
    #[serde(default)]
    pub domain_bins: HashMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct IpcNotifier {
    pub socket_path: PathBuf,
}

impl IpcNotifier {
    pub fn new(socket_path: impl Into<PathBuf>) -> Self {
        Self {
            socket_path: socket_path.into(),
        }
    }

    pub async fn notify(&self, notif: &SyncNotification) -> Result<(), SyncError> {
        send_notification(&self.socket_path, notif).await
    }
}

pub async fn notify_cycle_completed(
    notifier: &IpcNotifier,
    manifest_revision: Option<u64>,
    bin_path: impl Into<String>,
    changed_domains: Vec<String>,
    domain_revisions: HashMap<String, u64>,
    domain_bins: HashMap<String, String>,
) -> Result<(), SyncError> {
    let notif = SyncNotification {
        manifest_revision,
        bin_path: bin_path.into(),
        changed_domains,
        domain_revisions,
        domain_bins,
    };
    notifier.notify(&notif).await
}

pub async fn send_notification(
    socket_path: &Path,
    notif: &SyncNotification,
) -> Result<(), SyncError> {
    if !socket_path.exists() {
        return Ok(());
    }

    let mut stream = UnixStream::connect(socket_path).await.map_err(|e| {
        SyncError::Notify(format!(
            "Socket connect error {}: {e}",
            socket_path.display()
        ))
    })?;

    let mut payload = serde_json::to_vec(notif).map_err(|e| SyncError::Notify(e.to_string()))?;
    payload.push(b'\n');

    stream.write_all(&payload).await?;
    stream.flush().await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    use tokio::io::AsyncReadExt;
    use tokio::net::UnixListener;

    #[tokio::test]
    async fn roundtrip() {
        let tmp = tempdir().unwrap();
        let socket_path = tmp.path().join("velda_test.sock");

        let listener = UnixListener::bind(&socket_path).unwrap();

        let notif = SyncNotification {
            manifest_revision: Some(42),
            bin_path: "/tmp/runtime/config.bin".into(),
            changed_domains: vec!["routes".into(), "upstreams".into()],
            domain_revisions: HashMap::from([("routes".into(), 42), ("upstreams".into(), 42)]),
            domain_bins: HashMap::from([("routes".into(), "/tmp/runtime/routes.bin".into())]),
        };

        let notifier = IpcNotifier::new(&socket_path);

        let notif_clone = notif.clone();
        let send_handle = tokio::spawn(async move {
            notifier.notify(&notif_clone).await.unwrap();
        });

        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buf = Vec::new();
        stream.read_to_end(&mut buf).await.unwrap();

        send_handle.await.unwrap();

        let received: SyncNotification = serde_json::from_slice(&buf).unwrap();
        assert_eq!(received, notif);
    }

    #[tokio::test]
    async fn missing_socket_noop() {
        let notifier = IpcNotifier::new("/tmp/non_existent_velda_test.sock");
        let notif = SyncNotification {
            manifest_revision: None,
            bin_path: "".into(),
            changed_domains: vec![],
            domain_revisions: HashMap::new(),
            domain_bins: HashMap::new(),
        };

        let res = notifier.notify(&notif).await;
        assert!(res.is_ok(), "Missing socket should be a safe no-op");
    }
}
