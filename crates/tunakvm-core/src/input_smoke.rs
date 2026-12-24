// Real QUIC and Android FFI client. The channel substitutes only the UI callback.
use super::*;
use tunakvm_android_ffi::client::{Client, ClientConfig, Command};
use tunakvm_protocol::capability::Codec;

#[test]
fn android_sink_needs_live_ui_even_when_quic_stays_online() -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (cert, key) = generate_identity()?;
    let (tablet, tablet_key) = generate_identity()?;
    let id = fingerprint(&tablet);
    let dir = std::env::temp_dir().join(format!("tuna-lease-{id}"));
    std::fs::create_dir(&dir)?;
    let result = rt.block_on(async {
        std::fs::write(dir.join("device.der"), &tablet)?;
        std::fs::write(dir.join("private.der"), tablet_key)?;
        std::fs::write(dir.join("host.der"), &cert)?;
        let bind = "127.0.0.1:0".parse()?;
        let ep = endpoint(bind, &cert, &key, &[tablet])?;
        let address = ep.local_addr()?;
        let mut cfg = make_config(address, bind, id.clone());
        cfg.identity_dir = dir.clone();
        cfg.trusted_peers[0].connect = false;
        let desktop = Arc::new(DummyDesktop::default());
        let app = App::new(
            fingerprint(&cert),
            desktop.clone(),
            cfg,
            true,
            watch::channel(false).0,
        );
        tokio::spawn(app.clone().network(ep));
        let (tx, mut rx) = mpsc::unbounded_channel();
        let client = Client::start(
            &rt,
            ClientConfig {
                identity_dir: dir.clone(),
                peer_certificate: dir.join("host.der"),
                address,
                codecs: vec![Codec::H264],
                width: 1920,
                height: 1080,
                auto_exit_secs: 0,
                input_sink: true,
                receive_input_only: true,
                alternatives: vec![],
            },
            Arc::new(|_, _, _| Ok(())),
            Arc::new(move |v| {
                let _ = tx.send(v);
            }),
            Arc::new(|_, _| Ok(())),
        )?;
        wait_until(|| app.is_peer_connected(&id)).await?;
        app.switch(&id)?;
        let next = |mut receiver: mpsc::UnboundedReceiver<Value>| async move {
            while let Some(event) = receiver.recv().await {
                if event["event"] == "remote.control" && event["payload"]["type"] == "input_probe" {
                    return (event, receiver);
                }
            }
            panic!("Android disconnected before receiving the probe")
        };
        let (probe, rest) = tokio::time::timeout(Duration::from_secs(1), next(rx)).await?;
        rx = rest;
        let session = probe["session"].as_u64().unwrap();
        let epoch = probe["payload"]["epoch"].as_u64().unwrap();
        let seq = probe["payload"]["seq"].as_u64().unwrap();
        client.control.try_send(Command::InputReply {
            session: session + 1,
            epoch,
            seq,
            fraction: -1.0,
        })?;
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(!desktop.forwarding.load(Ordering::Acquire));
        client.control.try_send(Command::InputReply {
            session,
            epoch,
            seq,
            fraction: -1.0,
        })?;
        wait_until(|| desktop.forwarding.load(Ordering::Acquire)).await?;
        app.send_packet(Packet::Motion { dx: 17, dy: -9 })?;
        tokio::time::timeout(Duration::from_secs(1), async {
            while let Some(event) = rx.recv().await {
                if event["payload"]["packet"]["dx"] == 17 {
                    assert_eq!(event["payload"]["epoch"], epoch);
                    return;
                }
            }
            panic!("no ordered Android motion")
        })
        .await?;
        // FFI continues exchanging heartbeats. A frozen UI cannot grant renewal.
        tokio::time::timeout(
            Duration::from_millis(950),
            wait_until(|| !desktop.forwarding.load(Ordering::Acquire)),
        )
        .await??;
        assert!(app.is_peer_connected(&id));
        assert_eq!(app.focus_target(), "local");
        assert_eq!(
            app.state.lock().unwrap().last_release,
            "input_lease_timeout"
        );
        client.stop();
        Ok::<_, anyhow::Error>(())
    });
    std::fs::remove_dir_all(dir)?;
    result
}
