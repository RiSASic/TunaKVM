use super::*;
use crate::services::*;
type Reader = Option<(String, Arc<dyn ReadAt>)>;
pub struct Clipboard {
    system: Arc<System>,
    reader: Arc<Mutex<Reader>>,
    callback: PathBuf,
    stopped: Arc<AtomicBool>,
    last: Arc<Mutex<i64>>,
}
impl Clipboard {
    pub fn start(
        system: Arc<System>,
        tx: tokio::sync::mpsc::Sender<ClipboardSnapshot>,
    ) -> Result<Arc<Self>> {
        use std::os::unix::fs::PermissionsExt;
        let path = system
            .socket
            .with_file_name(format!("tkclip-{}.sock", std::process::id()));
        let listener = std::os::unix::net::UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        listener.set_nonblocking(true)?;
        let stopped = Arc::new(AtomicBool::new(false));
        let reader = Arc::new(Mutex::new(None::<(String, Arc<dyn ReadAt>)>));
        let done = stopped.clone();
        let source = reader.clone();
        std::thread::spawn(move || {
            while !done.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut io, _)) => {
                        let _ = io.set_read_timeout(Some(Duration::from_secs(2)));
                        let source = source.lock().unwrap().clone();
                        std::thread::spawn(move || {
                            let result: Result<()> = (|| {
                                let request: Value = serde_json::from_slice(&read(&mut io)?)?;
                                let (generation, reader) =
                                    source.context("clipboard promise expired")?;
                                ensure!(
                                    request["generation"] == generation,
                                    "clipboard generation mismatch"
                                );
                                let length = request["length"].as_u64().context("length")?;
                                ensure!(length <= 262144, "clipboard read limit");
                                let bytes = reader.read_at(
                                    request["id"].as_u64().context("id")? as u32,
                                    request["offset"].as_u64().context("offset")?,
                                    length as u32,
                                )?;
                                io.write_all(&(bytes.len() as u32).to_le_bytes())?;
                                io.write_all(&bytes)?;
                                Ok(())
                            })();
                            if let Err(e) = result {
                                tracing::warn!(event="promise_read",error=%e);
                            }
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(50))
                    }
                    Err(_) => break,
                }
            }
        });
        let last = Arc::new(Mutex::new(-1));
        let this = Arc::new(Self {
            system,
            reader,
            callback: path,
            stopped,
            last,
        });
        let weak = Arc::downgrade(&this);
        std::thread::spawn(move || loop {
            let Some(this) = weak.upgrade() else { break };
            if this.stopped.load(Ordering::Acquire) {
                break;
            }
            if let Ok(v) = this.system.rpc("clipboard.read", json!({})) {
                let change = v["change"].as_i64().unwrap_or(-1);
                if *this.last.lock().unwrap() != change {
                    *this.last.lock().unwrap() = change;
                    let text = v["text"].as_str().unwrap_or("");
                    let mut formats = Vec::new();
                    if !text.is_empty() {
                        formats.push((
                            "CF_UNICODETEXT".into(),
                            text.encode_utf16()
                                .chain(Some(0))
                                .flat_map(u16::to_le_bytes)
                                .collect(),
                        ));
                    }
                    if v["has_png"] == true {
                        if let Ok(mut io) = this.system.connect("clipboard.png", json!({})) {
                            if let Ok(png) = read(&mut io) {
                                if !png.is_empty() {
                                    formats.push(("PNG".into(), png));
                                }
                            }
                        }
                    }
                    let roots: Vec<PathBuf> = v["files"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(|p| p.as_str().map(PathBuf::from))
                                .collect()
                        })
                        .unwrap_or_default();
                    if !formats.is_empty() || !roots.is_empty() {
                        let _ = tx.try_send(ClipboardSnapshot { roots, formats });
                    }
                }
            }
            drop(this);
            std::thread::sleep(Duration::from_millis(400));
        });
        Ok(this)
    }
}
impl ClipboardService for Clipboard {
    fn publish(&self, offer: ClipboardOffer, reader: Arc<dyn ReadAt>) -> Result<()> {
        if !offer.files.is_empty() {
            *self.reader.lock().unwrap() = Some((offer.generation.clone(), reader));
            self.system.rpc(
                "clipboard.promise",
                json!({"generation":offer.generation,"files":offer.files,"socket":self.callback}),
            )?;
        } else {
            let format = offer
                .formats
                .iter()
                .find(|f| ["PNG", "TunaKVM.DibPng"].contains(&f.name.as_str()))
                .or_else(|| offer.formats.iter().find(|f| f.name == "CF_UNICODETEXT"))
                .context("no supported clipboard format")?;
            ensure!(format.size <= 16 * 1024 * 1024, "clipboard byte limit");
            let mut bytes = Vec::new();
            while bytes.len() < format.size as usize {
                let block = reader.read_at(
                    format.id,
                    bytes.len() as u64,
                    ((format.size as usize - bytes.len()).min(262144)) as u32,
                )?;
                ensure!(!block.is_empty(), "clipboard truncated");
                bytes.extend(block);
            }
            if format.name == "CF_UNICODETEXT" {
                ensure!(bytes.len() % 2 == 0, "UTF16 alignment");
                let units: Vec<_> = bytes
                    .chunks_exact(2)
                    .map(|b| u16::from_le_bytes(b.try_into().unwrap()))
                    .take_while(|u| *u != 0)
                    .collect();
                self.system.rpc(
                    "clipboard.text",
                    json!({"text":String::from_utf16(&units)?}),
                )?;
            } else {
                let mut io = self.system.connect("clipboard.image", json!({}))?;
                io.write_all(&(bytes.len() as u32).to_le_bytes())?;
                io.write_all(&bytes)?;
                let v: Value = serde_json::from_slice(&read(&mut io)?)?;
                ensure!(v["result"] == true, "NSPasteboard PNG publish failed");
            }
        }
        let status = self.system.rpc("clipboard.read", json!({}))?;
        *self.last.lock().unwrap() = status["change"].as_i64().unwrap_or(-1);
        Ok(())
    }
    fn stop(&self) -> Result<()> {
        self.stopped.store(true, Ordering::Release);
        self.reader.lock().unwrap().take();
        let _ = std::fs::remove_file(&self.callback);
        Ok(())
    }
    fn clear_cache(&self) -> Result<()> {
        Ok(())
    }
}
impl Drop for Clipboard {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
