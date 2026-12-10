//! Real Windows Named Pipe JSON-RPC 2.0 client matching `crates/tunakvm-core/src/ipc.rs`
//! and `crates/tunakvm-protocol/src/transport.rs`.
//!
//! Frame format: `u32 little-endian` byte length + UTF-8 JSON (max 256 KiB).
//! Pipe path: `\\.\pipe\tunakvm-daemon` (current-user SID DACL, local only).

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};

pub const DAEMON_PIPE: &str = r"\\.\pipe\tunakvm-daemon";
pub const MAX_FRAME: usize = 256 * 1024;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

#[cfg(windows)]
pub async fn call_rpc(method: &str, params: Value) -> Result<Value> {
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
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
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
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

#[cfg(not(windows))]
pub async fn call_rpc(method: &str, _params: Value) -> Result<Value> {
    let _ = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let _ = json!({ "pipe": DAEMON_PIPE, "max_frame": MAX_FRAME });
    bail!(
        "Named Pipe IPC ({DAEMON_PIPE}) is only available on Windows; method `{method}` requires Windows or Mock mode"
    )
}

pub async fn probe_daemon() -> bool {
    call_rpc("status", json!({})).await.is_ok()
}
