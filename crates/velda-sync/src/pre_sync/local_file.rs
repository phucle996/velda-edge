use std::fs;
use std::path::PathBuf;

use crate::SyncError;

#[derive(Debug, Clone)]
pub struct LocalFileProvider {
    config_dir: PathBuf,
}

impl LocalFileProvider {
    pub fn new(config_dir: impl Into<PathBuf>) -> Self {
        Self {
            config_dir: config_dir.into(),
        }
    }

    pub async fn read_file(&self, relative_path: &str) -> Result<Vec<u8>, SyncError> {
        let file_path = self.config_dir.join(relative_path);
        if !file_path.exists() {
            return Err(SyncError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("Configuration file not found: {}", file_path.display()),
            )));
        }

        let bytes = fs::read(&file_path)?;
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[tokio::test]
    async fn read_file() {
        let tmp = tempdir().unwrap();
        let file_path = tmp.path().join("test.txt");
        fs::write(&file_path, b"hello pure provider").unwrap();

        let provider = LocalFileProvider::new(tmp.path());
        assert_eq!(
            provider.read_file("test.txt").await.unwrap(),
            b"hello pure provider"
        );
        assert!(provider.read_file("nonexistent.json").await.is_err());
    }
}
