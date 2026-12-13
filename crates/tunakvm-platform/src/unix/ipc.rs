use crate::traits::{LocalIo, LocalListener};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
pub fn path() -> PathBuf {
    std::env::var_os("TUNAKVM_SOCKET")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            #[cfg(target_os = "macos")]
            if let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty()) {
                return PathBuf::from(home)
                    .join("Library/Application Support/TunaKVM/run/daemon.sock");
            }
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
    _lock: std::fs::File,
}
impl UnixListener {
    pub fn bind(path: &Path) -> Result<Self> {
        use std::os::unix::fs::PermissionsExt;
        let parent = path.parent().context("socket parent missing")?;
        if !parent.exists() {
            std::fs::create_dir_all(parent)?;
            std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))?;
        }
        use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
        let dir = parent.symlink_metadata()?;
        let uid = unsafe { getuid() };
        anyhow::ensure!(
            dir.is_dir() && dir.uid() == uid && dir.mode() & 0o022 == 0,
            "IPC directory must be private to its owner"
        );
        // Serialize stale socket recovery and keep the lock through Drop.
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .mode(0o600)
            .open(path.with_extension("sock.lock"))?;
        lock.try_lock()
            .context("IPC already owned by another daemon")?;
        if let Ok(meta) = path.symlink_metadata() {
            anyhow::ensure!(
                meta.file_type().is_socket() && meta.uid() == uid,
                "refusing to replace foreign or non-socket IPC path"
            );
            match std::os::unix::net::UnixStream::connect(path) {
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
                    std::fs::remove_file(path)?
                }
                _ => anyhow::bail!("IPC socket in use: {}", path.display()),
            }
        }
        let inner = tokio::net::UnixListener::bind(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        Ok(Self {
            inner,
            _lock: lock,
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

#[cfg(test)]
#[tokio::test]
async fn recover_stale_only() {
    let dir = std::env::temp_dir().join(format!("tk-ipc-test-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let path = dir.join("a.sock");
    std::fs::write(&path, b"keep").unwrap();
    assert!(UnixListener::bind(&path).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"keep");
    std::fs::remove_file(&path).unwrap();
    drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
    let live = UnixListener::bind(&path).unwrap();
    assert!(UnixListener::bind(&path).is_err());
    drop(live);
    assert!(!path.exists());
    std::fs::remove_file(path.with_extension("sock.lock")).unwrap();
    std::fs::remove_dir(dir).unwrap();
}
