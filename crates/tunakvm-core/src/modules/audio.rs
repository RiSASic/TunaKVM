use crate::runtime::App;
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
};
use tunakvm_platform::services::*;
pub type CodecFactory = Arc<dyn Fn() -> Result<Box<dyn AudioCodec>> + Send + Sync>;
use tunakvm_protocol::audio::{Cursor, Header, OPUS, PCM, SILENCE};
pub struct AudioState {
    streams: Mutex<HashMap<(String, u32), Cursor>>,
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
            streams: Default::default(),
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
        if !s.microphone {s.input=None;}
        s.capture = s.send_enabled;
        s.mute_local = s.mute_local_on_send;
        s.route = match (s.receive_enabled, s.route.as_str()) {
            (false, _) => "local",
            (true, "focus") => "focus",
            (true, _) => "mix",
        }.into();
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
    pub(crate) fn reset(&self, peer: &str) {
        self.streams.lock().unwrap().retain(|(p, _), _| p != peer);
        let mut codecs = self.codecs.lock().unwrap();
        for id in [1, 2] {
            codecs.remove(&format!("{peer}/{id}"));
        }
        if let Some(service) = self.service.get() {
            service.reset_peer(peer);
        }
    }
    pub fn receive(&self, peer: &str, bytes: &[u8]) -> Result<()> {
        if !self.settings.lock().unwrap().receive_enabled {
            return Ok(());
        }
        let (header, payload) = Header::read(bytes)?;
        let stream = header.stream;
        let Some(reset) = self
            .streams
            .lock()
            .unwrap()
            .entry((peer.into(), stream))
            .or_default()
            .accept(header)
        else {
            return Ok(());
        };
        let key = format!("{peer}/{stream}");
        if reset {
            self.codecs.lock().unwrap().remove(&key);
            if stream == 1 {
                if let Some(service) = self.service.get() {
                    service.reset_peer(peer);
                }
            }
            tracing::info!(event = "audio_stream_start", stream, epoch = header.epoch);
        }
        let samples: Vec<f32> = match header.codec {
            PCM => payload
                .chunks_exact(2)
                .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.)
                .collect(),
            SILENCE => vec![0.; 480],
            OPUS => self
                .codec(&key, false, payload, &[])?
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
                epoch: header.epoch,
                seq: header.seq,
                timestamp_us: header.at,
                samples,
            },
        )
    }
}
impl App {
    pub async fn audio_events(self: Arc<Self>, mut rx: tokio::sync::mpsc::Receiver<AudioFrame>) {
        let mut previous = 0;
        while let Some(frame) = rx.recv().await {
            let settings = self.audio.settings.lock().unwrap().clone();
            if !settings.send_enabled {
                continue;
            }
            if previous != frame.epoch {
                self.audio.codecs.lock().unwrap().remove("encoder");
                previous = frame.epoch;
            }
            let header = Header {
                stream: frame.stream,
                epoch: frame.epoch,
                seq: frame.seq,
                at: frame.timestamp_us,
                codec: PCM,
            };
            let silent = frame.stream == 1
                && frame.samples.len() == 480
                && frame.samples.iter().all(|x| *x == 0.);
            let mut pcm = None;
            let mut opus = None;
            for (connection, can_decode) in self.audio_targets(settings.route == "focus") {
                let packet = if silent {
                    pcm.get_or_insert_with(|| {
                        Header {
                            codec: SILENCE,
                            ..header
                        }
                        .encode(&[])
                    })
                } else if settings.codec == "opus" && can_decode {
                    if opus.is_none() {
                        match self.audio.codec("encoder", true, &[], &frame.samples) {
                            Ok(payload) => {
                                opus = Some(
                                    Header {
                                        codec: OPUS,
                                        ..header
                                    }
                                    .encode(&payload),
                                )
                            }
                            Err(error) => {
                                tracing::warn!(event="audio_encode",%error);
                                continue;
                            }
                        }
                    }
                    opus.as_ref().unwrap()
                } else {
                    pcm.get_or_insert_with(|| {
                        header.encode(
                            &frame
                                .samples
                                .iter()
                                .flat_map(|s| ((s.clamp(-1., 1.) * 32767.) as i16).to_le_bytes())
                                .collect::<Vec<_>>(),
                        )
                    })
                };
                if packet.len() > 1200 {
                    tracing::warn!(event = "audio_packet_too_large");
                    continue;
                }
                if let Err(e) = connection.send_datagram(packet.clone().into()) {
                    tracing::debug!(event="audio_send",error=%e);
                }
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
            self.audio.configure(settings.clone())?;
            *live = true;
            if local {
                let path = self.config.identity_dir.join("audio-preferences.json");
                let tmp = path.with_extension("json.tmp");
                std::fs::write(&tmp, serde_json::to_vec_pretty(&settings)?)?;
                std::fs::rename(tmp, path)?;
            }
            Ok(())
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
                if !s.send_enabled {
                    s.microphone=false;
                    s.input=None;
                }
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
                s.route = mode.into();
                s.receive_enabled = mode != "local";
                apply(s)?;
                service.status()
            }
            "audio.configure" => {
                let mut s: AudioSettings = serde_json::from_value(p.clone())?;
                if !local && s.microphone {
                    let active=self.audio.settings.lock().unwrap();
                    anyhow::ensure!(active.microphone && active.send_enabled && active.input==s.input,
                        "microphone capture requires local consent");
                }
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
