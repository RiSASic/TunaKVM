//! Certificate-pinned QUIC sink with bounded queues, staged error diagnostics, and explicit reconnects.
use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use std::sync::atomic::{AtomicU64,Ordering};
use tunakvm_protocol::lease::Lease;
static SESSION: AtomicU64=AtomicU64::new(1);
use serde_json::{json, Value};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::{mpsc, watch, Notify};
use tunakvm_protocol::{
    capability::{Capabilities, Codec, Features, Role},
    input::InputFrame,
    media::VideoUnit,
    transport::*,
};

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientConfig {
    pub identity_dir: PathBuf,
    pub peer_certificate: PathBuf,
    pub address: std::net::SocketAddr,
    pub codecs: Vec<Codec>,
    pub width: u32,
    pub height: u32,
    pub auto_exit_secs: u64,
    #[serde(default)]
    pub receive_input_only: bool,
    #[serde(default)]
    pub input_sink: bool,
    #[serde(default)]
    pub alternatives: Vec<std::net::SocketAddr>,
}

pub type MediaCallback = Arc<dyn Fn(VideoUnit, Vec<u8>, u64) -> Result<()> + Send + Sync>;
pub type StateCallback = Arc<dyn Fn(Value) + Send + Sync>;

#[derive(Default)]
struct Offers {
    active: Option<(String, Arc<std::sync::Mutex<Source>>, bool)>,
    // Keep at most two in-progress file transfers. Never retain superseded text/images.
    transfers: std::collections::VecDeque<(String,Arc<std::sync::Mutex<Source>>,std::time::Instant)>,
}
impl Offers {
    fn insert(&mut self, id:String, source:Source) {
        if let Some((key,item,true))=self.active.take(){
            self.transfers.push_front((key,item,std::time::Instant::now()));
            self.transfers.truncate(2);
        }
        self.active=Some((id,Arc::new(std::sync::Mutex::new(source)),false));
    }
    fn lookup(&mut self,id:&str)->Option<Arc<std::sync::Mutex<Source>>> {
        if let Some((key,item,started))=&mut self.active {
            if key==id {
                if !*started { *started=matches!(*item.lock().unwrap(),Source::File(..)); }
                return Some(item.clone());
            }
        }
        self.transfers.retain(|(_,_,at)|at.elapsed()<Duration::from_secs(120));
        let (_,item,at)=self.transfers.iter_mut().find(|(key,_,_)|key==id)?;
        *at=std::time::Instant::now();
        Some(item.clone())
    }
}
#[test]
fn file_reads_survive_text_replacement_but_expire() {
    let mut offers=Offers::default();
    let file=std::fs::File::open(std::env::current_exe().unwrap()).unwrap();
    let len=file.metadata().unwrap().len();
    let modified=file.metadata().unwrap().modified().unwrap();
    offers.insert("file".into(),Source::File(file,len,modified));
    assert!(offers.lookup("file").is_some());
    offers.insert("old".into(),Source::Memory(vec![1]));
    offers.insert("new".into(),Source::Memory(vec![2]));
    assert!(offers.lookup("old").is_none());
    assert!(offers.lookup("file").is_some());
    offers.transfers[0].2-=Duration::from_secs(121);
    assert!(offers.lookup("file").is_none());
}

#[test]
fn same_length_file_rewrite_stops_download() -> Result<()> {
    let path=std::env::temp_dir().join(format!("tk-android-file-{}",std::process::id()));
    std::fs::write(&path,b"first")?;
    let file=std::fs::File::open(&path)?;
    let modified=file.metadata()?.modified()?;
    let source=Source::File(file,5,modified);
    assert_eq!(source.block(0,5)?,b"first");
    std::fs::write(&path,b"other")?;
    std::fs::OpenOptions::new().write(true).open(&path)?.set_modified(modified+Duration::from_secs(3))?;
    assert!(source.block(0,5).is_err());
    drop(source);
    std::fs::remove_file(path)?;
    Ok(())
}

enum Source {
    Memory(Vec<u8>),
    File(std::fs::File, u64, std::time::SystemTime),
}
impl Source {
    fn block(&self, offset:u64, length:usize) -> Result<Vec<u8>> {
        use std::io::{Read, Seek, SeekFrom};
        ensure!((1..=262144).contains(&length),"invalid clipboard block");
        match self {
            Self::Memory(bytes) => {
                ensure!(offset<=bytes.len() as u64,"clipboard offset");
                let start=offset as usize;
                Ok(bytes[start..bytes.len().min(start+length)].to_vec())
            }
            Self::File(file,size,modified) => {
                let unchanged=|| -> Result<()> {
                    let metadata=file.metadata()?;
                    ensure!(metadata.len()==*size && metadata.modified()?==*modified,"file changed since sharing");
                    Ok(())
                };
                ensure!(offset<=*size,"invalid file offset");
                unchanged()?;
                let mut bytes=vec![0;(*size-offset).min(length as u64) as usize];
                // File operations are serialized by the per-source mutex, off the runtime.
                let mut handle=file;
                handle.seek(SeekFrom::Start(offset))?;
                handle.read_exact(&mut bytes)?;
                unchanged()?;
                Ok(bytes)
            }
        }
    }
}

