// Run with TUNAKVM_SERVER pointing at a built server binary.
use super::*;
use std::process::{Child, Command, Stdio};

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test]
#[ignore = "requires TUNAKVM_SERVER binary"]
async fn pinned_server_outage_preserves_quic() -> Result<()> {
    let bin = std::env::var("TUNAKVM_SERVER")?;
    let dir = std::env::temp_dir().join(tunakvm_protocol::group::generate_group_id()?);
    std::fs::create_dir(&dir)?;
    let init = Command::new(&bin)
        .arg("init")
        .arg("--data-dir")
        .arg(&dir)
        .args(["--group-name", "test"])
        .output()?;
    assert!(init.status.success());
    let data: Value = serde_json::from_slice(&init.stdout)?;
    let addr = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?;
    let start = || -> Result<Process> {
        Ok(Process(
            Command::new(&bin)
                .args(["serve", "--data-dir"])
                .arg(&dir)
                .args(["--bind", &addr.to_string(), "--relay-bind", "127.0.0.1:0"])
                .stdout(Stdio::null())
                .spawn()?,
        ))
    };
    let child = start()?;
    wait_until(|| std::net::TcpStream::connect(addr).is_ok()).await?;
    let make = |name: &str| -> Result<_> {
        let (cert, key) = generate_identity()?;
        let ep = endpoint("127.0.0.1:0".parse()?, &cert, &key, &[])?;
        let mut cfg = make_config(ep.local_addr()?, addr, String::new());
        cfg.trusted_peers.clear();
        cfg.identity_dir = dir.join(name);
        std::fs::create_dir(&cfg.identity_dir)?;
        std::fs::write(cfg.identity_dir.join("device.der"), &cert)?;
        let app = App::new(
            fingerprint(&cert),
            Arc::new(DummyDesktop::default()),
            cfg,
            true,
            watch::channel(false).0,
        );
        app.attach_endpoint_identity(ep.clone(), cert, key);
        tokio::spawn(app.clone().network(ep.clone()));
        Ok((app, ep))
    };
    let (a, ea) = make("a")?;
    let (b, eb) = make("b")?;
    for (name, app) in [("a", &a), ("b", &b)] {
        let mut p = json!({"server_addr":addr,"join_key":data["join_key"],"device_name":name,"fingerprint":"0".repeat(64)});
        assert!(app.rpc("group.server.join", p.clone()).await.is_err());
        p["fingerprint"] = data["server_fingerprint"].clone();
        let status = app.rpc("group.server.join", p).await?;
        assert_eq!(status["connected"], true);
        assert!(status.get("session_token").is_none());
        let stored = std::fs::read_to_string(app.config.identity_dir.join("group-server.sealed"))?;
        assert!(!stored.contains(data["join_key"].as_str().unwrap()));
    }
    wait_until(|| a.is_trusted_peer(&b.node_id) && b.is_trusted_peer(&a.node_id)).await?;
    let dial = a
        .endpoint_ctx
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .endpoint
        .clone();
    let conn = crate::endpoints::dial_pinned(&dial, eb.local_addr()?, &b.node_id).await?;
    let id = conn.stable_id();
    tokio::spawn(a.clone().connection(conn, true));
    wait_until(|| a.is_peer_connected(&b.node_id)).await?;
    assert_eq!(a.status()?["peers"][0]["device_name"], "b");
    drop(child);
    wait_until(|| a.server.status()["connected"] == false).await?;
    assert_eq!(a.peer_connection(&b.node_id)?.stable_id(), id);
    let child = start()?;
    wait_until(|| a.server.status()["connected"] == true).await?;
    assert_eq!(a.peer_connection(&b.node_id)?.stable_id(), id);
    for app in [&a, &b] {
        let res = app.rpc("group.server.disconnect", json!({})).await?;
        assert_eq!(res["connected"], false);
        assert!(app.config.identity_dir.join("device.der").exists());
        let _ = app.shutdown.send(true);
    }
    ea.close(0u32.into(), b"done");
    eb.close(0u32.into(), b"done");
    drop(child);
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
