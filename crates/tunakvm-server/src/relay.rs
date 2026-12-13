use super::*;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    io::{copy_bidirectional, AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::oneshot,
    time::timeout,
};

struct Ticket {
    group: String,
    pair: [String; 2],
    hash: String,
    expires: Instant,
    waiting: Option<(String, oneshot::Sender<TcpStream>)>,
}
#[derive(Default)]
pub struct Tickets(Mutex<HashMap<String, Ticket>>);
impl Tickets {
    pub fn issue(&self, group: String, a: String, b: String) -> Result<(String, String)> {
        let id = random()?;
        let token = random()?;
        let mut map = self.0.lock().unwrap();
        map.retain(|_, t| t.expires > Instant::now());
        ensure!(map.len() < 8192, "relay busy");
        map.insert(
            id.clone(),
            Ticket {
                group,
                pair: [a, b],
                hash: digest(&token),
                expires: Instant::now() + Duration::from_secs(60),
                waiting: None,
            },
        );
        Ok((id, token))
    }
}
enum Side {
    First(oneshot::Receiver<TcpStream>),
    Second(oneshot::Sender<TcpStream>),
}
fn claim(server: &Server, id: &str, token: &str, device: &str) -> Result<Side> {
    server.transaction(false, |state| {
        let mut map = server.tickets.0.lock().unwrap();
        let t = map.get_mut(id).context("invalid ticket")?;
        ensure!(
            t.expires > Instant::now()
                && t.hash == digest(token)
                && t.pair.iter().any(|d| d == device),
            "access denied"
        );
        let group = state
            .groups
            .iter()
            .find(|g| g.group_id == t.group)
            .context("unknown group")?;
        for d in &t.pair {
            group.approved(d)?;
        }
        if let Some((other, _)) = &t.waiting {
            ensure!(other != device, "duplicate peer");
            return Ok(Side::Second(map.remove(id).unwrap().waiting.unwrap().1));
        }
        let (tx, rx) = oneshot::channel();
        t.waiting = Some((device.into(), tx));
        t.expires = t.expires.min(Instant::now() + Duration::from_secs(30));
        Ok(Side::First(rx))
    })
}
pub async fn handle(server: Arc<Server>, mut socket: TcpStream) -> Result<()> {
    let request = timeout(Duration::from_secs(5), async {
        let mut buf = vec![];
        loop {
            let b = socket.read_u8().await?;
            if b == b'\n' {
                break;
            }
            ensure!(buf.len() < 4096, "oversize handshake");
            buf.push(b);
        }
        Ok::<Value, anyhow::Error>(serde_json::from_slice(&buf)?)
    })
    .await??;
    let result = tokio::task::spawn_blocking(move || {
        claim(
            &server,
            field(&request, "session_id")?,
            field(&request, "relay_token")?,
            field(&request, "device_id")?,
        )
    })
    .await?;
    let Ok(side) = result else {
        socket.write_all(b"{\"ok\":false}\n").await?;
        return Ok(());
    };
    socket.write_all(b"{\"ok\":true}\n").await?;
    match side {
        Side::First(rx) => {
            let mut peer = timeout(Duration::from_secs(30), rx).await??;
            copy_bidirectional(&mut socket, &mut peer).await?;
        }
        Side::Second(tx) => {
            let _ = tx.send(socket);
        }
    }
    Ok(())
}

#[cfg(test)]
impl Tickets {
    pub fn expire_all(&self) {
        for t in self.0.lock().unwrap().values_mut() {
            t.expires = Instant::now();
        }
    }
}
