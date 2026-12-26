use anyhow::{Context, Result};
use std::{path::Path, time::Duration};
use tunakvm_platform::traits::Desktop;
pub fn main() -> Result<()> {
    unsafe {
        umask(0o077);
    }
    let mut args = std::env::args().skip(1);
    let (mut config, mut seconds, mut test) = (None, None, false);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--config" => config = Some(args.next().context("config path required")?),
            "--auto-exit-secs" => {
                seconds = Some(args.next().context("lifetime required")?.parse::<u64>()?)
            }
            "--enable-test-rpc" => test = true,
            _ => anyhow::bail!("unknown option {a}"),
        }
    }
    if let Some(s) = seconds {
        anyhow::ensure!((1..=3600).contains(&s), "invalid lifetime");
    }
    std::env::set_var(
        "TUNAKVM_AUTO_EXIT_SECS",
        seconds.unwrap_or(86400).to_string(),
    );
    let config =
        tunakvm_core::config::Config::load(Path::new(&config.context("--config required")?))?;
    tracing_subscriber::fmt()
        .json()
        .with_max_level(tracing::Level::INFO)
        .init();
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(3)
        .enable_all()
        .build()?
        .block_on(run(config, seconds, test))
}
unsafe extern "C" {
    fn umask(mask: u32) -> u32;
}
async fn run(config: tunakvm_core::config::Config, seconds: Option<u64>, test: bool) -> Result<()> {
    use tunakvm_platform::unix::ipc;
    use tunakvm_protocol::transport::{read_frame, write_frame};
    let path = ipc::path();
    let probe = async {
        let mut io = tokio::net::UnixStream::connect(&path).await?;
        let request = serde_json::json!({"jsonrpc":"2.0","id":1,"method":"status","params":{}});
        write_frame(&mut io, &request).await?;
        let reply: serde_json::Value = read_frame(&mut io).await?;
        Ok::<_, anyhow::Error>(reply["id"] == 1 && reply["result"].is_object())
    };
    if let Ok(Ok(true)) = tokio::time::timeout(Duration::from_secs(1), probe).await {
        anyhow::bail!("TunaKVM daemon already running at {}", path.display());
    }
    // Binding under the owner lock removes only stale, connection-refused sockets.
    let listener = ipc::UnixListener::bind(&path)?;
    let (tx, rx) = tokio::sync::mpsc::channel(1024);
    #[cfg(target_os = "linux")]
    let native =
        tunakvm_platform::unix::x11::Native::start(tx, config.edge.clone(), config.edge_dwell_ms)?;
    #[cfg(target_os = "macos")]
    let native = tunakvm_platform::macos::Native::start(tx, seconds, config.edge_dwell_ms)?;
    let (cert, key) = tunakvm_core::config::identity(
        &config.identity_dir,
        |b| native.protect_secret(b),
        |b| native.unprotect_secret(b),
    )?;
    let trusted = config
        .trusted_peers
        .iter()
        .map(|p| std::fs::read(&p.certificate))
        .collect::<std::io::Result<Vec<_>>>()?;
    let endpoint = bind_when_ready(|| {
        tunakvm_protocol::transport::endpoint(config.listen, &cert, &key, &trusted)
    })
    .await.map_err(|err| {
        if err.downcast_ref::<std::io::Error>()
            .is_some_and(|e| e.kind() == std::io::ErrorKind::AddrInUse)
        {
            err.context(format!("UDP {} already in use. Stop the other daemon or change listen in the configuration", config.listen))
        } else {
            err
        }
    })?;
    let (stop, _) = tokio::sync::watch::channel(false);
    let app = tunakvm_core::runtime::App::new(
        tunakvm_protocol::transport::fingerprint(&cert),
        native.clone(),
        config,
        test,
        stop,
    );
    let initial_edges: Vec<String> = if app.config.peer_edges.is_empty() {
        vec![app.config.edge.clone()]
    } else {
        app.config.peer_edges.values().cloned().collect()
    };
    native.set_edges(initial_edges)?;
    app.attach_endpoint_identity(endpoint.clone(), cert, key);
    #[cfg(target_os = "macos")]
    let _ = app.scene.display.set(native.clone());
    #[cfg(target_os = "linux")]
    let _ = app
        .video
        .service
        .set(tunakvm_platform::unix::video::NativeVideo::new(native.clone()));
    #[cfg(target_os = "macos")]
    let _ = app
        .video
        .service
        .set(tunakvm_platform::macos::Video::new(native.system.clone()));
    let (audio_tx, audio_rx) = tokio::sync::mpsc::channel(64);
    #[cfg(target_os = "linux")]
    match tunakvm_platform::unix::pulse::Pulse::new(audio_tx) {
        Ok(audio) => {
            let _ = app.audio.service.set(audio);
        }
        Err(e) => tracing::warn!(event="audio_unavailable",error=%e),
    }
    #[cfg(target_os = "macos")]
    let _ = app
        .audio
        .service
        .set(tunakvm_platform::macos::audio::Audio::new(
            native.system.clone(),
            audio_tx,
        )?);
    let audio_task = tokio::spawn(app.clone().audio_events(audio_rx));
    let discovery = tokio::spawn(tunakvm_protocol::discovery::respond(
        app.node_id.clone(),
        app.config.listen.port(),
        serde_json::to_value(app.capabilities()?)?,
        app.shutdown.subscribe(),
    ));
    let clipboard_task = if app.config.clipboard.enabled {
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        #[cfg(target_os = "linux")]
        let clipboard = tunakvm_platform::unix::clipboard::Clipboard::start(tx)?;
        #[cfg(target_os = "macos")]
        let clipboard =
            tunakvm_platform::macos::clipboard::Clipboard::start(native.system.clone(), tx)?;
        let _ = app.clipboard.service.set(clipboard);
        Some(tokio::spawn(app.clone().clipboard_events(rx)))
    } else {
        None
    };
    let events = tokio::spawn(app.clone().events(rx));
    let network = tokio::spawn(app.clone().network(endpoint.clone()));
    spawn_posix_wake_monitor(app.clone());
    let mut ipc = tokio::spawn(tunakvm_core::ipc::serve(listener, app.clone()));
    let mut shutdown = app.shutdown.subscribe();
    tracing::info!(event="daemon_ready",node=%app.node_id,auto_exit_secs=?seconds);
    let timer = async {
        if let Some(s) = seconds {
            tokio::time::sleep(Duration::from_secs(s)).await
        } else {
            std::future::pending::<()>().await
        }
    };
    tokio::select! {_=timer=>{},_=shutdown.changed()=>{},_=tokio::signal::ctrl_c()=>{},r=&mut ipc=>{r??;}}
    let cleanup = app.release("shutdown");
    app.stopping
        .store(true, std::sync::atomic::Ordering::SeqCst);
    endpoint.close(0u32.into(), b"shutdown");
    let _ = app.shutdown.send(true);
    events.abort();
    network.abort();
    ipc.abort();
    if let Some(audio) = app.audio.service.get() {
        let _ = audio.stop();
    }
    audio_task.abort();
    if let Some(clipboard) = app.clipboard.service.get() {
        let _ = clipboard.stop();
    }
    if let Some(task) = clipboard_task {
        task.abort();
    }
    discovery.abort();
    native.stop();
    cleanup?;
    Ok(())
}

