use super::*;
use std::{
    io::{Read, Write},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::Semaphore,
};
fn control(server: Arc<Server>, socket: std::net::TcpStream) -> Result<()> {
    socket.set_nonblocking(false)?;
    socket.set_read_timeout(Some(Duration::from_secs(30)))?;
    socket.set_write_timeout(Some(Duration::from_secs(10)))?;
    let peer = socket.peer_addr()?.ip().to_string();
    let mut stream =
        rustls::StreamOwned::new(rustls::ServerConnection::new(server.tls.clone())?, socket);
    loop {
        let mut len = [0; 4];
        stream.read_exact(&mut len)?;
        let n = u32::from_be_bytes(len) as usize;
        ensure!(n <= 65536, "frame too large");
        let mut buf = vec![0; n];
        stream.read_exact(&mut buf)?;
        let request: Value = serde_json::from_slice(&buf)?;
        let method = field(&request, "method")?;
        let params = request.get("params").unwrap_or(&request);
        let mut response = match server.rpc(method, params, &peer) {
            Ok(result) => json!({"result":result}),
            Err(e) => json!({"error":e.to_string()}),
        };
        if let Some(id) = request.get("id") {
            response["id"] = id.clone();
        }
        let bytes = serde_json::to_vec(&response)?;
        stream.write_all(&u32::try_from(bytes.len())?.to_be_bytes())?;
        stream.write_all(&bytes)?;
        stream.flush()?;
    }
}
async fn health(mut socket: TcpStream) -> Result<()> {
    let mut buf = Vec::new();
    while !buf.ends_with(b"\r\n\r\n") {
        ensure!(buf.len() < 8192, "too large");
        buf.push(socket.read_u8().await?);
    }
    let response = if buf.starts_with(b"GET /healthz HTTP/1.") {
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}"
    } else {
        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    };
    socket.write_all(response.as_bytes()).await?;
    Ok(())
}
pub async fn serve(server: Arc<Server>, bind: &str, health_bind: Option<&str>) -> Result<()> {
    let control_listener = TcpListener::bind(bind).await?;
    let relay_listener = TcpListener::bind(&server.relay_addr).await?;
    let http = match health_bind {
        Some(addr) => Some(TcpListener::bind(addr).await?),
        None => None,
    };
    let slots = Arc::new(Semaphore::new(128));
    tracing::info!(bind,relay=%server.relay_addr,fingerprint=%server.fingerprint,"server ready");
    loop {
        let s = server.clone();
        tokio::select! {
            conn = control_listener.accept() => {
                let socket = conn?.0.into_std()?;
                if let Ok(permit) = slots.clone().try_acquire_owned() {
                    tokio::task::spawn_blocking(move || {
                        let _slot = permit;
                        let _ = control(s, socket);
                    });
                }
            }
            conn = relay_listener.accept() => {
                tokio::spawn(relay::handle(s, conn?.0));
            }
            conn = async {
                match &http {
                    Some(listener) => listener.accept().await,
                    None => std::future::pending().await,
                }
            } => {
                tokio::spawn(tokio::time::timeout(Duration::from_secs(5), health(conn?.0)));
            }
        }
    }
}