pub enum Command {
    File { name:String, file:std::fs::File, size:u64, modified:std::time::SystemTime },

    InputReply { session:u64, epoch:u64, seq:u64, fraction:f64 },
    Audio { send: bool, receive: bool },
    Pcm(Vec<u8>),
    Clipboard { mime: String, bytes: Vec<u8> },
    RequestHostStream { mode: String, width: u32, height: u32, fps:u32, mbps:u32 },
}

pub type DataCallback = Arc<dyn Fn(&str, Vec<u8>) -> Result<()> + Send + Sync>;

pub struct Client {
    pub camera: watch::Sender<Vec<u8>>,
    pub control: mpsc::Sender<Command>,
    pub input: mpsc::Sender<(u64,InputFrame)>,
    pub focus: watch::Sender<bool>,
    pub input_gate: Arc<AtomicU64>,
    pub reconnect_notify: Arc<Notify>,
    stop: watch::Sender<bool>,
}

/// Classifies a connection or pairing error into a deterministic stage code and human-readable detail.
pub fn classify_error(err: &anyhow::Error) -> (&'static str, String) {
    let msg = format!("{err:#}");
    let lower = msg.to_ascii_lowercase();
    if lower.contains("invalid socket address") || lower.contains("invalid_address") {
        ("invalid_address", format!("地址无效: {msg}"))
    } else if lower.contains("network is unreachable")
        || lower.contains("no route to host")
        || lower.contains("host unreachable")
        || lower.contains("os error 101")
        || lower.contains("os error 113")
    {
        ("host_unreachable", format!("主机或网络不可达: {msg}"))
    } else if lower.contains("connection refused")
        || lower.contains("timed out")
        || lower.contains("deadline has elapsed")
        || lower.contains("port_closed")
    {
        ("port_closed", format!("端口未监听或连接超时: {msg}"))
    } else if lower.contains("spake2")
        || lower.contains("pairing code or channel binding mismatch")
        || lower.contains("pairing secret requires")
    {
        ("spake2_failed", format!("SPAKE2 密钥配对失败: {msg}"))
    } else if lower.contains("pinned peer mismatch")
        || lower.contains("certificate")
        || lower.contains("unknown issuer")
        || lower.contains("badcertificate")
        || lower.contains("cert")
    {
        ("tls_cert_failed", format!("TLS 证书验证失败: {msg}"))
    } else if lower.contains("protocol_incompatible")
        || lower.contains("version")
        || lower.contains("invalid host hello")
    {
        ("protocol_incompatible", format!("协议版本不兼容: {msg}"))
    } else if lower.contains("application closed")
        || lower.contains("connection closed")
        || lower.contains("reset")
        || lower.contains("peer_rejected")
    {
        ("peer_rejected", format!("对端拒绝或关闭连接: {msg}"))
    } else if lower.contains("handshake") || lower.contains("crypto") || lower.contains("quic") {
        ("quic_handshake_failed", format!("QUIC 握手失败: {msg}"))
    } else {
        ("session_failed", format!("会话创建或运行失败: {msg}"))
    }
}

impl Client {
    pub fn stop(&self) {
        let _ = self.stop.send(true);
        self.reconnect_notify.notify_one();
    }

    pub fn trigger_reconnect(&self) {
        self.reconnect_notify.notify_one();
    }

