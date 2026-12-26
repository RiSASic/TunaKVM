//! Unix media processes use binary elementary streams, never JSON encoded media.
use crate::video::{VideoService, VideoSpec};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
};
pub struct NativeVideo {
    desktop: Arc<dyn crate::traits::Desktop>,
    child: Mutex<Option<Child>>,
    tx: Mutex<Option<std::sync::mpsc::SyncSender<Vec<u8>>>>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    running: Arc<AtomicBool>,
    frames: Arc<AtomicU64>,
    error: Arc<Mutex<String>>,
    codec: Mutex<String>,
}
impl NativeVideo {
    pub fn new(desktop: Arc<dyn crate::traits::Desktop>) -> Arc<Self> {
        Arc::new(Self {
            desktop,
            child: Default::default(),
            tx: Default::default(),
            thread: Default::default(),
            running: Default::default(),
            frames: Default::default(),
            error: Default::default(),
            codec: Default::default(),
        })
    }
}
impl VideoService for NativeVideo {
    fn fork(&self) -> Result<Arc<dyn VideoService>> {
        Ok(Self::new(self.desktop.clone()))
    }
    fn readiness(&self) -> Result<Value> {
        let status = Command::new("ffplay")
            .arg("-version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        Ok(
            json!({"ready":status.success(),"virtual_display":false,"hardware_encoding":false,"encoder":"libx264","codecs":["h264","hevc"],"max_displays":16}),
        )
    }
    fn displays(&self) -> Result<Vec<tunakvm_protocol::display::DisplayResource>> {
        #[cfg(target_os = "linux")]
        {
            use tunakvm_protocol::display::*;
            // Reuse the active desktop. A second input worker can steal grabs.
            return Ok(self.desktop.topology()?
                .into_iter()
                .map(|m| DisplayResource {
                    display_id: m.name,
                    virtual_display: false,
                    spec: DisplaySpec {
                        width: m.physical[0],
                        height: m.physical[1],
                        dpi: m.dpi[0],
                        // Xvfb reports 0 Hz. The stream still needs a negotiated cadence.
                        refresh_millihz: if m.refresh_hz == 0 {60_000} else {m.refresh_hz.clamp(24,240) * 1000},
                        rotation: if m.physical[0] > m.physical[1] {
                            Rotation::Landscape
                        } else {
                            Rotation::Portrait
                        },
                    },
                    sink_peer_id: None,
                    streaming: false,
                    generation: 0,
                })
                .collect());
        }
        #[cfg(not(target_os = "linux"))]
        anyhow::bail!("use native macOS video adapter")
    }
    fn capture(
        &self,
        spec: VideoSpec,
        frames: tokio::sync::watch::Sender<Option<Arc<Vec<u8>>>>,
    ) -> Result<()> {
        spec.validate()?;
        ensure!(
            self.child.lock().unwrap().is_none(),
            "video already running"
        );
        let display = std::env::var("DISPLAY").context("X11 DISPLAY missing")?;
        let bounds = self
            .displays()?
            .into_iter()
            .find(|d| Some(&d.display_id) == spec.display_id.as_ref())
            .context("capture display missing")?;
        let query = Command::new("xrandr").arg("--query").output()?;
        let text = String::from_utf8(query.stdout)?;
        let line = text
            .lines()
            .find(|l| l.starts_with(&format!("{} connected", bounds.display_id)))
            .context("capture output disconnected")?;
        let geometry = line
            .split_whitespace()
            .find(|s| s.starts_with(&format!("{}x{}", spec.width, spec.height)))
            .context("capture geometry changed")?;
        let coords = &geometry[format!("{}x{}", spec.width, spec.height).len()..];
        ensure!(coords.starts_with(['+', '-']), "invalid capture geometry");
        let split = coords[1..].find(['+', '-']).context("invalid geometry")? + 1;
        let origin = format!(
            "{}+{},{}",
            display,
            coords[..split].parse::<i32>()?,
            coords[split..].parse::<i32>()?
        );
        let hevc = spec.codec == "hevc";
        let mut child = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-loglevel",
                "error",
                "-f",
                "x11grab",
                "-framerate",
                "60",
                "-video_size",
                &format!("{}x{}", spec.width, spec.height),
                "-i",
                &origin,
                "-an",
                "-c:v",
                if hevc { "libx265" } else { "libx264" },
                "-preset",
                "ultrafast",
                "-tune",
                "zerolatency",
                "-g",
                "1",
                "-pix_fmt",
                "yuv420p",
                if hevc { "-x265-params" } else { "-x264-params" },
                if hevc {
                    "aud=1:repeat-headers=1:keyint=1:log-level=error:pools=2"
                } else {
                    "aud=1:repeat-headers=1"
                },
                "-f",
                if hevc { "hevc" } else { "h264" },
                "pipe:1",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        let mut output = child.stdout.take().context("capture pipe missing")?;
        *self.child.lock().unwrap() = Some(child);
        *self.codec.lock().unwrap() = spec.codec;
        self.running.store(true, Ordering::Release);
        let running = self.running.clone();
        let count = self.frames.clone();
        let error = self.error.clone();
        *self.thread.lock().unwrap() = Some(std::thread::spawn(move || {
            let result = (|| -> Result<()> {
                let mut bytes = Vec::new();
                let mut buffer = [0u8; 65536];
                let clock = std::time::Instant::now();
                loop {
                    let n = output.read(&mut buffer)?;
                    if n == 0 {
                        break;
                    }
                    bytes.extend_from_slice(&buffer[..n]);
                    ensure!(
                        bytes.len() <= 32 * 1024 * 1024,
                        "encoder access unit too large"
                    );
                    loop {
                        let next = (5..bytes.len().saturating_sub(4))
                            .find(|i| bytes[*i..*i + 5] == [0, 0, 0, 1, if hevc { 70 } else { 9 }]);
                        let Some(next) = next else { break };
                        let unit: Vec<_> = bytes.drain(..next).collect();
                        let mut packet = vec![if hevc { 5 } else { 4 }];
                        packet.extend(
                            ((clock.elapsed().as_nanos() / 100).min(i64::MAX as u128) as i64)
                                .to_le_bytes(),
                        );
                        packet.extend(unit);
                        frames.send_replace(Some(Arc::new(packet)));
                        count.fetch_add(1, Ordering::Relaxed);
                    }
                }
                Ok(())
            })();
            if let Err(e) = result {
                *error.lock().unwrap() = format!("{e:#}");
            }
            running.store(false, Ordering::Release);
        }));
        Ok(())
    }
    fn render(&self, spec: VideoSpec) -> Result<()> {
        spec.validate()?;
        ensure!(
            self.child.lock().unwrap().is_none(),
            "renderer already active"
        );
        ensure!(spec.codec != "lossless", "Unix sink requires H264/HEVC");
        let mut cmd = Command::new("ffplay");
        cmd.args([
            "-autoexit",
            "-loglevel",
            "error",
            "-fflags",
            "nobuffer",
            "-flags",
            "low_delay",
            "-framedrop",
            "-analyzeduration",
            "0",
            "-probesize",
            "32",
            "-window_title",
            "TunaKVM Display",
            "-f",
            if spec.codec == "hevc" { "hevc" } else { "h264" },
            "-i",
            "pipe:0",
            "-autoexit",
        ]);
        if spec.presentation == "takeover" {
            cmd.args(["-fs", "-alwaysontop", "-noborder"]);
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()?;
        let mut input = child.stdin.take().context("render pipe missing")?;
        *self.child.lock().unwrap() = Some(child);
        *self.codec.lock().unwrap() = spec.codec;
        let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(3);
        *self.tx.lock().unwrap() = Some(tx);
        self.running.store(true, Ordering::Release);
        let running = self.running.clone();
        let count = self.frames.clone();
        let error = self.error.clone();
        *self.thread.lock().unwrap() = Some(std::thread::spawn(move || {
            for packet in rx {
                if packet.len() < 10 || ![4, 5].contains(&packet[0]) {
                    *error.lock().unwrap() = "invalid compressed frame".into();
                    break;
                }
                if let Err(e) = input.write_all(&packet[9..]) {
                    *error.lock().unwrap() = e.to_string();
                    break;
                }
                let _ = input.flush();
                count.fetch_add(1, Ordering::Relaxed);
            }
            running.store(false, Ordering::Release);
        }));
        Ok(())
    }
    fn present(&self, frame: Vec<u8>) -> Result<()> {
        match self
            .tx
            .lock()
            .unwrap()
            .as_ref()
            .context("renderer inactive")?
            .try_send(frame)
        {
            Ok(()) | Err(std::sync::mpsc::TrySendError::Full(_)) => Ok(()),
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                anyhow::bail!("renderer stopped")
            }
        }
    }
    fn stop(&self) -> Result<()> {
        self.tx.lock().unwrap().take();
        if let Some(mut child) = self.child.lock().unwrap().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(thread) = self.thread.lock().unwrap().take() {
            let _ = thread.join();
        }
        self.running.store(false, Ordering::Release);
        Ok(())
    }
    fn status(&self) -> Value {
        if let Some(child) = self.child.lock().unwrap().as_mut() {
            if let Ok(Some(status)) = child.try_wait() {
                self.running.store(false, Ordering::Release);
                if !status.success() {
                    *self.error.lock().unwrap() = format!("media process exited: {status}");
                }
            }
        }
        json!({"running":self.running.load(Ordering::Acquire),"frames":self.frames.load(Ordering::Relaxed),"codec":*self.codec.lock().unwrap(),"hardware_encoding":false,"hardware_decoding":false,"last_error":*self.error.lock().unwrap()})
    }
}
impl Drop for NativeVideo {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
