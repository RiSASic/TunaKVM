//! Native macOS services live in a user-session application, never in a privileged daemon.
use crate::{
    traits::*,
    video::{VideoService, VideoSpec},
};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tunakvm_protocol::display::*;
fn send(io: &mut UnixStream, v: &Value) -> Result<()> {
    let data = serde_json::to_vec(v)?;
    io.write_all(&(data.len() as u32).to_le_bytes())?;
    io.write_all(&data)?;
    Ok(())
}
fn read(io: &mut UnixStream) -> Result<Vec<u8>> {
    let mut n = [0; 4];
    io.read_exact(&mut n)?;
    let n = u32::from_le_bytes(n) as usize;
    ensure!(n > 0 && n <= 33_554_432, "native packet limit");
    let mut data = vec![0; n];
    io.read_exact(&mut data)?;
    Ok(data)
}
fn call(path: &std::path::Path, method: &str, p: Value) -> Result<Value> {
    let mut io = UnixStream::connect(path)
        .with_context(|| format!("native service unavailable: {}", path.display()))?;
    io.set_read_timeout(Some(Duration::from_secs(12)))?;
    io.set_write_timeout(Some(Duration::from_secs(2)))?;
    send(&mut io, &json!({"id":1,"method":method,"params":p}))?;
    let response: Value = serde_json::from_slice(&read(&mut io)?)?;
    if !response["error"].is_null() {
        anyhow::bail!("native {method}: {}", response["error"]);
    }
    Ok(response["result"].clone())
}
struct DisplayChild {
    child: std::process::Child,
    socket: PathBuf,
    id: u32,
    spec: DisplaySpec,
}
impl Drop for DisplayChild {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.socket);
    }
}
pub struct System {
    socket: PathBuf,
    displayd: PathBuf,
    seconds: u64,
    owned: Mutex<std::collections::BTreeMap<String, DisplayChild>>,
    next: AtomicU64,
}
impl System {
    pub fn rpc(&self, m: &str, p: Value) -> Result<Value> {
        call(&self.socket, m, p)
    }
    fn connect(&self, m: &str, p: Value) -> Result<UnixStream> {
        let mut io = UnixStream::connect(&self.socket)?;
        send(&mut io, &json!({"method":m,"params":p}))?;
        Ok(io)
    }
    fn spawn_display(&self, spec: &DisplaySpec) -> Result<DisplayChild> {
        spec.validate()?;
        let serial = self.next.fetch_add(1, Ordering::Relaxed);
        let socket = self
            .socket
            .with_file_name(format!("tkvd-{}-{serial}.sock", std::process::id()));
        let mut child = std::process::Command::new(&self.displayd)
            .args([
                "--socket",
                socket.to_str().context("socket UTF8")?,
                "--auto-exit-secs",
                &self.seconds.min(3600).to_string(),
                "--owner-pid",
                &std::process::id().to_string(),
            ])
            .stdout(std::process::Stdio::null())
            .spawn()?;
        let until = std::time::Instant::now() + Duration::from_secs(5);
        while !socket.exists() {
            if child.try_wait()?.is_some() {
                anyhow::bail!("displayd exited before ready");
            }
            if std::time::Instant::now() > until {
                let _ = child.kill();
                let _ = child.wait();
                anyhow::bail!("displayd ready timeout");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let result = call(
            &socket,
            "display.create",
            json!({"width":spec.width,"height":spec.height,"refresh_hz":spec.refresh_millihz as f64/1000.,"hidpi":spec.dpi>=144}),
        );
        // Take ownership before parsing so a malformed response cannot leak a display.
        let mut display = DisplayChild { child, socket, id: 0, spec: spec.clone() };
        display.id = result?["display_id"].as_u64().context("display ID missing")?.try_into()?;
        let until = std::time::Instant::now() + Duration::from_secs(3);
        loop {
            let screens: Vec<Monitor> = serde_json::from_value(self.rpc("topology", json!({}))?)?;
            if screens.iter().any(|m| m.name == display.id.to_string()) {
                return Ok(display);
            }
            ensure!(std::time::Instant::now() < until, "virtual display did not become active");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    fn actual(&self, id: &str) -> Result<u32> {
        if let Some(d) = self.owned.lock().unwrap().get(id) {
            return Ok(d.id);
        }
        Ok(id.parse()?)
    }
}
// Never hold the snapshot lock during a bridge call. Each service has at most
// one outstanding poll, and dropping the service retires its worker.
#[derive(Default)]
struct StatusCache {
    sample: Mutex<Option<(std::time::Instant, Value)>>,
    revision: AtomicU64,
}
impl StatusCache {
    fn poll(system: &System, method: &'static str, params: Value) -> Arc<Self> {
        let cache = Arc::new(Self::default());
        let weak = Arc::downgrade(&cache);
        let path = system.socket.clone();
        std::thread::spawn(move || {
            while let Some(cache) = weak.upgrade() {
                let revision = cache.revision.load(Ordering::Acquire);
                let start = std::time::Instant::now();
                let value = call(&path, method, params.clone());
                {
                    let mut sample = cache.sample.lock().unwrap();
                    if revision == cache.revision.load(Ordering::Acquire) {
                        *sample = value.ok().map(|v| (start, v));
                    }
                }
                drop(cache);
                std::thread::sleep(Duration::from_millis(250));
            }
        });
        cache
    }

    fn set(&self, value: Value) {
        let mut sample = self.sample.lock().unwrap();
        self.revision.fetch_add(1, Ordering::Release);
        *sample = Some((std::time::Instant::now(), value));
    }

    fn invalidate(&self) {
        let mut sample = self.sample.lock().unwrap();
        self.revision.fetch_add(1, Ordering::Release);
        *sample = None;
    }

    fn get(&self) -> Option<Value> {
        let sample = self.sample.try_lock().ok()?;
        let (time, value) = sample.as_ref()?;
        (time.elapsed() < Duration::from_secs(2)).then(|| value.clone())
    }
}

pub struct Native {
    generation:Arc<AtomicU64>,
    ready:Arc<AtomicBool>,
    status: Arc<StatusCache>,
    pub system: Arc<System>,
    stopped: Arc<AtomicBool>,
}
impl Native {
    pub fn start(
        tx: tokio::sync::mpsc::Sender<DesktopEvent>,
        seconds: Option<u64>,
        dwell_ms: u64,
    ) -> Result<Arc<Self>> {
        // LaunchServices starts the signed application in the logged-in user's session.
        let socket = std::env::var_os("TUNAKVM_MAC_SOCKET")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                std::env::temp_dir().join(format!("tk-native-{}.sock", std::process::id()))
            });
        let owner_lifetime = seconds.is_none();
        let seconds = seconds.unwrap_or(86400);
        if !socket.exists() {
            let mut launcher = if let Some(app) = std::env::var_os("TUNAKVM_MAC_APP") {
                let mut open = std::process::Command::new("/usr/bin/open");
                open.args(["-n", "-a"]).arg(app).arg("--args");
                open
            } else {
                std::process::Command::new(
                    std::env::current_exe()?.with_file_name("tunakvm-macos-bridge"),
                )
            };
            if owner_lifetime {
                launcher.arg("--follow-owner");
            }
            let mut child = launcher
                .arg("--serve")
                .arg("--socket")
                .arg(&socket)
                .arg("--auto-exit-secs")
                .arg(seconds.to_string())
                .arg("--owner-pid")
                .arg(std::process::id().to_string())
                .spawn()?;
            let until = std::time::Instant::now() + Duration::from_secs(8);
            while !socket.exists() {
                if let Some(status) = child.try_wait()? {
                    ensure!(status.success(), "macOS bridge exited: {status}");
                }
                if std::time::Instant::now() >= until {
                    let _ = child.kill();
                    let _ = child.wait();
                    anyhow::bail!("macOS bridge socket timeout");
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        let displayd = std::env::var_os("TUNAKVM_MAC_DISPLAYD")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                std::env::current_exe()
                    .unwrap()
                    .with_file_name("tunakvm-macos-displayd")
            });
        let system = Arc::new(System {
            socket,
            displayd,
            seconds,
            owned: Mutex::new(Default::default()),
            next: AtomicU64::new(1),
        });
        system.rpc("edge.configure", json!({"dwell_ms": dwell_ms}))?;
        let permissions = system.rpc("permissions", json!({}))?;
        if permissions["accessibility"] != true || permissions["input_monitoring"] != true {
            eprintln!("macOS input disabled by TCC: {permissions}");
        }
        let stopped = Arc::new(AtomicBool::new(false));
        let status = StatusCache::poll(&system, "status", json!({}));
        let done = stopped.clone();
        let generation=Arc::new(AtomicU64::new(1));
        let ready=Arc::new(AtomicBool::new(false));
        let (epoch,available,bridge)=(generation.clone(),ready.clone(),system.clone());
        std::thread::spawn(move || {
            while !done.load(Ordering::Acquire) {
                let subscribe=|| -> Result<()> {
                    let mut events=bridge.connect("events.subscribe",json!({}))?;
                    events.set_read_timeout(Some(Duration::from_millis(600)))?;
                    while !done.load(Ordering::Acquire) {
                        // Timeout, truncation and decode errors retire the entire stream.
                        let mut header=[0;4];
                        events.read_exact(&mut header)?;
                        let size=u32::from_le_bytes(header) as usize;
                        ensure!((1..=65536).contains(&size),"bad native input frame");
                        let mut bytes=vec![0;size];
                        events.read_exact(&mut bytes)?;
                        let v:Value=serde_json::from_slice(&bytes)?;
                        let event=match v["event"].as_str() {
                            Some("alive")=>{
                                let live=v["ready"]==true;
                                if available.swap(live,Ordering::AcqRel) && !live {anyhow::bail!("tap disabled")}
                                continue
                            }
                            Some("local.motion") if available.load(Ordering::Acquire) =>
                                DesktopEvent::LocalMouseMotion(v["generation"].as_u64().context("missing motion generation")?),
                            Some("emergency")=>DesktopEvent::Emergency,
                            Some("input")=>DesktopEvent::Captured {
                                generation:v["generation"].as_u64().context("missing generation")?,
                                packet:serde_json::from_value(v["packet"].clone())?,
                            },
                            Some("edge") if available.load(Ordering::Acquire)=>DesktopEvent::NativeEdge {
                                generation:epoch.load(Ordering::Acquire),
                                returning:v["returning"]==true,
                                side:v["side"].as_str().context("edge")?.into(),
                                fraction:v["fraction"].as_f64().unwrap_or(0.5),
                            },
                            _=>continue,
                        };
                        tx.try_send(event).map_err(|_|anyhow::anyhow!("event queue unavailable"))?;
                    }
                    Ok(())
                };
                if subscribe().is_err() {
                    available.store(false,Ordering::Release);
                    epoch.fetch_add(1,Ordering::AcqRel);
                    let _=tx.try_send(DesktopEvent::SessionLocked);
                    let _=bridge.rpc("release",json!({}));
                    std::thread::sleep(Duration::from_millis(200));
                }
            }
        });
        Ok(Arc::new(Self { system, stopped, status, generation,ready }))
    }
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        let _ = self.release();
        self.system.owned.lock().unwrap().clear();
    }
}
impl crate::services::DisplayService for Native {
    fn execute(&self, method: &str, _params: Value) -> Result<Value> {
        let mut screens = self.topology()?;
        screens.sort_by_key(|m| !m.primary);
        let items = screens.into_iter().map(|m| match method {
            "display.list" => Ok(json!({
                "id": m.name, "description": format!("Mac · {} × {}",m.physical[0],m.physical[1]),
                "rect": m.rect, "policy": {"ddc_supported":false,"ddc_write_only":false}
            })),
            "display.probe" => Ok(json!({"id":m.name,"skipped":"macOS 未提供 DDC/CI 写入接口"})),
            _ => anyhow::bail!("macOS 暂不支持显示器硬件控制 {method}"),
        }).collect::<Result<Vec<_>>>()?;
        Ok(Value::Array(items))
    }
}
impl Desktop for Native {
    fn topology(&self) -> Result<Vec<Monitor>> {
        Ok(serde_json::from_value(
            self.system.rpc("topology", json!({}))?,
        )?)
    }
    fn set_edges(&self, e: Vec<String>) -> Result<()> {
        self.system.rpc("edges", json!({"edges":e}))?;
        Ok(())
    }
    fn place_cursor(&self, x: i32, y: i32) -> Result<()> {
        self.system.rpc("place", json!({"x":x,"y":y}))?;
        Ok(())
    }
    fn input_generation(&self)->u64 {self.generation.load(Ordering::Acquire)}
    fn input_ready(&self)->bool {self.ready.load(Ordering::Acquire) && !self.stopped.load(Ordering::Acquire)}
    fn sharing_ready(&self) -> bool { self.input_ready() }
    fn capture_ready(&self)->bool {self.input_ready()}
    fn set_forwarding(&self, a: bool) -> Result<()> {
        if a {ensure!(self.input_ready(),"tap unavailable")} else {self.generation.fetch_add(1,Ordering::AcqRel);}
        self.system.rpc("forward", json!({"active":a,"generation":self.input_generation()}))?;
        Ok(())
    }
    fn inject(&self, p: &Packet) -> Result<()> {
        self.system.rpc("inject", serde_json::to_value(p)?)?;
        Ok(())
    }
    fn inject_unified(&self, p: &tunakvm_protocol::input::InputFrame) -> Result<()> {
        p.validate()?;
        self.system.rpc("input", serde_json::to_value(p)?)?;
        Ok(())
    }
    fn release(&self) -> Result<()> {
        self.system.rpc("release", json!({}))?;
        Ok(())
    }
    fn emergency(&self) -> Result<()> {
        self.status.invalidate();
        self.system.rpc("emergency", json!({}))?;
        Ok(())
    }
    fn test_emergency_hotkey(&self) -> Result<()> {
        self.system.rpc("hotkey", json!({}))?;
        Ok(())
    }
    fn system_permissions(&self) -> Option<Value> {
        let mut info = self.system.rpc("permissions", json!({})).ok()?;
        info["input_ready"] = json!(self.input_ready()
            && info["accessibility"] == true && info["input_monitoring"] == true);
        Some(info)
    }
    fn status(&self) -> DesktopStatus {
        let mut status = self.status.get()
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or(DesktopStatus {
                captured_keys: 0,
                injected_keys: 0,
                injected_buttons: 0,
                injected_events: 0,
                uipi_blocked: true,
                emergency_latched: true,
            });
        status.uipi_blocked |= !self.input_ready();
        status
    }
    fn memory_bytes(&self) -> Result<u64> {
        let out = std::process::Command::new("/bin/ps")
            .args(["-o", "rss=", "-p", &std::process::id().to_string()])
            .output()?;
        Ok(String::from_utf8(out.stdout)?.trim().parse::<u64>()? * 1024)
    }
    fn protect_secret(&self, b: &[u8]) -> Result<Vec<u8>> {
        Ok(b.to_vec())
    }
    fn unprotect_secret(&self, b: &[u8]) -> Result<Vec<u8>> {
        Ok(b.to_vec())
    }
}
pub struct Video {
    status: Arc<StatusCache>,
    system: Arc<System>,
    id: u64,
    media: Mutex<Option<UnixStream>>,
    worker: Mutex<Option<std::thread::JoinHandle<()>>>,
}
impl Video {
    pub fn new(system: Arc<System>) -> Arc<Self> {
        let id = system.next.fetch_add(1, Ordering::Relaxed);
        Arc::new(Self {
            status: StatusCache::poll(&system, "video.status", json!({"id":id})),
            system,
            id,
            media: Mutex::new(None),
            worker: Mutex::new(None),
        })
    }
}
impl VideoService for Video {
    fn fork(&self) -> Result<Arc<dyn VideoService>> {
        Ok(Self::new(self.system.clone()))
    }
    fn readiness(&self) -> Result<Value> {
        let permissions = self.system.rpc("permissions", json!({}))?;
        Ok(
            json!({"ready":self.system.displayd.exists(),"codecs":["hevc","h264"],"hardware_encode_available":permissions["screen_recording"]==true,"hardware_decode_available":true,"max_displays":16,"permissions":permissions}),
        )
    }
    fn displays(&self) -> Result<Vec<DisplayResource>> {
        let native: Vec<Monitor> = serde_json::from_value(self.system.rpc("topology", json!({}))?)?;
        let owned = self.system.owned.lock().unwrap();
        Ok(native
            .into_iter()
            .map(|m| {
                let virtual_d = owned.iter().find(|(_, d)| d.id.to_string() == m.name);
                DisplayResource {
                    display_id: virtual_d.map(|(id, _)| id.clone()).unwrap_or(m.name),
                    virtual_display: virtual_d.is_some(),
                    spec: virtual_d
                        .map(|(_, d)| d.spec.clone())
                        .unwrap_or(DisplaySpec {
                            width: m.physical[0],
                            height: m.physical[1],
                            refresh_millihz: m.refresh_hz * 1000,
                            dpi: m.dpi[0],
                            rotation: if m.physical[0] >= m.physical[1] {
                                Rotation::Landscape
                            } else {
                                Rotation::Portrait
                            },
                        }),
                    sink_peer_id: None,
                    streaming: false,
                    generation: 0,
                }
            })
            .collect())
    }
    fn create_display(&self, s: &DisplaySpec) -> Result<String> {
        let mut owned = self.system.owned.lock().unwrap();
        ensure!(owned.len() < 16, "display limit");
        let child = self.system.spawn_display(s)?;
        let id = format!("mac-v-{}", self.system.next.fetch_add(1, Ordering::Relaxed));
        owned.insert(id.clone(), child);
        Ok(id)
    }
    fn destroy_display(&self, id: &str) -> Result<()> {
        self.system
            .owned
            .lock()
            .unwrap()
            .remove(id)
            .context("display not owned")?;
        Ok(())
    }
    fn resize_display(&self, id: &str, s: &DisplaySpec) -> Result<()> {
        let mut owned = self.system.owned.lock().unwrap();
        ensure!(owned.contains_key(id), "display not owned");
        let replacement = self.system.spawn_display(s)?;
        owned.insert(id.into(), replacement);
        Ok(())
    }
    fn capture(
        &self,
        s: VideoSpec,
        frames: tokio::sync::watch::Sender<Option<Arc<Vec<u8>>>>,
    ) -> Result<()> {
        s.validate()?;
        let actual = self
            .system
            .actual(s.display_id.as_deref().context("display_id required")?)?;
        let mut io = self
            .system
            .connect("video.subscribe", json!({"id":self.id}))?;
        *self.media.lock().unwrap() = Some(io.try_clone()?);
        self.system.rpc(
            "video.capture",
            json!({"id":self.id,"display_id":actual,"codec":s.codec,"presentation":s.presentation}),
        )?;
        *self.worker.lock().unwrap() = Some(std::thread::spawn(move || {
            while let Ok(packet) = read(&mut io) {
                frames.send_replace(Some(Arc::new(packet)));
            }
        }));
        Ok(())
    }
    fn render(&self, s: VideoSpec) -> Result<()> {
        s.validate()?;
        self.system.rpc(
            "video.render",
            json!({"id":self.id,"presentation":s.presentation}),
        )?;
        *self.media.lock().unwrap() =
            Some(self.system.connect("video.push", json!({"id":self.id}))?);
        Ok(())
    }
    fn present(&self, packet: Vec<u8>) -> Result<()> {
        let mut media = self.media.lock().unwrap();
        let io = media.as_mut().context("renderer inactive")?;
        io.write_all(&(packet.len() as u32).to_le_bytes())?;
        io.write_all(&packet)?;
        Ok(())
    }
    fn stop(&self) -> Result<()> {
        let result = self.system.rpc("video.stop", json!({"id":self.id}));
        if let Some(io) = self.media.lock().unwrap().take() {
            let _ = io.shutdown(std::net::Shutdown::Both);
        }
        if let Some(worker) = self.worker.lock().unwrap().take() {
            let _ = worker.join();
        }
        result?;
        Ok(())
    }
    fn status(&self) -> Value {
        self.status.get().unwrap_or_else(|| json!({"running":false,"last_error":"video status unavailable"}))
    }
}
impl Drop for Video {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

pub mod audio;

pub mod clipboard;
