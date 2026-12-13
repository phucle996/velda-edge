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
    pub changed_domains: Vec<String>,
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
    changed_domains: Vec<String>,
) -> Result<(), SyncError> {
    let notif = SyncNotification {
        manifest_revision,
        changed_domains,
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
            changed_domains: vec!["routes".into(), "upstreams".into()],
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
            changed_domains: vec![],
        };

        let res = notifier.notify(&notif).await;
        assert!(res.is_ok(), "Missing socket should be a safe no-op");
    }
}
