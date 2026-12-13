use crate::runtime::App;
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
};
use tunakvm_platform::services::*;
pub type CodecFactory = Arc<dyn Fn() -> Result<Box<dyn AudioCodec>> + Send + Sync>;
pub struct AudioState {
    pub service: OnceLock<Arc<dyn AudioService>>,
    pub factory: OnceLock<CodecFactory>,
    pub settings: Mutex<AudioSettings>,
    // Once a live request arrives, delayed startup retries must never overwrite it.
    live_configuration: Mutex<bool>,
    codecs: Mutex<HashMap<String, Box<dyn AudioCodec>>>,
    pub mic: tokio::sync::broadcast::Sender<Vec<u8>>,
}
impl Default for AudioState {
    fn default() -> Self {
        Self {
            service: OnceLock::new(),
            factory: OnceLock::new(),
            settings: Mutex::new(AudioSettings::default()),
            live_configuration: Mutex::new(false),
            codecs: Mutex::new(HashMap::new()),
            mic: tokio::sync::broadcast::channel(32).0,
        }
    }
}
impl AudioState {
    fn codec(&self, key: &str, encode: bool, bytes: &[u8], samples: &[f32]) -> Result<Vec<u8>> {
        let mut codecs = self.codecs.lock().unwrap();
        if !codecs.contains_key(key) {
            codecs.insert(
                key.into(),
                self.factory
                    .get()
                    .context("Opus unavailable on this platform")?()?,
            );
        };
        let codec = codecs.get_mut(key).unwrap();
        if encode {
            codec.encode(samples)
        } else {
            let out = codec.decode(bytes)?;
            Ok(out.into_iter().flat_map(|s| s.to_le_bytes()).collect())
        }
    }
    pub fn configure(&self, mut s: AudioSettings) -> Result<()> {
        // Legacy capture/route fields are mirrored for existing scene snapshots only.
        s.capture = s.send_enabled;
        s.mute_local = s.mute_local_on_send;
        s.route = if s.receive_enabled { "mix" } else { "local" }.into();
        if s.codec == "opus" {
            let _ = self.factory.get().context("Opus unavailable")?()?;
        }
        self.service
            .get()
            .context("audio disabled")?
            .configure(s.clone())?;
        let changed_codec = self.settings.lock().unwrap().codec != s.codec;
        *self.settings.lock().unwrap() = s;
        if changed_codec {
            self.codecs.lock().unwrap().clear();
        }
        Ok(())
    }
    pub fn receive(&self, peer: &str, bytes: &[u8]) -> Result<()> {
        if !self.settings.lock().unwrap().receive_enabled {
            return Ok(());
        }
        if bytes.len() < 25 || bytes.len() > 1200 || &bytes[..4] != b"LKA1" {
            bail!("invalid audio datagram")
        };
        let stream = u32::from_le_bytes(bytes[4..8].try_into()?);
        if stream != 1 && stream != 2 {
            bail!("invalid audio stream ID")
        };
        let samples: Vec<f32> = match bytes[24] {
            0 => {
                if (bytes.len() - 25) % 4 != 0 {
                    bail!("invalid stereo PCM alignment")
                };
                bytes[25..]
                    .chunks_exact(2)
                    .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.)
                    .collect()
            }
            1 => self
                .codec(peer, false, &bytes[25..], &[])?
                .chunks_exact(4)
                .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
                .collect(),
            _ => bail!("unknown audio codec"),
        };
        if stream == 2 {
            let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
            let _ = self.mic.send(bytes);
            return Ok(());
        };
        self.service.get().context("audio disabled")?.receive(
            peer.into(),
            AudioFrame {
                stream,
                seq: u64::from_le_bytes(bytes[8..16].try_into()?),
                timestamp_us: u64::from_le_bytes(bytes[16..24].try_into()?),
                samples,
            },
        )
    }
}
impl App {
    pub async fn audio_events(self: Arc<Self>, mut rx: tokio::sync::mpsc::Receiver<AudioFrame>) {
        while let Some(frame) = rx.recv().await {
            let settings = self.audio.settings.lock().unwrap().clone();
            if !settings.send_enabled {
                continue;
            }
            let mut bytes = b"LKA1".to_vec();
            bytes.extend(frame.stream.to_le_bytes());
            bytes.extend(frame.seq.to_le_bytes());
            bytes.extend(frame.timestamp_us.to_le_bytes());
            bytes.push(if settings.codec == "opus" { 1 } else { 0 });
            let payload = if settings.codec == "opus" {
                self.audio.codec("encoder", true, &[], &frame.samples)
            } else {
                Ok(frame
                    .samples
                    .iter()
                    .flat_map(|s| ((s.clamp(-1., 1.) * 32767.) as i16).to_le_bytes())
                    .collect())
            };
            match payload {
                Ok(payload) => {
                    bytes.extend(payload);
                    if bytes.len() > 1200 {
                        tracing::warn!(event = "audio_packet_too_large");
                        continue;
                    };
                    let targets = self.audio_targets(false);
                    for c in targets {
                        if let Err(e) = c.send_datagram(bytes.clone().into()) {
                            tracing::debug!(event="audio_send",error=%e);
                        }
                    }
                }
                Err(e) => tracing::warn!(event="audio_encode",error=%e),
            }
        }
    }
    pub fn restore_audio_preferences(&self) -> Result<()> {
        let live = self.audio.live_configuration.lock().unwrap();
        if *live || self.stopping.load(std::sync::atomic::Ordering::Acquire) {
            return Ok(());
        }
        let path = self.config.identity_dir.join("audio-preferences.json");
        if !path.try_exists()? {
            return Ok(());
        }
        let mut settings: AudioSettings = serde_json::from_slice(&std::fs::read(path)?)?;
        // Microphone capture requires a fresh explicit action.
        if settings.microphone {
            settings.microphone = false;
            settings.send_enabled = false;
        }
        self.audio.configure(settings)
    }

