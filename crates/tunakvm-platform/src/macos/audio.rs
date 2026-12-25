use super::*;
use crate::services::*;
pub struct Audio {
    status: Arc<StatusCache>,
    system: Arc<System>,
    settings: Mutex<AudioSettings>,
    media: Mutex<std::collections::BTreeMap<String, UnixStream>>,
    capture: Mutex<Option<UnixStream>>,
    worker: Mutex<Option<std::thread::JoinHandle<()>>>,
}
impl Audio {
    pub fn new(
        system: Arc<System>,
        tx: tokio::sync::mpsc::Sender<AudioFrame>,
    ) -> Result<Arc<Self>> {
        let mut io = system.connect("audio.subscribe", json!({}))?;
        let capture = io.try_clone()?;
        let worker = std::thread::spawn(move || {
            let mut seq = 0;
            while let Ok(data) = read(&mut io) {
                if data.len() % 8 != 0 {
                    continue;
                }
                for chunk in data.chunks(1920) {
                    seq += 1;
                    let samples = chunk
                        .chunks_exact(4)
                        .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
                        .collect();
                    let timestamp_us = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_micros() as u64;
                    let _ = tx.try_send(AudioFrame {
                        epoch:1,
                        stream: 1,
                        seq,
                        timestamp_us,
                        samples,
                    });
                }
            }
        });
        Ok(Arc::new(Self {
            status: StatusCache::poll(&system, "audio.status", json!({})),
            system,
            settings: Mutex::new(Default::default()),
            media: Mutex::new(Default::default()),
            capture: Mutex::new(Some(capture)),
            worker: Mutex::new(Some(worker)),
        }))
    }
}
impl AudioService for Audio {
    fn devices(&self) -> Result<Vec<AudioDevice>> {
        Ok(serde_json::from_value(
            self.system.rpc("audio.devices", json!({}))?,
        )?)
    }
    fn configure(&self, s: AudioSettings) -> Result<()> {
        ensure!(
            s.codec == "pcm",
            "macOS native bridge currently supports PCM audio"
        );
        ensure!(
            s.output.is_none() && matches!(s.input.as_deref(), None | Some("mic-default")),
            "macOS explicit endpoint routing unavailable"
        );
        ensure!(
            s.peers
                .values()
                .all(|p| p.gain.is_finite() && (0.0..=2.0).contains(&p.gain) && p.output.is_none()),
            "invalid gain or unsupported endpoint routing"
        );
        self.media.lock().unwrap().clear();
        let status = self.system
            .rpc("audio.configure", serde_json::to_value(&s)?)?;
        *self.settings.lock().unwrap() = s;
        self.status.set(status);
        Ok(())
    }
    fn receive(&self, peer: String, frame: AudioFrame) -> Result<()> {
        let settings = self.settings.lock().unwrap().clone();
        if !settings.receive_enabled {
            return Ok(());
        }
        let p = settings.peers.get(&peer).cloned().unwrap_or_default();
        if p.mute {
            return Ok(());
        }
        let mut all = self.media.lock().unwrap();
        if !all.contains_key(&peer) {
            all.insert(
                peer.clone(),
                self.system
                    .connect("audio.push", json!({"peer":peer,"gain":p.gain}))?,
            );
        }
        let io = all.get_mut(&peer).unwrap();
        let bytes: Vec<_> = frame.samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        if let Err(err) = io.write_all(&(bytes.len() as u32).to_le_bytes())
            .and_then(|_|io.write_all(&bytes)) {
            all.remove(&peer);
            return Err(err.into());
        }
        Ok(())
    }
    fn status(&self) -> Result<Value> {
        let mut snapshot = self.status.get().unwrap_or_else(|| json!({}));
        snapshot["settings"] = serde_json::to_value(self.settings.lock().unwrap().clone())?;
        Ok(snapshot)
    }
    fn stop(&self) -> Result<()> {
        self.system.rpc("audio.stop", json!({}))?;
        self.media.lock().unwrap().clear();
        if let Ok(status) = self.system.rpc("audio.status", json!({})) {
            self.status.set(status);
        } else {
            self.status.invalidate();
        }
        Ok(())
    }
}
impl Drop for Audio {
    fn drop(&mut self) {
        let _ = self.stop();
        if let Some(io) = self.capture.lock().unwrap().take() {
            let _ = io.shutdown(std::net::Shutdown::Both);
        }
        if let Some(j) = self.worker.lock().unwrap().take() {
            let _ = j.join();
        }
    }
}
