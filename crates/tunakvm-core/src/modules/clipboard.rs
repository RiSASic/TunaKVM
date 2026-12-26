use super::files::*;
use crate::runtime::{App, Control};
use anyhow::{bail, Context, Result};
use std::sync::{atomic::Ordering, Arc, Mutex, OnceLock};
use tunakvm_platform::services::*;
use tunakvm_protocol::transport::*;

pub struct ClipboardState {
    pub revision: Arc<std::sync::atomic::AtomicU64>,
    history: Mutex<std::collections::VecDeque<(std::time::Instant, Arc<Source>)>>,
    pub sent: Mutex<Option<(String, std::time::Instant)>>,
    pub ack_ms: Mutex<Option<f64>>,
    pub service: OnceLock<Arc<dyn ClipboardService>>,
    pub source: Mutex<Option<Arc<Source>>>,
    pub remote: Mutex<Option<(String, ClipboardOffer)>>,
    pub progress: Arc<Progress>,
    pub limiter: Limiter,
    pub slots: Arc<tokio::sync::Semaphore>,
}
impl Default for ClipboardState {
    fn default() -> Self {
        Self {
            history: Default::default(),
            revision: Default::default(),
            sent: Default::default(),
            ack_ms: Default::default(),
            service: OnceLock::new(),
            source: Mutex::new(None),
            remote: Mutex::new(None),
            progress: Arc::new(Progress::default()),
            limiter: Limiter::default(),
            slots: Arc::new(tokio::sync::Semaphore::new(4)),
        }
    }
}
struct RemoteReader {
    revision: u64,
    clock: Arc<std::sync::atomic::AtomicU64>,
    cache: Mutex<std::collections::HashMap<u32, (u64, Vec<u8>)>>,
    allowed: Arc<dyn Fn() -> bool + Send + Sync>,
    connect: Arc<dyn Fn() -> Result<quinn::Connection> + Send + Sync>,
    generation: String,
    handle: tokio::runtime::Handle,
    progress: Arc<Progress>,
}
impl ReadAt for RemoteReader {
    fn current(&self) -> bool {
        self.clock.load(Ordering::Acquire) == self.revision && (self.connect)().is_ok()
    }
    fn read_at(&self, id: u32, offset: u64, length: u32) -> Result<Vec<u8>> {
        anyhow::ensure!((self.allowed)(),"clipboard access revoked");
        if self.progress.cancelled.load(Ordering::Acquire) {
            bail!("clipboard transfer cancelled")
        };
        if length == 0 {
            return Ok(vec![]);
        };
        if let Some((start, bytes)) = self.cache.lock().unwrap().get(&id) {
            if offset >= *start && offset < *start + bytes.len() as u64 {
                let begin = (offset - *start) as usize;
                return Ok(bytes[begin..(begin + length as usize).min(bytes.len())].to_vec());
            }
        }
        let result=self.handle.block_on(async {
            let cancelled=self.progress.cancel_notify.notified();tokio::pin!(cancelled);cancelled.as_mut().enable();
            if self.progress.cancelled.load(Ordering::Acquire){bail!("clipboard transfer cancelled")};
            let read=async{
                let mut last_error=anyhow::anyhow!("peer disconnected");
                for attempt in 0..12{
                    match (self.connect)(){
                        Ok(connection)=>{
                            let result:Result<Vec<u8>>=tokio::time::timeout(std::time::Duration::from_secs(10),async{
                                let(mut tx,mut rx)=connection.open_bi().await?;tx.set_priority(-10)?;
                                write_frame(&mut tx,&serde_json::json!({"channel":"file","request":Request{generation:self.generation.clone(),id,offset,length:CHUNK}})).await?;tx.finish()?;
                                let reply:Reply=read_frame(&mut rx).await?;if let Some(error)=reply.error{bail!("remote file: {error}")};if reply.length>CHUNK{bail!("oversized file block")};
                                let mut bytes=vec![0;reply.length as usize];rx.read_exact(&mut bytes).await?;
                                if blake3::hash(&bytes).to_hex().as_str()!=reply.hash{bail!("BLAKE3 block integrity mismatch")};Ok(bytes)
                            }).await?;
                            match result{Ok(bytes)=>return Ok(bytes),Err(error)=>{if connection.close_reason().is_none(){return Err(error)};last_error=error;}}
                        },Err(error)=>last_error=error,
                    }
                    if attempt<11{tokio::time::sleep(std::time::Duration::from_millis(200)).await;}
                }
                Err(last_error.context("clipboard stream reconnect deadline"))
            };
            tokio::select!{result=read=>result,_=&mut cancelled=>bail!("clipboard transfer cancelled")}
        });
        anyhow::ensure!((self.allowed)(),"clipboard access revoked");
        if let Ok(ref bytes) = result {
            self.progress
                .bytes
                .fetch_add(bytes.len() as u64, Ordering::Relaxed);
            self.progress.requests.fetch_add(1, Ordering::Relaxed);
        }
        if let Ok(bytes) = result {
            let mut cache = self.cache.lock().unwrap();
            if cache.len() >= 16 {
                cache.clear();
            }
            let answer = bytes[..bytes.len().min(length as usize)].to_vec();
            cache.insert(id, (offset, bytes));
            Ok(answer)
        } else {
            result
        }
    }
}
impl App {
    pub async fn clipboard_events(
        self: Arc<Self>,
        mut rx: tokio::sync::mpsc::Receiver<ClipboardSnapshot>,
    ) {
        while let Some(mut snapshot) = rx.recv().await {
            while let Ok(next) = rx.try_recv() {
                snapshot = next;
            }
            let revision = self.clipboard.revision.fetch_add(1, Ordering::AcqRel) + 1;
            let generation = format!("{}-{}", self.node_id, self.next_sequence());
            match tokio::task::spawn_blocking(move || Source::snapshot(generation, snapshot)).await
            {
                Ok(Ok(source)) => {
                    if self.clipboard.revision.load(Ordering::Acquire) != revision {
                        continue;
                    }
                    let offer = source.offer.clone();
                    tracing::info!(
                        event = "clipboard_export",
                        revision,
                        formats = offer.formats.len(),
                        bytes = offer.formats.iter().map(|v| v.size).sum::<u64>()
                    );
                    let mut history = self.clipboard.history.lock().unwrap();
                    if let Some(prev) = self
                        .clipboard
                        .source
                        .lock()
                        .unwrap()
                        .replace(Arc::new(source))
                    {
                        if prev.offer.files.is_empty()
                            && prev.offer.formats.iter().map(|v| v.size).sum::<u64>() <= 1024 * 1024
                        {
                            history.push_front((std::time::Instant::now(), prev));
                            history.truncate(4);
                        }
                    }
                    drop(history);
                    *self.clipboard.sent.lock().unwrap() =
                        Some((offer.generation.clone(), std::time::Instant::now()));
                    *self.clipboard.ack_ms.lock().unwrap() = None;
                    self.broadcast(Control::ClipboardOffer { offer });
                }
                e => tracing::warn!(event="clipboard_snapshot",error=?e),
            }
        }
    }
    pub fn receive_clipboard(
        self: &Arc<Self>,
        peer: &str,
        offer: ClipboardOffer,
        revision: u64,
    ) -> Result<()> {
        if !self.config.clipboard.enabled || !self.server_allows(peer,"allow_file") {
            return Ok(());
        };
        if !offer.generation.starts_with(peer)
            || offer.files.len() > 10000
            || offer.formats.len() > 16
        {
            bail!("invalid clipboard offer")
        };
        // Never permit a remote offer to supply filesystem paths outside its virtual namespace.
        for f in &offer.files {
            validate_virtual_path(&f.path)?;
            if f.modified > 1_000_000_000_000 {
                bail!("invalid clipboard modification timestamp")
            };
            if f.path.is_empty()
                || f.path.len() > 1024
                || f.path.starts_with('/')
                || f.path.starts_with('\\')
                || f.path
                    .split(['/', '\\'])
                    .any(|x| x == ".." || x == "." || x.contains(':') || x.is_empty())
            {
                bail!("unsafe offered path")
            };
        }
        self.peer_connection(peer)?;
        let weak = Arc::downgrade(self);
        let source_peer = peer.to_owned();
        let connect = Arc::new(move || {
            let app=weak.upgrade().context("clipboard daemon stopped")?;
            anyhow::ensure!(app.server_allows(&source_peer,"allow_file"),"clipboard disabled");
            app.peer_connection(&source_peer)
        });
        self.clipboard
            .progress
            .cancelled
            .store(false, Ordering::Release);
        self.clipboard.progress.bytes.store(0, Ordering::Relaxed);
        self.clipboard.progress.requests.store(0, Ordering::Relaxed);
        let reader = Arc::new(RemoteReader {
            revision,
            clock: self.clipboard.revision.clone(),
            cache: Default::default(),
            allowed:{
                let app=Arc::downgrade(self);
                let peer=peer.to_owned();
                Arc::new(move ||app.upgrade().is_some_and(|a|a.server_allows(&peer,"allow_file")))
            },
            connect,
            generation: offer.generation.clone(),
            handle: tokio::runtime::Handle::current(),
            progress: self.clipboard.progress.clone(),
        });
        self.clipboard
            .service
            .get()
            .context("clipboard service not running")?
            .publish(offer.clone(), reader)?;
        self.send_control(
            peer,
            Control::ClipboardAck {
                generation: offer.generation.clone(),
            },
        )?;
        *self.clipboard.remote.lock().unwrap() = Some((peer.into(), offer));
        Ok(())
    }
    pub async fn file_streams(self: Arc<Self>, connection: quinn::Connection) -> Result<()> {
        loop {
            let (mut tx, mut rx) = connection.accept_bi().await?;
            let id = tunakvm_protocol::transport::peer_fingerprint(&connection)?;

            let a = self.clone();
            let c = connection.clone();
            tokio::spawn(async move {
                let result: Result<()> = async {
                    tx.set_priority(-10)?;
                    let value: serde_json::Value = tokio::time::timeout(
                        std::time::Duration::from_secs(3),
                        read_frame(&mut rx),
                    )
                    .await??;
                    if value["channel"] == "usb-serial/1" { return a.serial_request(&id,tx,rx); }
                    if value["channel"] == "usb" {
                        anyhow::ensure!(a.sharing.allows(&id,"usb") && a.server_allows(&id, "local_only"), "USB unavailable");
                        let _permit = a.usb.tunnels.clone().acquire_owned().await?;
                        return a
                            .serve_usb_tunnel(
                                &tunakvm_protocol::transport::peer_fingerprint(&c)?,
                                value["fingerprint"]
                                    .as_str()
                                    .context("USB tunnel fingerprint required")?,
                                tx,
                                rx,
                            )
                            .await;
                    }
                    anyhow::ensure!(a.server_allows(&id, "allow_file"),"file sharing disabled");
                    if value["channel"] != "file" {
                        bail!("unknown stream channel")
                    };
                    let _permit = a.clipboard.slots.clone().acquire_owned().await?;
                    let request: Request = serde_json::from_value(value["request"].clone())?;
                    a.clipboard
                        .limiter
                        .acquire(request.length.min(CHUNK), c.rtt())
                        .await?;
                    let source = a
                        .clipboard
                        .history
                        .lock()
                        .unwrap()
                        .iter()
                        .find(|(time, s)| {
                            time.elapsed().as_secs() < 10
                                && s.offer.generation == request.generation
                        })
                        .map(|(_, s)| s.clone())
                        .or_else(|| a.clipboard.source.lock().unwrap().clone())
                        .context("no exported clipboard offer")?;
                    let result = tokio::task::spawn_blocking(move || source.read(&request)).await?;
                    anyhow::ensure!(a.server_allows(&id,"allow_file") &&
                        a.peer_connection(&id)?.stable_id()==c.stable_id(),"clipboard session revoked");
                    match result {
                        Ok(bytes) => {
                            write_frame(
                                &mut tx,
                                &Reply {
                                    length: bytes.len() as u32,
                                    hash: blake3::hash(&bytes).to_hex().to_string(),
                                    error: None,
                                },
                            )
                            .await?;
                            tx.write_all(&bytes).await?;
                        }
                        Err(e) => {
                            write_frame(
                                &mut tx,
                                &Reply {
                                    length: 0,
                                    hash: String::new(),
                                    error: Some(e.to_string()),
                                },
                            )
                            .await?;
                        }
                    };
                    tx.finish()?;
                    Ok(())
                }
                .await;
                if let Err(e) = result {
                    tracing::warn!(event="file_stream",error=%e);
                }
            });
        }
    }
}

#[tokio::test]
async fn revoked_clipboard_cannot_serve_cached_bytes() {
    let allowed=Arc::new(std::sync::atomic::AtomicBool::new(true));
    let flag=allowed.clone();
    let reader=RemoteReader {
        revision:1, clock:Default::default(), generation:"test".into(),
        cache:Mutex::new([(0,(0,b"sample".to_vec()))].into()),
        allowed:Arc::new(move ||flag.load(Ordering::Acquire)),
        connect:Arc::new(||panic!("cache hit should not dial")),
        handle:tokio::runtime::Handle::current(),progress:Default::default(),
    };
    assert_eq!(reader.read_at(0,0,6).unwrap(),b"sample");
    allowed.store(false,Ordering::Release);
    assert!(reader.read_at(0,0,6).is_err());
}
