use crate::traits::{LocalIo, LocalListener};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
pub fn path() -> PathBuf {
    std::env::var_os("TUNAKVM_SOCKET")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("XDG_RUNTIME_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    std::env::temp_dir().join(format!("tunakvm-{}", unsafe { getuid() }))
                })
                .join("tunakvm-daemon.sock")
        })
}
unsafe extern "C" {
    fn getuid() -> u32;
}
pub struct UnixListener {
    inner: tokio::net::UnixListener,
    path: PathBuf,
}
impl UnixListener {
    pub fn bind(path: &Path) -> Result<Self> {
        use std::os::unix::fs::PermissionsExt;
        let parent = path.parent().context("socket parent missing")?;
        if !parent.exists() {
            std::fs::create_dir_all(parent)?;
            std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))?;
        }
        if path.exists() {
            anyhow::bail!(
                "IPC socket already exists; refusing to replace another daemon: {}",
                path.display()
            );
        }
        let inner = tokio::net::UnixListener::bind(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        Ok(Self {
            inner,
            path: path.into(),
        })
    }
}
impl LocalListener for UnixListener {
    fn accept(
        &mut self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Box<dyn LocalIo>>> + Send + '_>>
    {
        Box::pin(async move {
            let (io, _) = self.inner.accept().await?;
            Ok(Box::new(io) as Box<dyn LocalIo>)
        })
    }
}
impl Drop for UnixListener {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}
pub async fn client() -> Result<tokio::net::UnixStream> {
    Ok(tokio::net::UnixStream::connect(path()).await?)
}