fn spawn_posix_wake_monitor(app: std::sync::Arc<tunakvm_core::runtime::App>) {
    // Detect system sleep/wake (wall-clock jump) and local primary route IP changes.
    std::thread::Builder::new()
        .name("tunakvm-posix-wake-watch".into())
        .spawn(move || {
            let probe_local_ip = || -> Option<std::net::IpAddr> {
                let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
                s.connect("1.1.1.1:80").ok()?;
                s.local_addr().ok().map(|a| a.ip())
            };
            let mut last_wall = std::time::SystemTime::now();
            let mut last_ip = probe_local_ip();
            while !app.stopping.load(std::sync::atomic::Ordering::Relaxed) {
                std::thread::sleep(Duration::from_secs(1));
                let now_wall = std::time::SystemTime::now();
                if let Ok(delta) = now_wall.duration_since(last_wall) {
                    if delta > Duration::from_secs(3) {
                        app.trigger_reconnect("posix_wake_clock_jump");
                    }
                }
                last_wall = now_wall;
                let ip = probe_local_ip();
                if ip != last_ip {
                    last_ip = ip;
                    app.trigger_reconnect("posix_network_interface_change");
                }
            }
        })
        .ok();
}

// Launch agents can start before DHCP. Never widen a configured address to INADDR_ANY.
async fn bind_when_ready<T>(mut bind: impl FnMut() -> Result<T>) -> Result<T> {
    for seconds in [1, 2, 4, 8, 15, 30] {
        match bind() {
            Err(err)
                if err
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::AddrNotAvailable) =>
            {
                tracing::warn!(event="waiting_for_listen_address", seconds, error=%err);
                tokio::time::sleep(Duration::from_secs(seconds)).await;
            }
            result => return result,
        }
    }
    bind()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn delayed_address_retries_but_busy_port_fails_immediately() {
        use std::io::{Error, ErrorKind};
        let mut calls = 0;
        let result = bind_when_ready(|| {
            calls += 1;
            if calls == 1 {
                return Err(Error::from(ErrorKind::AddrNotAvailable).into());
            }
            Ok(42)
        })
        .await
        .unwrap();
        assert_eq!(result, 42);
        let mut calls = 0;
        let result: Result<()> = bind_when_ready(|| {
            calls += 1;
            Err(Error::from(ErrorKind::AddrInUse).into())
        })
        .await;
        assert!(result.is_err());
        assert_eq!(calls, 1);
    }
}
