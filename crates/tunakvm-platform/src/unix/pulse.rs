//! PulseAudio/PipeWire-Pulse PCM bridge. Child processes and mute snapshots are owned.
use crate::services::*;
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};
struct Capture {
    child: std::process::Child,
    join: Option<std::thread::JoinHandle<()>>,
}
struct State {
    settings: AudioSettings,
    capture: Option<Capture>,
    outputs: std::collections::BTreeMap<String, std::process::Child>,
    mute: Option<bool>,
}
pub struct Pulse {
    state: Mutex<State>,
    tx: tokio::sync::mpsc::Sender<AudioFrame>,
    captured: Arc<AtomicU64>,
    rendered: AtomicU64,
}
fn pactl(args: &[&str]) -> Result<String> {
    let o = std::process::Command::new("pactl").args(args).output()?;
    ensure!(
        o.status.success(),
        "pactl: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    Ok(String::from_utf8(o.stdout)?)
}
impl Pulse {
    pub fn new(tx: tokio::sync::mpsc::Sender<AudioFrame>) -> Result<Arc<Self>> {
        pactl(&["info"])?;
        Ok(Arc::new(Self {
            state: Mutex::new(State {
                settings: Default::default(),
                capture: None,
                outputs: Default::default(),
                mute: None,
            }),
            tx,
            captured: Arc::new(AtomicU64::new(0)),
            rendered: AtomicU64::new(0),
        }))
    }
    fn clear(state: &mut State) {
        if let Some(mut c) = state.capture.take() {
            let _ = c.child.kill();
            let _ = c.child.wait();
            if let Some(j) = c.join.take() {
                let _ = j.join();
            }
        }
        for (_, mut child) in std::mem::take(&mut state.outputs) {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(mute) = state.mute.take() {
            let _ = pactl(&[
                "set-sink-mute",
                "@DEFAULT_SINK@",
                if mute { "1" } else { "0" },
            ]);
        }
    }
}
impl AudioService for Pulse {
    fn devices(&self) -> Result<Vec<AudioDevice>> {
        let mut all = Vec::new();
        for (kind, flow) in [("sinks", "render"), ("sources", "capture")] {
            let default = pactl(&[if kind == "sinks" {
                "get-default-sink"
            } else {
                "get-default-source"
            }])?;
            let v: Value = serde_json::from_str(&pactl(&["-f", "json", "list", kind])?)?;
            for d in v.as_array().context("Pulse device list")? {
                let id = d["name"].as_str().context("Pulse device name")?.to_string();
                all.push(AudioDevice {
                    default: id == default.trim(),
                    id,
                    name: d["description"].as_str().unwrap_or("").into(),
                    flow: flow.into(),
                });
            }
        }
        Ok(all)
    }
    fn configure(&self, s: AudioSettings) -> Result<()> {
        ensure!(
            s.peers
                .values()
                .all(|p| p.gain.is_finite() && (0.0..=2.0).contains(&p.gain)),
            "invalid peer gain"
        );
        ensure!(
            s.codec == "pcm",
            "Pulse adapter supports PCM; Opus codec not loaded"
        );
        let mut state = self.state.lock().unwrap();
        Self::clear(&mut state);
        if s.send_enabled {
            let input = if s.microphone {
                s.input
                    .clone()
                    .unwrap_or(pactl(&["get-default-source"])?.trim().into())
            } else {
                format!("{}.monitor", pactl(&["get-default-sink"])?.trim())
            };
            let mut child = std::process::Command::new("parec")
                .args([
                    "--raw",
                    "--format=float32le",
                    "--rate=48000",
                    "--channels=2",
                    "--latency-msec=10",
                    "--device",
                    &input,
                ])
                .stdout(std::process::Stdio::piped())
                .spawn()?;
            let mut out = child.stdout.take().context("Pulse capture stdout")?;
            let tx = self.tx.clone();
            let count = self.captured.clone();
            let join = std::thread::spawn(move || {
                let mut seq = 0;
                let mut b = [0u8; 1920];
                while out.read_exact(&mut b).is_ok() {
                    let samples = b
                        .chunks_exact(4)
                        .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
                        .collect();
                    seq += 1;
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
                    count.fetch_add(240, Ordering::Relaxed);
                }
            });
            state.capture = Some(Capture {
                child,
                join: Some(join),
            });
            if s.mute_local_on_send {
                let old = pactl(&["get-sink-mute", "@DEFAULT_SINK@"])?;
                state.mute = Some(old.trim().ends_with("yes"));
                pactl(&["set-sink-mute", "@DEFAULT_SINK@", "1"])?;
            }
        }
        state.settings = s;
        Ok(())
    }
    fn receive(&self, peer: String, frame: AudioFrame) -> Result<()> {
        let mut state = self.state.lock().unwrap();
        if !state.settings.receive_enabled {
            return Ok(());
        }
        let options = state.settings.peers.get(&peer).cloned().unwrap_or_default();
        if options.mute {
            return Ok(());
        }
        if !state.outputs.contains_key(&peer) {
            let output = options.output.or_else(|| state.settings.output.clone());
            let mut cmd = std::process::Command::new("pacat");
            cmd.args([
                "--playback",
                "--raw",
                "--format=float32le",
                "--rate=48000",
                "--channels=2",
                "--latency-msec=10",
            ]);
            if let Some(device) = output {
                cmd.args(["--device", &device]);
            }
            state.outputs.insert(
                peer.clone(),
                cmd.stdin(std::process::Stdio::piped()).spawn()?,
            );
        }
        let child = state.outputs.get_mut(&peer).unwrap();
        let bytes: Vec<_> = frame
            .samples
            .iter()
            .flat_map(|v| (v * options.gain).clamp(-1., 1.).to_le_bytes())
            .collect();
        child
            .stdin
            .as_mut()
            .context("Pulse playback stdin")?
            .write_all(&bytes)?;
        self.rendered
            .fetch_add((frame.samples.len() / 2) as u64, Ordering::Relaxed);
        Ok(())
    }
    fn status(&self) -> Result<Value> {
        let s = self.state.lock().unwrap();
        Ok(
            json!({"send_enabled":s.settings.send_enabled,"receive_enabled":s.settings.receive_enabled,"capture_active":s.capture.is_some(),"captured_frames":self.captured.load(Ordering::Relaxed),"rendered_frames":self.rendered.load(Ordering::Relaxed),"outputs":s.outputs.keys().collect::<Vec<_>>(),"backend":"pulse_pcm"}),
        )
    }
    fn stop(&self) -> Result<()> {
        Self::clear(&mut self.state.lock().unwrap());
        Ok(())
    }
}
impl Drop for Pulse {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
