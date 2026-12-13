//! Windows named pipe and POSIX Unix socket JSON-RPC 2.0 client matching `crates/tunakvm-core/src/ipc.rs`
//! and `crates/tunakvm-protocol/src/transport.rs`.
//!
//! Frame format: `u32 little-endian` byte length + UTF-8 JSON (max 256 KiB).
//! Pipe path: `\\.\pipe\tunakvm-daemon` (current-user SID DACL, local only).

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(windows)]
pub const DAEMON_PIPE: &str = r"\\.\pipe\tunakvm-daemon";
pub const MAX_FRAME: usize = 256 * 1024;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub async fn call_rpc(method: &str, params: Value) -> Result<Value> {
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    #[cfg(windows)]
    use tokio::net::windows::named_pipe::ClientOptions;

    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let request = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": if params.is_object() { params } else { json!({}) }
    });

    let payload = serde_json::to_vec(&request)?;
    if payload.len() > MAX_FRAME {
        bail!("JSON-RPC request exceeds 256 KiB frame limit");
    }

    // Retry briefly on ERROR_PIPE_BUSY (231), matching crates/tunakvm-platform/src/windows/ipc.rs
    #[cfg(windows)]
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    #[cfg(windows)]
    let mut pipe = loop {
        match ClientOptions::new().open(DAEMON_PIPE) {
            Ok(p) => break p,
            Err(e) if e.raw_os_error() == Some(231) && tokio::time::Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Err(e) => {
                return Err(anyhow::Error::new(e))
                    .with_context(|| format!("failed to open Named Pipe {DAEMON_PIPE}"));
            }
        }
    };

    #[cfg(unix)]
    let mut pipe = tokio::time::timeout(Duration::from_secs(2), connect_unix()).await??;

    tokio::time::timeout(Duration::from_secs(30), async {
        pipe.write_u32_le(payload.len() as u32).await?;
        pipe.write_all(&payload).await?;
        pipe.flush().await?;

        let len = pipe.read_u32_le().await? as usize;
        if len == 0 || len > MAX_FRAME {
            bail!("invalid JSON-RPC response frame length: {len}");
        }
        let mut buf = vec![0u8; len];
        pipe.read_exact(&mut buf).await?;

        let reply: Value = serde_json::from_slice(&buf)?;
        anyhow::ensure!(
            reply["jsonrpc"] == "2.0" && reply["id"] == id,
            "unexpected IPC response"
        );
        if let Some(err) = reply.get("error") {
            let code = err["code"].as_i64().unwrap_or(-32000);
            let message = err["message"]
                .as_str()
                .unwrap_or("unknown daemon RPC error");
            bail!("RPC[{code}]: {message}");
        }
        Ok(reply.get("result").cloned().unwrap_or(Value::Null))
    })
    .await
    .context("JSON-RPC request timed out after 30s")?
}

#[cfg(unix)]
async fn connect_unix() -> Result<tokio::net::UnixStream> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    use std::path::PathBuf;
    extern "C" {
        fn getuid() -> u32;
    }
    let uid = unsafe { getuid() };
    let path = std::env::var_os("TUNAKVM_SOCKET")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            #[cfg(target_os = "macos")]
            {
                if let Some(home) = std::env::var_os("HOME") {
                    return PathBuf::from(home)
                        .join("Library/Application Support/TunaKVM/run/daemon.sock");
                }
            }
            std::env::var_os("XDG_RUNTIME_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| std::env::temp_dir().join(format!("tunakvm-{uid}")))
                .join("tunakvm-daemon.sock")
        });
    let parent = path
        .parent()
        .context("missing IPC directory")?
        .symlink_metadata()?;
    let socket = path.symlink_metadata()?;
    anyhow::ensure!(
        parent.is_dir() && parent.uid() == uid && parent.mode() & 0o022 == 0,
        "untrusted IPC directory"
    );
    anyhow::ensure!(
        socket.file_type().is_socket() && socket.uid() == uid && socket.mode() & 0o077 == 0,
        "untrusted IPC socket"
    );
    let stream = tokio::net::UnixStream::connect(path).await?;
    anyhow::ensure!(stream.peer_cred()?.uid() == uid, "unexpected daemon user");
    Ok(stream)
}

pub async fn probe_daemon() -> bool {
    call_rpc("status", json!({})).await.is_ok()
}
