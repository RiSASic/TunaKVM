//! Untrusted LAN hints. Discovery never enrolls certificates or grants input access.
use anyhow::{ensure, Result};
use serde_json::{json, Value};
use std::{collections::BTreeMap, time::Duration};
pub const PORT: u16 = 24874;
pub async fn discover(target: std::net::SocketAddr, timeout_ms: u64) -> Result<Vec<Value>> {
    ensure!(
        (50..=5000).contains(&timeout_ms),
        "discovery timeout outside 50..5000ms"
    );
    let socket = tokio::net::UdpSocket::bind("0.0.0.0:0").await?;
    socket.set_broadcast(true)?;
    let nonce = super::pairing::random_code()?;
    let request = serde_json::to_vec(&json!({"protocol":"tunakvm-discovery/2","nonce":nonce}))?;
    socket.send_to(&request, target).await?;
    let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
    let mut buffer = [0; 4096];
    let mut found = BTreeMap::new();
    while let Ok(Ok((n, address))) =
        tokio::time::timeout_at(deadline, socket.recv_from(&mut buffer)).await
    {
        if let Ok(mut v) = serde_json::from_slice::<Value>(&buffer[..n]) {
            if v["protocol"] == "tunakvm-discovery/2"
                && v["nonce"] == nonce
                && v["node_id"].as_str().is_some_and(|s| s.len() == 64)
            {
                v["address"] = json!(address.ip().to_string());
                v["authenticated"] = json!(false);
                found.insert(v["node_id"].to_string(), v);
                if found.len() >= 64 {
                    break;
                }
            }
        }
    }
    Ok(found.into_values().collect())
}
pub async fn respond(
    node: String,
    port: u16,
    capabilities: Value,
    mut stop: tokio::sync::watch::Receiver<bool>,
) -> Result<()> {
    let socket = tokio::net::UdpSocket::bind((std::net::Ipv4Addr::UNSPECIFIED, PORT)).await?;
    let mut buffer = [0; 512];
    let mut last = std::collections::HashMap::new();
    loop {
        let (n, address) =
            tokio::select! {r=socket.recv_from(&mut buffer)=>r?,_=stop.changed()=>return Ok(())};
        let Ok(v) = serde_json::from_slice::<Value>(&buffer[..n]) else {
            continue;
        };
        if v["protocol"] != "tunakvm-discovery/2"
            || v["nonce"].as_str().is_none_or(|s| s.len() > 32)
        {
            continue;
        }
        let now = std::time::Instant::now();
        if last
            .get(&address.ip())
            .is_some_and(|t: &std::time::Instant| t.elapsed() < Duration::from_millis(200))
        {
            continue;
        }
        if last.len() > 128 {
            last.clear();
        }
        last.insert(address.ip(), now);
        let response = serde_json::to_vec(
            &json!({"protocol":"tunakvm-discovery/2","nonce":v["nonce"],"node_id":node,"port":port,"capabilities":capabilities}),
        )?;
        socket.send_to(&response, address).await?;
    }
}
