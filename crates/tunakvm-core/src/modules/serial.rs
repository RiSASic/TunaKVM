//! USB serial bridge. Only the local IPC user selects a physical port.
//! One peer per grant. No TCP listener or remote filesystem operations.
use crate::runtime::App;
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};
use tokio::sync::{mpsc, oneshot};

#[cfg(unix)]
mod port;
#[cfg(all(test, target_os = "linux"))]
pub(crate) use port::MOCK;
#[derive(Default)]
pub struct Serial {
    generation: u64,
    peer: String,
    state: String,
    output: Vec<u8>,
    sender: Option<mpsc::Sender<Vec<u8>>>,
    request: Option<oneshot::Sender<(quinn::SendStream, quinn::RecvStream)>>,
    task: Option<tokio::task::JoinHandle<()>>,
}
impl Drop for Serial {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort()
        }
    }
}
impl Serial {
    fn append(&mut self, b: &[u8]) {
        self.output.extend_from_slice(b);
        let excess = self.output.len().saturating_sub(16384);
        self.output.drain(..excess);
    }
    fn accept(&mut self, id: &str, tx: quinn::SendStream, rx: quinn::RecvStream) -> Result<()> {
        ensure!(
            self.peer == id && self.state == "waiting",
            "serial access denied"
        );
        self.request
            .take()
            .context("grant consumed")?
            .send((tx, rx))
            .map_err(|_| anyhow::anyhow!("grant expired"))
    }
}
impl App {
    fn serial_allowed(&self, id: &str) -> bool {
        self.sharing.allows(id, "usb")
            && self.server_allows(id, "local_only")
            && self.platform.sharing_ready()
            && self.is_peer_connected(id)
    }
    pub(crate) fn serial_request(
        &self,
        id: &str,
        tx: quinn::SendStream,
        rx: quinn::RecvStream,
    ) -> Result<()> {
        ensure!(self.serial_allowed(id), "USB sharing unavailable");
        self.usb.serial.lock().unwrap().accept(id, tx, rx)
    }
    pub(crate) fn serial_rpc(self: &Arc<Self>, method: &str, p: Value) -> Result<Value> {
        let peer = p["peer"].as_str().unwrap_or("").to_owned();
        if method == "usb.serial.ports" {
            #[cfg(unix)]
            {
                return Ok(json!(port::ports()?));
            }
            #[cfg(not(unix))]
            {
                return Ok(json!([]));
            }
        }
        if matches!(method, "usb.serial.share" | "usb.serial.connect") {
            ensure!(
                self.serial_allowed(&peer),
                "请确认两端直接配对、在线并允许 USB 共享"
            );
            let connection = self.peer_connection(&peer)?;
            let mut guard = self.usb.serial.lock().unwrap();
            ensure!(
                guard.task.as_ref().is_none_or(|t| t.is_finished()),
                "请先停止已有串口会话"
            );
            *guard = Serial::default();
            let generation = self.next_sequence();
            guard.generation = generation;
            guard.peer = peer.clone();
            let weak = Arc::downgrade(self);
            let state = self.usb.serial.clone();
            let io: std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send>> =
                if method == "usb.serial.share" {
                    #[cfg(not(unix))]
                    anyhow::bail!("此平台仅支持接收串口");
                    #[cfg(unix)]
                    {
                        let file = port::open(
                            p["port"].as_str().context("请选择串口")?,
                            p["baud"].as_u64().context("baud")?,
                        )?;
                        let (send, get) =
                            oneshot::channel::<(quinn::SendStream, quinn::RecvStream)>();
                        guard.request = Some(send);
                        guard.state = "waiting".into();
                        let s = state.clone();
                        Box::pin(async move {
                            let (mut tx, rx) =
                                tokio::time::timeout(Duration::from_secs(60), get).await??;
                            tx.write_all(b"OK").await?;
                            {
                                let mut g = s.lock().unwrap();
                                ensure!(g.generation == generation, "expired");
                                g.state = "sharing".into();
                            }
                            port::bridge(file, tx, rx).await
                        })
                    }
                } else {
                    let (sender, mut commands) = mpsc::channel::<Vec<u8>>(16);
                    guard.sender = Some(sender);
                    guard.state = "connecting".into();
                    let s = state.clone();
                    let c = connection.clone();
                    Box::pin(async move {
                        let (mut tx, mut rx) =
                            tokio::time::timeout(Duration::from_secs(5), async {
                                let (mut tx, mut rx) = c.open_bi().await?;
                                tunakvm_protocol::transport::write_frame(
                                    &mut tx,
                                    &json!({"channel":"usb-serial/1"}),
                                )
                                .await?;
                                let mut ack = [0; 2];
                                rx.read_exact(&mut ack).await?;
                                ensure!(&ack == b"OK", "serial denied");
                                Ok::<_, anyhow::Error>((tx, rx))
                            })
                            .await??;
                        {
                            let mut g = s.lock().unwrap();
                            ensure!(g.generation == generation, "expired");
                            g.state = "connected".into();
                        }
                        let mut buf = [0; 4096];
                        loop {
                            tokio::select! {
                                n=rx.read(&mut buf)=>match n?{Some(n)=>{let mut g=s.lock().unwrap();ensure!(g.generation==generation,"expired");g.append(&buf[..n]);},None=>return Ok(())},
                                cmd=commands.recv()=>match cmd{Some(b)=>tx.write_all(&b).await?,None=>return Ok(())}
                            }
                        }
                    })
                };
            let weak_state = Arc::downgrade(&state);
            guard.task = Some(tokio::spawn(async move {
                let check = async {
                    loop {
                        tokio::time::sleep(Duration::from_millis(200)).await;
                        if !weak.upgrade().is_some_and(|a| a.serial_allowed(&peer)) {
                            break;
                        }
                    }
                };
                let result = tokio::select! {
                    r=io=>r,
                    _=connection.closed()=>Ok(()),
                    _=check=>Ok(()),
                    _=tokio::time::sleep(Duration::from_secs(1800))=>Ok(()),
                };
                if let Some(state) = weak_state.upgrade() {
                    let mut g = state.lock().unwrap();
                    if g.generation != generation {
                        return;
                    }
                    g.state = if result.is_err() { "failed" } else { "closed" }.into();
                    g.request = None;
                    g.sender = None;
                }
            }));
            return Ok(json!(true));
        }
        let mut guard = self.usb.serial.lock().unwrap();
        match method {
            "usb.serial.stop" => {
                *guard = Serial::default();
                Ok(json!(true))
            }
            "usb.serial.status" => Ok(
                json!({"peer":guard.peer,"state":guard.state,"output":String::from_utf8_lossy(&guard.output)}),
            ),
            "usb.serial.write" => {
                let data = p["text"].as_str().context("text")?;
                ensure!(
                    guard.state == "connected"
                        && guard.peer == peer
                        && (1..=1024).contains(&data.len()),
                    "连接已改变或文本过长"
                );
                guard
                    .sender
                    .as_ref()
                    .context("closed")?
                    .try_send(data.as_bytes().to_vec())?;
                Ok(json!(true))
            }
            _ => anyhow::bail!("unknown serial command"),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_output() {
        let mut g = Serial::default();
        g.append(&[1; 16384]);
        g.append(b"abc");
        assert_eq!(g.output.len(), 16384);
        assert!(g.output.ends_with(b"abc"));
    }
}