    pub fn audio_rpc(&self, method: &str, p: Value) -> Result<Value> {
        self.audio_request(method, p, false)
    }

    pub(crate) fn audio_request(&self, method: &str, p: Value, local: bool) -> Result<Value> {
        let mut live = self.audio.live_configuration.lock().unwrap();
        let mut apply = |settings: AudioSettings| -> Result<()> {
            *live = true;
            if local {
                let path = self.config.identity_dir.join("audio-preferences.json");
                let tmp = path.with_extension("json.tmp");
                std::fs::write(&tmp, serde_json::to_vec_pretty(&settings)?)?;
                std::fs::rename(tmp, path)?;
            }
            self.audio.configure(settings)
        };
        let service = self.audio.service.get().context("audio disabled")?;
        match method {
            "audio.list-devices" => Ok(json!(service.devices()?)),
            "audio.status" => service.status(),
            "audio.set_transceiver" => {
                #[derive(serde::Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Transceiver {
                    send_enabled: bool,
                    receive_enabled: bool,
                    mute_local_on_send: Option<bool>,
                }
                let options: Transceiver = serde_json::from_value(p)?;
                let mut s = self.audio.settings.lock().unwrap().clone();
                s.send_enabled = options.send_enabled;
                s.receive_enabled = options.receive_enabled;
                s.microphone = false;
                if let Some(mute) = options.mute_local_on_send {
                    s.mute_local_on_send = mute;
                }
                apply(s)?;
                service.status()
            }
            "audio.route" => {
                let mut s = self.audio.settings.lock().unwrap().clone();
                let mode = p["mode"].as_str().context("mode required")?;
                if !["mix", "focus", "local"].contains(&mode) {
                    bail!("invalid legacy route");
                }
                s.receive_enabled = mode != "local";
                apply(s)?;
                service.status()
            }
            "audio.configure" => {
                let mut s: AudioSettings = serde_json::from_value(p.clone())?;
                if p.get("send_enabled").is_none() {
                    s.send_enabled = s.capture;
                }
                if p.get("receive_enabled").is_none() {
                    s.receive_enabled = s.route != "local";
                }
                if p.get("mute_local_on_send").is_none() {
                    s.mute_local_on_send = s.mute_local;
                }
                apply(s)?;
                service.status()
            }
            "audio.set-peer" => {
                let mut s = self.audio.settings.lock().unwrap().clone();
                let peer = p["peer"].as_str().context("peer required")?;
                let peer = s.peers.entry(peer.into()).or_default();
                if let Some(g) = p["gain"].as_f64() {
                    peer.gain = g as f32
                };
                if let Some(m) = p["mute"].as_bool() {
                    peer.mute = m
                };
                if let Some(o) = p["output"].as_str() {
                    peer.output = Some(o.into())
                };
                apply(s)?;
                service.status()
            }
            _ => bail!("unknown audio method"),
        }
    }
}
/// User-SID-only bridge for a virtual microphone adapter. Frames are 48 kHz f32 stereo.
pub async fn microphone_bridge<L: tunakvm_platform::traits::LocalListener>(
    mut listener: L,
    app: Arc<App>,
) -> Result<()> {
    use tokio::io::AsyncWriteExt;
    let permits = Arc::new(tokio::sync::Semaphore::new(2));
    let mut stop = app.shutdown.subscribe();
    loop {
        let mut io = tokio::select! {r=listener.accept()=>r?,_=stop.changed()=>return Ok(())};
        let Ok(permit) = permits.clone().try_acquire_owned() else {
            continue;
        };
        let mut receiver = app.audio.mic.subscribe();
        let mut shutdown = app.shutdown.subscribe();
        tokio::spawn(async move {
            let _permit = permit;
            let result:Result<()>=async{
   tunakvm_protocol::transport::write_frame(&mut io,&json!({"protocol":"tunakvm-microphone/1","sample_rate":48000,"channels":2,"sample_format":"f32le"})).await?;
   loop{let bytes=tokio::select!{r=receiver.recv()=>match r{Ok(b)=>b,Err(tokio::sync::broadcast::error::RecvError::Lagged(_))=>continue,Err(e)=>return Err(e.into())},_=shutdown.changed()=>return Ok(())};
    tokio::time::timeout(std::time::Duration::from_secs(1),async{io.write_u32_le(bytes.len()as u32).await?;io.write_all(&bytes).await}).await??;
   }
  }.await;
            if let Err(e) = result {
                tracing::debug!(event="microphone_bridge_closed",error=%e);
            }
        });
    }
}