    pub fn start(
        runtime: &tokio::runtime::Runtime,
        c: ClientConfig,
        media: MediaCallback,
        state: StateCallback,
        data: DataCallback,
    ) -> Result<Self> {
        ensure!(
            c.auto_exit_secs == 0 || (1..=86400).contains(&c.auto_exit_secs),
            "invalid client lifetime"
        );
        ensure!(
            c.width >= 200 && c.height >= 200 && c.width <= 8192 && c.height <= 8192,
            "invalid sink resolution"
        );
        ensure!(
            !c.codecs.is_empty() && !c.codecs.contains(&Codec::BgraLossless),
            "MediaCodec codecs required"
        );
        let cert = std::fs::read(c.identity_dir.join("device.der"))
            .context("tls_cert_failed: missing local device.der")?;
        let key = std::fs::read(c.identity_dir.join("private.der"))
            .context("tls_cert_failed: missing local private.der")?;
        let trusted = std::fs::read(&c.peer_certificate)
            .context("tls_cert_failed: missing pinned peer certificate")?;
        let (camera,mut images)=watch::channel(Vec::new());
        let (input, mut rx) = mpsc::channel(256);
        let (control, mut commands) = mpsc::channel(32);
        let (stop, mut stopped) = watch::channel(false);
        let input_gate = Arc::new(AtomicU64::new(0));
        let (focus,mut requested)=watch::channel(!c.receive_input_only && !c.input_sink);
        let reconnect_notify = Arc::new(Notify::new());
        let gate = input_gate.clone();
        let notify = reconnect_notify.clone();
        runtime.spawn(async move {
            let deadline = if c.auto_exit_secs > 0 {
                Some(tokio::time::Instant::now() + Duration::from_secs(c.auto_exit_secs))
            } else {
                None
            };
            let wait_deadline = |d: Option<tokio::time::Instant>| async move {
                match d {
                    Some(t) => tokio::time::sleep_until(t).await,
                    None => std::future::pending::<()>().await,
                }
            };
            let mut c = c;
            let mut routes = vec![c.address];
            for addr in c.alternatives.iter().take(12) {
                if !routes.contains(addr) && !addr.ip().is_unspecified() && !addr.ip().is_multicast() {
                    routes.push(*addr);
                }
            }
            let mut failures=0u32;
            let mut index = 0;
            loop {
                c.address = routes[index];
                state(json!({"state":"connecting","address":c.address.to_string()}));
                let started=tokio::time::Instant::now();
                let result = tokio::select! {
                    _ = stopped.changed() => break,
                    _ = wait_deadline(deadline) => break,
                    r = session(&c,&cert,&key,&trusted,&mut rx,&mut commands,media.clone(),state.clone(),data.clone(),gate.clone(),&mut requested,&mut images) => r,
                };
                index = (index + 1) % routes.len();
                // Always release input state on disconnect so no keys remain stuck.
                gate.store(0, std::sync::atomic::Ordering::Release);
                while rx.try_recv().is_ok() {}
                while commands.try_recv().is_ok() {}
                if started.elapsed()>=Duration::from_secs(30){failures=0}
                let jitter=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().subsec_nanos()%401;
                let delay=retry_delay(failures,jitter);
                failures=failures.saturating_add(1);
                let (stage, error_detail) = match result {
                    Ok(()) => ("disconnected", None),
                    Err(e) => {
                        let (st, msg) = classify_error(&e);
                        (st, Some(msg))
                    }
                };
                state(json!({
                    "state": "disconnected",
                    "stage": stage,
                    "error": error_detail,
                }));
                tokio::select! {
                    _ = stopped.changed() => break,
                    _ = wait_deadline(deadline) => break,
                    _ = notify.notified() => {failures=0;},
                    _ = tokio::time::sleep(delay) => {}
                }
            }
            gate.store(0, std::sync::atomic::Ordering::Release);
            state(json!({"state":"stopped"}));
        });
        Ok(Self {
            camera,
            input,
            control,
            stop,
            input_gate,
            focus,
            reconnect_notify,
        })
    }
}

