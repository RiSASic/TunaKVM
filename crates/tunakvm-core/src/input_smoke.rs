// Real QUIC and Android FFI client. The channel substitutes only the UI callback.
use super::*;
use tunakvm_android_ffi::client::{Client, ClientConfig, Command};
use tunakvm_protocol::capability::Codec;

#[test]
fn android_sink_needs_live_ui_even_when_quic_stays_online() -> Result<()> {
    with_android(false)
}
#[test]
fn android_clipboard_and_audio_over_real_quic() -> Result<()> {
    with_android(true)
}
fn with_android(media: bool) -> Result<()> {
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
        let (data_tx, mut data_rx) = mpsc::unbounded_channel();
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
            Arc::new(move |mime, bytes| {
                data_tx.send((mime.to_owned(), bytes))?;
                Ok(())
            }),
        )?;
        wait_until(|| app.is_peer_connected(&id)).await?;
        if media {
            // Android preview travels on the same authenticated QUIC connection
            // as clipboard/audio but uses a separate low-priority stream.
            let jpeg = vec![255,216,255,1,2,3,255,217];
            tokio::time::timeout(Duration::from_secs(3), async {
                loop {
                    client.camera.send_replace(jpeg.clone());
                    tokio::time::sleep(Duration::from_millis(40)).await;
                    let reply=app.rpc("camera.take",json!({"peer":id})).await?;
                    if !reply["jpeg"].is_null() {
                        assert_eq!(reply["jpeg"],hex::encode(&jpeg));
                        break Ok::<_,anyhow::Error>(());
                    }
                }
            }).await??;
            use tunakvm_platform::services::{
                AudioFrame, ClipboardOffer, ClipboardService, ClipboardSnapshot, ReadAt,
            };
            struct Sink(mpsc::UnboundedSender<Vec<u8>>);
            impl ClipboardService for Sink {
                fn publish(&self, offer: ClipboardOffer, reader: Arc<dyn ReadAt>) -> Result<()> {
                    if let Some(file)=offer.files.first(){
                        assert_eq!(file.path,"test.bin");
                        self.0.send(reader.read_at(file.id, 300000, 4)?)?;
                        return Ok(());
                    }
                    let f = &offer.formats[0];
                    self.0.send(reader.read_at(f.id, 0, f.size as u32)?)?;
                    Ok(())
                }
                fn stop(&self) -> Result<()> {
                    Ok(())
                }
                fn clear_cache(&self) -> Result<()> {
                    Ok(())
                }
            }
            let (sink, mut received) = mpsc::unbounded_channel();
            assert!(app.clipboard.service.set(Arc::new(Sink(sink))).is_ok());
            let text = "中文🎵\r\n".repeat(512);
            let wide: Vec<u8> = text
                .encode_utf16()
                .chain(Some(0))
                .flat_map(u16::to_le_bytes)
                .collect();
            client
                .control
                .send(Command::Clipboard {
                    mime: "text/plain".into(),
                    bytes: text.as_bytes().to_vec(),
                })
                .await
                .unwrap();
            let timeout = Duration::from_secs(5);
            assert_eq!(
                tokio::time::timeout(timeout, received.recv())
                    .await?
                    .unwrap(),
                wide
            );
            let path=dir.join("test.bin");
            let mut bytes=vec![0u8;300000];
            bytes.extend(b"tail");
            std::fs::write(&path,&bytes)?;
            client.control.send(Command::File{name:"test.bin".into(),modified:std::fs::metadata(&path)?.modified()?,file:std::fs::File::open(path)?,size:bytes.len() as u64}).await.unwrap();
            assert_eq!(tokio::time::timeout(timeout,received.recv()).await?.unwrap(),b"tail");
            client
                .control
                .send(Command::Audio {
                    send: false,
                    receive: true,
                })
                .await
                .unwrap();
            tokio::time::timeout(timeout, async {
                let (mut ack, mut audio) = (false, false);
                while !(ack && audio) {
                    let event = rx.recv().await.unwrap();
                    ack |= event["event"] == "clipboard.applied";
                    audio |= event["event"] == "audio.settings";
                }
            })
            .await?;
            let (clips, clip_rx) = mpsc::channel(1);
            let exports = tokio::spawn(app.clone().clipboard_events(clip_rx));
            clips
                .send(ClipboardSnapshot {
                    roots: vec![],
                    formats: vec![("CF_UNICODETEXT".into(), wide)],
                })
                .await?;
            assert_eq!(
                tokio::time::timeout(timeout, data_rx.recv())
                    .await?
                    .unwrap(),
                ("text/plain".into(), text.into_bytes())
            );
            exports.abort();
            app.audio.settings.lock().unwrap().send_enabled = true;
            let (send, frames) = mpsc::channel(4);
            let task = tokio::spawn(app.clone().audio_events(frames));
            for (epoch, seq, level) in [(1, 30000, 0.), (2, 1, 0.5)] {
                send.send(AudioFrame {
                    stream: 1,
                    epoch,
                    seq,
                    timestamp_us: 1,
                    samples: vec![level; 480],
                })
                .await?;
                let (mime, pcm) = tokio::time::timeout(timeout, data_rx.recv())
                    .await?
                    .unwrap();
                assert!(mime.starts_with("audio/pcm"));
                assert_eq!(pcm.len(), 960);
                assert_eq!(pcm.iter().all(|x| *x == 0), level == 0.);
            }
            task.abort();
            client.stop();
            return Ok(());
        }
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