async fn session(
    c: &ClientConfig,
    cert: &[u8],
    key: &[u8],
    trusted: &[u8],
    rx: &mut mpsc::Receiver<(u64,InputFrame)>,
    commands: &mut mpsc::Receiver<Command>,
    media: MediaCallback,
    state: StateCallback,
    data: DataCallback,
    input_gate: Arc<AtomicU64>,
    requested:&mut watch::Receiver<bool>,
    images:&mut watch::Receiver<Vec<u8>>,
) -> Result<()> {
    let bind = if c.address.is_ipv6() { "[::]:0" } else { "0.0.0.0:0" };
    let endpoint = endpoint(bind.parse()?, cert, key, &[trusted.to_vec()])
        .context("tls_cert_failed: failed to build mTLS QUIC endpoint")?;
    let connection = tokio::time::timeout(Duration::from_secs(5), connect_device(&endpoint, c.address))
        .await
        .map_err(|_| anyhow::anyhow!("port_closed: QUIC connect to {} timed out", c.address))?
        .with_context(|| format!("quic_handshake_failed: connect to {}", c.address))?;
    ensure!(
        peer_fingerprint(&connection)? == fingerprint(trusted),
        "tls_cert_failed: pinned peer mismatch"
    );
    struct CloseOnCancel(quinn::Connection);
    impl Drop for CloseOnCancel {
        fn drop(&mut self){self.0.close(0u32.into(), b"offline");}
    }
    let _close=CloseOnCancel(connection.clone());
    let (mut writer, mut reader) = tokio::time::timeout(Duration::from_secs(2), connection.open_bi())
        .await
        .map_err(|_| anyhow::anyhow!("session_failed: open control stream timed out"))??;
    writer.set_priority(i32::MAX)?;
    let caps = Capabilities {
        platform: "android".into(),
        roles: if c.input_sink {vec![Role::Host]} else {vec![Role::DisplaySink, Role::InputSource]},
        features: Features {input_control_ack:true,audio_epoch:true,..Default::default()},
        codecs: c.codecs.clone(),
        max_displays: 1,
    };
    caps.validate()?;
    write_frame(
        &mut writer,
        &json!({
            "type": "hello",
            "version": 2,
            "node_id": fingerprint(cert),
            "topology": [{
                "name": "Android Surface",
                "rect": [0, 0, c.width, c.height],
                "physical": [c.width, c.height],
                "dpi": [160, 160],
                "primary": true,
                "refresh_hz": 60
            }],
            "capabilities": caps
        }),
    )
    .await
    .context("session_failed: failed to send hello")?;
    let hello: Value = tokio::time::timeout(Duration::from_secs(2), read_frame(&mut reader))
        .await
        .map_err(|_| anyhow::anyhow!("session_failed: host hello timed out"))??;
    ensure!(
        hello["type"] == "hello",
        "protocol_incompatible: unexpected initial message"
    );
    ensure!(
        hello["version"] == 2,
        "protocol_incompatible: expected protocol version 2, got {}",
        hello["version"]
    );
    ensure!(
        hello["node_id"] == fingerprint(trusted),
        "tls_cert_failed: host hello node_id mismatch"
    );
    let host: Capabilities = serde_json::from_value(hello["capabilities"].clone())
        .context("protocol_incompatible: invalid host capabilities")?;
    host.validate()?;
    let session_id=SESSION.fetch_add(1,Ordering::Relaxed);
    input_gate.store(0, Ordering::Release);
    if !host.features.input_control_ack {state(json!({"event":"input.refused","reason":"missing input_control_ack"}));}
    state(json!({"state":"connected","host":host,"peer_node_id":fingerprint(trusted)}));

    let video_connection = connection.clone();
    let video_state = state.clone();
    let video = async move {
        loop {
            let mut stream = video_connection.accept_uni().await?;
            let mut stream_session = 0u64;
            let result: Result<()> = async {
                let header: Value =
                    tokio::time::timeout(Duration::from_secs(1), read_frame(&mut stream)).await??;
                stream_session = header["session"].as_u64().unwrap_or(0);
                ensure!(
                    header["channel"] == "video/2" || header["channel"] == "video/1",
                    "sink requires H264/HEVC video/2; legacy lossless unsupported"
                );
                loop {
                    let (unit, bytes) = if header["channel"] == "video/1" {
                        let mut length = [0; 4];
                        stream.read_exact(&mut length).await?;
                        let n = u32::from_le_bytes(length) as usize;
                        ensure!((10..=16 * 1024 * 1024).contains(&n), "encoded packet size");
                        let mut packet = vec![0; n];
                        stream.read_exact(&mut packet).await?;
                        ensure!([4, 5].contains(&packet[0]), "encoded packet codec");
                        let pts = i64::from_le_bytes(packet[1..9].try_into()?);
                        (
                            VideoUnit {
                                display_id: header["display_id"]
                                    .as_str()
                                    .context("video display ID missing")?
                                    .into(),
                                generation: header["generation"]
                                    .as_u64()
                                    .context("video generation missing")?,
                                codec: if packet[0] == 5 {
                                    Codec::Hevc
                                } else {
                                    Codec::H264
                                },
                                pts_us: pts.max(0) as u64 / 10,
                                config: false,
                                keyframe: tunakvm_protocol::media::is_random_access(
                                    &packet[9..],
                                    packet[0] == 5,
                                ),
                                bytes: (n - 9) as u32,
                            },
                            packet[9..].to_vec(),
                        )
                    } else {
                        let unit: VideoUnit =
                            tokio::time::timeout(Duration::from_secs(2), read_frame(&mut stream))
                                .await??;
                        unit.validate()?;
                        let mut bytes = vec![0; unit.bytes as usize];
                        stream.read_exact(&mut bytes).await?;
                        (unit, bytes)
                    };
                    let callback = media.clone();
                    tokio::task::spawn_blocking(move || callback(unit, bytes, stream_session))
                        .await??;
                }
                #[allow(unreachable_code)]
                Ok(())
            }
            .await;
            if let Err(error) = result {
                video_state(
                    json!({"event":"video.stopped","session":stream_session,"error":format!("{error:#}")}),
                );
            }
            if video_connection.close_reason().is_some() {
                bail!("video connection closed");
            }
        }
        #[allow(unreachable_code)]
        Ok::<(), anyhow::Error>(())
    };

    let sources = Arc::new(std::sync::Mutex::new(Offers::default()));
    let file_sources = sources.clone();
    let file_connection = connection.clone();
    let files = async move {
        loop {
            let (mut writer, mut reader) = file_connection.accept_bi().await?;
            let source = file_sources.clone();
            tokio::spawn(async move {
                let result:Result<()>=async {
                    let request:Value=read_frame(&mut reader).await?;
                    ensure!(request["channel"]=="file","unknown client channel");
                    let p=&request["request"];
                    let generation=p["generation"].as_str().context("clipboard generation")?;
                    let offset=p["offset"].as_u64().context("offset")?;
                    let length=p["length"].as_u64().context("length")?.min(262144) as usize;
                    ensure!(p["id"]==0,"unknown clipboard object");
                    let item=source.lock().unwrap().lookup(generation).context("clipboard object expired")?;
                    let bytes=tokio::task::spawn_blocking(move || item.lock().unwrap().block(offset,length)).await??;
                    write_frame(&mut writer,&json!({"length":bytes.len(),"hash":blake3::hash(&bytes).to_hex().to_string(),"error":null})).await?;
                    writer.write_all(&bytes).await?;
                    writer.finish()?;
                    Ok(())
                }.await;
                if let Err(e) = result {
                    let _ = write_frame(
                        &mut writer,
                        &json!({"length":0,"hash":"","error":e.to_string()}),
                    )
                    .await;
                }
            });
        }
        #[allow(unreachable_code)]
        Ok::<(), anyhow::Error>(())
    };

    let audio_send = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let audio_receive = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let receive_enabled = audio_receive.clone();
    let datagram_connection = connection.clone();
    let audio_callback = data.clone();
    let datagram_state = state.clone();
    let audio_capable=host.features.audio_epoch;
    let datagrams = async move {
        let mut cursor=tunakvm_protocol::audio::Cursor::default();
        loop {
            let packet = datagram_connection.read_datagram().await?;
            if audio_capable && receive_enabled.load(std::sync::atomic::Ordering::Acquire){
                use tunakvm_protocol::audio::{Header,PCM,SILENCE};
                if let Ok((h,body))=Header::read(&packet){
                    if h.stream!=1 || !matches!(h.codec,PCM|SILENCE){continue}
                    let Some(reset)=cursor.accept(h) else {continue};
                    if reset{datagram_state(json!({"event":"audio.epoch","epoch":h.epoch}));}
                    let callback=audio_callback.clone();
                    let bytes=if h.codec==SILENCE{vec![0;960]}else{body.to_vec()};
                    if !matches!(tokio::task::spawn_blocking(move || {
                        callback("audio/pcm-s16le-48000-stereo", bytes)
                    }).await, Ok(Ok(()))) {
                        datagram_state(json!({"event":"audio.error","error":"PCM callback failed"}));
                    }
                }
            }
        }
        #[allow(unreachable_code)]
        Ok::<(), anyhow::Error>(())
    };

    // Never cancel a partial length-prefixed read when a heartbeat or input wins select.
    let (frames, mut incoming) = mpsc::channel::<Value>(32);
    let read_control = async move {
        loop {
            frames.send(read_frame(&mut reader).await?).await.context("control receiver stopped")?;
        }
        #[allow(unreachable_code)]
        Ok::<(), anyhow::Error>(())
    };
    let control = async {
        let mut tick = tokio::time::interval(Duration::from_millis(500));
        let mut last = tokio::time::Instant::now();
        let mut sequence = 1u64;
        let mut clipboard_task=tokio::task::JoinSet::new();
        let mut pending_clip=String::new();
        let mut epoch = (session_id << 32) | 1;
        let mut video_session = 0u64;
        let mut allow_video = !c.receive_input_only;
        let mut audio_seq = 0u64;
        let audio_clock = std::time::Instant::now();
        let mut pulse=tokio::time::interval(Duration::from_millis(15));
        pulse.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut lease=None;
        let mut receiving=None;
        if *requested.borrow_and_update() && !c.input_sink && host.features.input_control_ack {
            lease=Some(Lease::new(std::time::Instant::now()));
            write_frame(
                &mut writer,
                &json!({"type":"focus","epoch":epoch,"active":true}),
            )
            .await?;
        }
        loop {
            tokio::select! {
                _=pulse.tick()=>{
                    let now=std::time::Instant::now();
                    if let Some(l)=lease.as_mut(){
                        if now>=l.deadline {
                            lease=None;
                            input_gate.store(0,Ordering::Release);
                            while rx.try_recv().is_ok(){}
                            state(json!({"event":"input.released","reason":"lease_timeout"}));
                            write_frame(&mut writer,&json!({"type":"focus","epoch":epoch,"active":false})).await?;
                        } else if let Some(seq)=l.probe(now) {
                            write_frame(&mut writer,&json!({"type":"input_probe","epoch":epoch,"seq":seq})).await?;
                        }
                    }
                },
                _=tick.tick()=>{
                    ensure!(last.elapsed()<Duration::from_millis(5000),"host heartbeat timeout");
                    write_frame(&mut writer,&json!({"type":"heartbeat","seq":sequence})).await?;sequence+=1;
                },
                changed=requested.changed()=>{
                        changed.context("focus channel closed")?;
                        let active=*requested.borrow_and_update();
                        if c.input_sink || !host.features.input_control_ack || active==lease.is_some() {continue}
                        allow_video=active && !c.receive_input_only;
                        input_gate.store(0,Ordering::Release);
                        while rx.try_recv().is_ok(){}
                        if active {epoch+=1;}
                        lease=active.then(||Lease::new(std::time::Instant::now()));
                        write_frame(&mut writer,&json!({"type":"focus","epoch":epoch,"active":active})).await?;
                        state(json!({"event":"input.focus","requested":active}));
                    },
                command=commands.recv()=>{match command.context("client command channel closed")?{
                    Command::InputReply{session,epoch,seq,fraction}=>{
                        if session!=session_id || receiving!=Some(epoch){continue}
                        let reply=if seq>0 {
                            json!({"type":"input_ack","epoch":epoch,"seq":seq})
                        }else{
                            receiving=None;
                            if (0.0..=1.0).contains(&fraction) {
                                json!({"type":"return_focus","epoch":epoch,"fraction":fraction})
                            } else {
                                json!({"type":"force_release_all_keys","epoch":epoch})
                            }
                        };
                        write_frame(&mut writer,&reply).await?;
                    },
                    Command::Audio{send,receive}=>{audio_send.store(send,std::sync::atomic::Ordering::Release);audio_receive.store(receive,std::sync::atomic::Ordering::Release);state(json!({"event":"audio.settings","send_enabled":send,"receive_enabled":receive}));},
                    Command::Pcm(bytes)=>{if !audio_send.load(std::sync::atomic::Ordering::Acquire){state(json!({"event":"audio.rejected","reason":"sending disabled"}));continue;}ensure!(!bytes.is_empty()&&bytes.len()%4==0&&bytes.len()<=1152,"PCM datagram size/alignment");audio_seq+=1;if !audio_capable{continue}let packet=tunakvm_protocol::audio::Header{stream:2,epoch:session_id.max(1),seq:audio_seq,at:audio_clock.elapsed().as_micros()as u64,codec:0}.encode(&bytes);if let Err(e)=connection.send_datagram(packet.into()){state(json!({"event":"audio.error","error":e.to_string()}));}},
                    Command::File{name,file,size,modified}=>{
                        let generation=format!("{}-{session_id}-{sequence}",fingerprint(cert));
                        sequence+=1;
                        pending_clip=generation.clone();
                        {
                            let mut current=sources.lock().unwrap();
                            current.insert(generation.clone(),Source::File(file,size,modified));
                        }
                        let entry=json!({"id":0,"path":name,"size":size,"modified":0,"attributes":32,"directory":false});
                        write_frame(&mut writer,&json!({"type":"clipboard_offer","offer":{
                            "generation":generation,"files":[entry],"formats":[]}})).await?;
                    },
                    Command::Clipboard{mime,bytes}=>{ensure!(bytes.len()<=16*1024*1024,"clipboard byte limit");let(name,bytes)=if mime=="text/plain"{let text=String::from_utf8(bytes)?;("CF_UNICODETEXT",text.encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect::<Vec<_>>())}else{ensure!(mime=="image/png","unsupported clipboard MIME");("PNG",bytes)};let generation=format!("{}-{session_id}-{sequence}",fingerprint(cert));pending_clip=generation.clone();sequence+=1;let end=bytes.iter().rposition(|b|*b!=0).map(|i|i+1).unwrap_or(0);let hash=blake3::hash(&bytes[..end]).to_hex().to_string();let size=bytes.len();{let mut sources=sources.lock().unwrap();sources.insert(generation.clone(),Source::Memory(bytes));}write_frame(&mut writer,&json!({"type":"clipboard_offer","offer":{"generation":generation,"files":[],"formats":[{"id":0,"name":name,"size":size,"hash":hash}]}})).await?;},
                    Command::RequestHostStream{mode,width,height,fps,mbps}=>{
                        allow_video = matches!(mode.as_str(), "extend" | "mirror") && !c.receive_input_only;
                        let method = match mode.as_str() {
                            "extend" => "display.quick_extend",
                            "mirror" => "display.quick_mirror",
                            _ => "display.quick_stop",
                        };
                        let req_id = sequence;
                        sequence += 1;
                        write_frame(&mut writer, &json!({
                            "type": "module_request",
                            "id": req_id,
                            "method": method,
                            "params": {
                                "width": width,
                                "height": height,
                                "fps":fps, "mbps":mbps,
                                "codec": "h264"
                            }
                        })).await?;
                        state(json!({"event":"stream.requested","mode":mode}));
                    }
                }},
                input=rx.recv()=>{
                    let (grant,input)=input.context("input channel closed")?;
                    if grant!=epoch || input_gate.load(Ordering::Acquire)!=grant ||
                       !lease.as_ref().is_some_and(|l|l.granted() && std::time::Instant::now()<l.deadline){continue;}
                    if input.validate().is_err(){state(json!({"event":"input.invalid"}));continue;}
                    write_frame(&mut writer,&json!({"type":"unified_input","epoch":epoch,"frame":input})).await?;
                },
                value=incoming.recv()=>{
                    let v=value.context("control stream stopped")?;
                    match v["type"].as_str(){
                        Some("clipboard_ack")=>{if v["generation"]==pending_clip {state(json!({"event":"clipboard.applied"}));pending_clip.clear();}},
                        Some("clipboard_offer")=>{clipboard_task.abort_all();while clipboard_task.try_join_next().is_some(){}let offer=v["offer"].clone();let c=connection.clone();let callback=data.clone();let report=state.clone();clipboard_task.spawn(async move{let result:Result<()>=async{let generation=offer["generation"].as_str().context("clipboard generation")?;for format in offer["formats"].as_array().context("clipboard formats")?.iter().take(16){let name=format["name"].as_str().unwrap_or("");if !["CF_UNICODETEXT","PNG","TunaKVM.DibPng"].contains(&name){continue}let size=format["size"].as_u64().context("clipboard size")?as usize;ensure!(size<=16*1024*1024,"clipboard size limit");let mut out=Vec::with_capacity(size);while out.len()<size{let(mut w,mut r)=c.open_bi().await?;write_frame(&mut w,&json!({"channel":"file","request":{"generation":generation,"id":format["id"],"offset":out.len(),"length":262144}})).await?;w.finish()?;let reply:Value=read_frame(&mut r).await?;ensure!(reply["error"].is_null(),"clipboard read rejected");let n=reply["length"].as_u64().context("clipboard block length")?as usize;ensure!(n>0&&n<=262144&&n<=size-out.len(),"clipboard block size");let mut block=vec![0;n];r.read_exact(&mut block).await?;ensure!(reply["hash"]==blake3::hash(&block).to_hex().as_str(),"clipboard block integrity");out.extend(block);}if name=="CF_UNICODETEXT"{ensure!(out.len()%2==0,"UTF16 alignment");let units:Vec<_>=out.chunks_exact(2).map(|b|u16::from_le_bytes(b.try_into().unwrap())).take_while(|u|*u!=0).collect();callback("text/plain",String::from_utf16(&units)?.into_bytes())?;}else{callback("image/png",out)?;}}Ok(())}.await;if let Err(e)=result{report(json!({"event":"clipboard.error","error":e.to_string()}));}});},
                        Some("module_reply")=>state(v.clone()),
                        Some("heartbeat")=>last=tokio::time::Instant::now(),
                        Some("input_ack") if v["epoch"]==epoch=>{
                            if let Some(l)=lease.as_mut(){
                                if l.ack(v["seq"].as_u64().unwrap_or_default(),std::time::Instant::now()) && input_gate.swap(epoch,Ordering::AcqRel)==0 {
                                    state(json!({"event":"input.granted","epoch":epoch}));
                                }
                            }
                        }
                        Some("focus"|"input_probe"|"place"|"key") if c.input_sink && host.features.input_control_ack=>{
                            let e=v["epoch"].as_u64().context("missing input epoch")?;
                            if v["type"]=="focus" && v["active"]==true {receiving=Some(e);}
                            if receiving!=Some(e){continue}
                            if v["type"]=="focus" && v["active"]==false {receiving=None;}
                            state(json!({"event":"remote.control","session":session_id,"payload":v}));
                        }
                        Some("force_release_all_keys") if v["epoch"]==epoch=>{
                            lease=None;
                            input_gate.store(0,Ordering::Release);
                            while rx.try_recv().is_ok(){}
                            state(json!({"event":"input.released"}));
                        },
                        Some("exit_takeover")=>{if v["session"].as_u64()==Some(video_session){lease=None;input_gate.store(0,std::sync::atomic::Ordering::Release);while rx.try_recv().is_ok(){}state(json!({"event":"video.stopped","session":v["session"]}));}},
                        Some("module_request")=>{
                            if v["method"]=="group.roster.sync" {
                                let result = cache_roster(&c.identity_dir, cert, trusted, v["params"]["roster"].clone());
                                let error = result.err().map(|e| e.to_string());
                                state(json!({"event":"group.sync","error":error}));
                                write_frame(&mut writer,&json!({"type":"module_reply","id":v["id"],"result":{},"error":error})).await?;
                                continue;
                            }
                            let requested_codec=match v["params"]["spec"]["codec"].as_str(){Some("h264")=>Some(Codec::H264),Some("hevc")=>Some(Codec::Hevc),_=>None};
                            let supported=allow_video&&v["method"]=="video.enter"&&v["params"]["owner"]==fingerprint(trusted)&&requested_codec.is_some_and(|codec|c.codecs.contains(&codec)&&host.codecs.contains(&codec));
                            if supported{video_session=v["params"]["session"].as_u64().context("video session missing")?;state(json!({"event":"video.spec","session":video_session,"spec":v["params"]["spec"]}));if host.features.input_control_ack && *requested.borrow() {
                                input_gate.store(0,Ordering::Release);
                                while rx.try_recv().is_ok(){}
                                epoch+=1;
                                lease=Some(Lease::new(std::time::Instant::now()));
                                write_frame(&mut writer,&json!({"type":"focus","epoch":epoch,"active":true})).await?;
                            }}
                            write_frame(&mut writer,&json!({"type":"module_reply","id":v["id"],"result":if supported{json!({"ready":true})}else{Value::Null},"error":if supported{Value::Null}else{json!("host codec or method unsupported")}})).await?;
                        },
                        _=>{},
                    }
                }
            }
        }
        #[allow(unreachable_code)]
        Ok::<(), anyhow::Error>(())
    };
    // Session-local, lossy, and never fed through the input/control queue.
    images.borrow_and_update();
    let camera = async {
        let mut seq=0u64;
        while images.changed().await.is_ok() {
            let jpeg=images.borrow_and_update().clone();
            seq+=1;
            let send=async {
                let mut stream=connection.open_uni().await?;
                stream.set_priority(-10)?;
                write_frame(&mut stream,&json!({"channel":"camera/jpeg/1","seq":seq})).await?;
                stream.write_all(&jpeg).await?;
                stream.finish()?;
                ensure!(stream.stopped().await?.is_none(),"preview rejected");
                Ok::<_,anyhow::Error>(())
            };
            if !matches!(tokio::time::timeout(Duration::from_millis(350),send).await,Ok(Ok(()))) {
                state(json!({"event":"preview.delivery_failed"}));
            }
        }
        Ok::<_,anyhow::Error>(())
    };
    let result = tokio::select! {r=camera=>r,r=read_control=>r,r=video=>r,r=control=>r,r=datagrams=>r,r=files=>r};
    connection.close(0u32.into(), b"client session end");
    endpoint.close(0u32.into(), b"client exit");
    result
}

// Bootstrap only over the directly paired administrator's pinned QUIC session.
fn cache_roster(dir: &std::path::Path, local: &[u8], remote: &[u8], payload: Value) -> Result<()> {
    use tunakvm_protocol::group::{GroupRoster,accept_updated_roster};
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard=LOCK.lock().unwrap();
    let next:GroupRoster=serde_json::from_value(payload)?;
    ensure!(next.admin_device_id==fingerprint(remote),"only paired administrator can update directory");
    let path=dir.join("signed-roster.json");
    let current:Option<GroupRoster>=if path.try_exists()? {Some(serde_json::from_slice(&std::fs::read(&path)?)?)} else {None};
    let next=accept_updated_roster(current.as_ref(),next)?;
    if let Some(old)=current.as_ref(){
        ensure!(old.roster_version < next.roster_version || old == &next, "conflicting directory");
    }
    let local=fingerprint(local);
    ensure!(current.is_some() || next.members.iter().any(|m| m.device_id==local && !m.revoked && !next.revoked_device_ids.contains(&local)), "missing local membership");
    for m in &next.members {
        ensure!(m.device_certificate_hex==m.membership.device_certificate_hex && m.permissions==m.membership.permissions && m.role==m.membership.role,"membership mismatch");
    }
    let tmp=path.with_extension("tmp");
    std::fs::write(&tmp,serde_json::to_vec(&next)?)?;
    std::fs::rename(tmp,path)?;
    Ok(())
}

fn retry_delay(failures:u32,jitter:u32)->Duration {
    Duration::from_millis(((1000u64<<failures.min(5))+u64::from(jitter)).min(30000))
}
#[test]
fn retry_growth_and_cap(){
    for (attempt,seconds) in [1,2,4,8,16,30,30].into_iter().enumerate(){
        assert_eq!(retry_delay(attempt as u32,0),Duration::from_secs(seconds));
    }
    assert_eq!(retry_delay(u32::MAX,400),Duration::from_secs(30));
}
