//! Per-display native lifecycle, authenticated streams and connection-bound sessions.
use crate::{
    display_matrix::DisplayMatrix,
    runtime::{App, Control},
};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tunakvm_platform::video::{VideoService, VideoSpec};
use tunakvm_protocol::display::{DisplayResource, DisplaySpec, Rotation};
#[derive(Debug,Default,Clone,Copy,serde::Deserialize)]
#[serde(default)]
struct StreamLimits {
    fps: Option<u32>,
    mbps: u32,
}
impl StreamLimits {
    fn parse(params:&Value) -> Result<Self> {
        let limits:Self=serde_json::from_value(params.clone())?;
        ensure!(limits.fps.is_none_or(|v|(24..=144).contains(&v)) && limits.mbps<=50,"invalid stream limits");
        Ok(limits)
    }
    fn bitrate(self)->Option<u32>{(self.mbps>0).then_some(self.mbps*1_000_000)}
}
#[test]
fn android_stream_limits(){
    let opts=StreamLimits::parse(&json!({"fps":90,"mbps":14})).unwrap();
    assert_eq!(opts.bitrate(),Some(14_000_000));
    assert_eq!(opts.fps,Some(90));
    assert!(StreamLimits::parse(&json!({"fps":0})).is_err());
    assert!(StreamLimits::parse(&json!({"mbps":9999})).is_err());
    assert!(StreamLimits::parse(&json!({})).unwrap().bitrate().is_none());
}
#[derive(Clone)]
pub struct Active {
    pub peer: String,
    pub session: u64,
    pub source: bool,
    pub spec: VideoSpec,
    pub connection: usize,
    pub service: Arc<dyn VideoService>,
    pub ephemeral: bool,
}
pub struct VideoState {
    next_session: std::sync::atomic::AtomicU64,
    pub service: OnceLock<Arc<dyn VideoService>>,
    pub ready: std::sync::atomic::AtomicBool,
    pub history: Mutex<Vec<Value>>,
    pub negotiation_errors: Mutex<Vec<Value>>,
    pub active: Mutex<BTreeMap<u64, Active>>,
    pub transaction: tokio::sync::Mutex<()>,
    pub cancelled: Mutex<std::collections::HashMap<String, u64>>,
    pub matrix: Mutex<DisplayMatrix>,
    sender: Mutex<BTreeMap<u64, tokio::task::JoinHandle<()>>>,
}
impl Default for VideoState {
    fn default() -> Self {
        Self {
            next_session: std::sync::atomic::AtomicU64::new(1),
            service: OnceLock::new(),
            ready: false.into(),
            history: Default::default(),
            negotiation_errors: Default::default(),
            active: Default::default(),
            transaction: tokio::sync::Mutex::new(()),
            cancelled: Default::default(),
            matrix: Default::default(),
            sender: Default::default(),
        }
    }
}
impl App {
    pub fn mode_status(&self) -> Value {
        let active = self.video.active.lock().unwrap();
        let first = active.values().next();
        let mode = if active.values().any(|a| a.spec.presentation == "takeover") {
            "takeover"
        } else if !active.is_empty() {
            "extend"
        } else {
            "coop"
        };
        json!({"mode":mode,"target":first.map(|a|&a.peer),"role":first.map(|a|if a.source{"source"}else{"receiver"}),"session":first.map(|a|a.session),"spec":first.map(|a|&a.spec),"video":first.map(|a|a.service.status()).or_else(||self.video.service.get().map(|s|s.status())),"recent_sessions":*self.video.history.lock().unwrap(),"negotiation_errors":*self.video.negotiation_errors.lock().unwrap(),"sessions":active.values().map(|a|json!({"peer_id":a.peer,"session":a.session,"source":a.source,"spec":a.spec,"video":a.service.status()})).collect::<Vec<_>>()})
    }
    pub fn takeover_active(&self) -> bool {
        self.video
            .active
            .lock()
            .unwrap()
            .values()
            .any(|a| a.spec.presentation == "takeover")
    }
    pub fn stop_video_session(&self, session: u64) -> Result<()> {
        let active = self.video.active.lock().unwrap().remove(&session);
        let Some(a) = active else { return Ok(()) };
        self.video
            .cancelled
            .lock()
            .unwrap()
            .entry(a.peer.clone())
            .and_modify(|s| *s = (*s).max(session))
            .or_insert(session);
        let _ = self.send_control(&a.peer, Control::ExitTakeover { session });
        if let Some(sender) = self.video.sender.lock().unwrap().remove(&session) {
            sender.abort();
        }
        {
            let mut history = self.video.history.lock().unwrap();
            if history.len() >= 16 {
                history.remove(0);
            }
            history.push(json!({"session":session,"peer_id":a.peer,"source":a.source,"spec":a.spec,"video":a.service.status()}));
        }
        let result = a.service.stop();
        if a.spec.presentation == "takeover" {
            let _ = self.release("focus_switch");
        }
        if a.source {
            if let Some(id) = &a.spec.display_id {
                let item = self
                    .video
                    .matrix
                    .lock()
                    .unwrap()
                    .list()
                    .into_iter()
                    .find(|d| &d.display_id == id);
                if let Some(item) = item {
                    self.video
                        .matrix
                        .lock()
                        .unwrap()
                        .stream(id, item.generation, false)?;
                    if a.ephemeral {
                        self.video
                            .service
                            .get()
                            .context("video disabled")?
                            .destroy_display(id)?;
                        self.video
                            .matrix
                            .lock()
                            .unwrap()
                            .destroy(id, item.generation)?;
                    }
                }
            }
        }
        self.video.ready.store(
            !self.video.active.lock().unwrap().is_empty(),
            std::sync::atomic::Ordering::Release,
        );
        result
    }
    pub fn stop_takeover(&self) -> Result<()> {
        let sessions: Vec<_> = self.video.active.lock().unwrap().keys().copied().collect();
        let mut errors = Vec::new();
        for session in sessions {
            if let Err(e) = self.stop_video_session(session) {
                errors.push(format!("{e:#}"));
            }
        }
        let resources = self.video.matrix.lock().unwrap().list();
        if let Some(service) = self.video.service.get() {
            for d in resources.into_iter().filter(|d| d.virtual_display) {
                match service.destroy_display(&d.display_id) {
                    Ok(()) => {
                        let _ = self
                            .video
                            .matrix
                            .lock()
                            .unwrap()
                            .destroy(&d.display_id, d.generation);
                    }
                    Err(e) => errors.push(format!("{e:#}")),
                }
            }
        }
        let edges = self.peer_edges.lock().unwrap();
        self.platform.set_edges(if edges.is_empty() {
            vec![self.config.edge.clone()]
        } else {
            edges.values().cloned().collect()
        })?;
        ensure!(errors.is_empty(), "video cleanup: {}", errors.join("; "));
        Ok(())
    }
    pub fn reclaim_video_peer(&self, peer: &str) -> Result<()> {
        let sessions: Vec<_> = self
            .video
            .active
            .lock()
            .unwrap()
            .values()
            .filter(|a| a.peer == peer)
            .map(|a| a.session)
            .collect();
        for s in sessions {
            self.stop_video_session(s)?;
        }
        let owned: Vec<_> = self
            .video
            .matrix
            .lock()
            .unwrap()
            .list()
            .into_iter()
            .filter(|d| d.sink_peer_id.as_deref() == Some(peer) && d.virtual_display)
            .collect();
        if let Some(service) = self.video.service.get() {
            for d in owned {
                service.destroy_display(&d.display_id)?;
            }
        }
        self.video.matrix.lock().unwrap().reclaim_peer(peer);
        Ok(())
    }
    pub fn enumerate_displays(&self) -> Result<Vec<DisplayResource>> {
        let service = self.video.service.get().context("video disabled")?;
        let discovered = service.displays()?;
        let mut matrix = self.video.matrix.lock().unwrap();
        matrix.synchronize(discovered)?;
        Ok(matrix.list())
    }
    pub async fn display_matrix_rpc(self: &Arc<Self>, method: &str, p: Value) -> Result<Value> {
        let _transaction = self.video.transaction.lock().await;
        if method == "display.enumerate" {
            return Ok(json!(self.enumerate_displays()?));
        }
        if !matches!(method, "display.destroy" | "display.stream.stop") {
            ensure!(
                !self.platform.status().emergency_latched,
                "emergency latch active"
            );
        }
        let service = self.video.service.get().context("video disabled")?.clone();
        if method == "display.create" {
            let spec: DisplaySpec = serde_json::from_value(p.get("spec").cloned().unwrap_or(p))?;
            spec.validate()?;
            let id = service.create_display(&spec)?;
            if self.platform.status().emergency_latched {
                let _ = service.destroy_display(&id);
                bail!("emergency during display creation");
            }
            let actual = service.displays().and_then(|all| {
                all.into_iter()
                    .find(|d| d.display_id == id)
                    .map(|d| d.spec)
                    .context("created display not visible to OS")
            });
            let spec = match actual {
                Ok(spec) => spec,
                Err(e) => {
                    let _ = service.destroy_display(&id);
                    return Err(e);
                }
            };
            match self
                .video
                .matrix
                .lock()
                .unwrap()
                .register(id.clone(), true, spec)
            {
                Ok(d) => return Ok(json!(d)),
                Err(e) => {
                    let _ = service.destroy_display(&id);
                    return Err(e);
                }
            }
        }
        let id = p["display_id"].as_str().context("display_id required")?;
        let item_opt = self
            .enumerate_displays()?
            .into_iter()
            .find(|d| d.display_id == id);
        // Make stop and destroy idempotent: if the display was already reclaimed when a peer
        // disconnected, clean any lingering sessions and return the refreshed matrix instead of
        // failing with `unknown display`.
        if item_opt.is_none() && matches!(method, "display.stream.stop" | "display.destroy") {
            let _ = self.stop_display_stream(id);
            return Ok(json!(self.video.matrix.lock().unwrap().list()));
        }
        let item = item_opt.context("unknown display")?;
        let generation = p
            .get("generation")
            .filter(|v| !v.is_null())
            .map(|v| v.as_u64().context("invalid generation"))
            .transpose()?
            .unwrap_or(item.generation);
        if !matches!(method, "display.stream.stop" | "display.destroy") {
            ensure!(generation == item.generation, "stale display generation");
        }
        match method {
            "display.assign" => {
                let peer = p["sink_peer_id"]
                    .as_str()
                    .context("sink_peer_id required")?;
                self.peer_connection(peer)?;
                ensure!(
                    self.peer_capabilities(peer)?
                        .roles
                        .contains(&tunakvm_protocol::capability::Role::DisplaySink),
                    "target is not a display sink"
                );
                self.video
                    .matrix
                    .lock()
                    .unwrap()
                    .assign(id, generation, peer)?;
            }
            "display.destroy" => {
                ensure!(item.virtual_display, "cannot destroy physical display");
                self.stop_display_stream(id)?;
                service.destroy_display(id)?;
                self.video.matrix.lock().unwrap().destroy(id, generation)?;
            }
            "display.resize" => {
                ensure!(item.virtual_display, "cannot resize physical display");
                let spec: DisplaySpec = serde_json::from_value(p["spec"].clone())?;
                spec.validate()?;
                let old = self
                    .video
                    .active
                    .lock()
                    .unwrap()
                    .values()
                    .find(|a| a.source && a.spec.display_id.as_deref() == Some(id))
                    .cloned();
                for active in self.video.active.lock().unwrap().values_mut() {
                    if active.spec.display_id.as_deref() == Some(id) {
                        active.ephemeral = false;
                    }
                }
                self.stop_display_stream(id)?;
                service.resize_display(id, &spec)?;
                let spec = service
                    .displays()?
                    .into_iter()
                    .find(|d| d.display_id == id)
                    .context("resized display not visible to OS")?
                    .spec;
                self.video
                    .matrix
                    .lock()
                    .unwrap()
                    .resize(id, generation, spec)?;
                if let Some(old) = old {
                    self.start_display(
                        id,
                        &old.peer,
                        &old.spec.presentation,
                        false,
                        Some(&old.spec.codec),StreamLimits::default(),
                    )
                    .await?;
                }
            }
            "display.stream.start" => {
                let peer = item
                    .sink_peer_id
                    .as_deref()
                    .context("display has no sink")?;
                self.start_display(
                    id,
                    peer,
                    p["mode"].as_str().unwrap_or("extend"),
                    false,
                    p["codec"].as_str(),StreamLimits::default(),
                )
                .await?;
            }
            "display.stream.stop" => self.stop_display_stream(id)?,
            _ => bail!("unknown display matrix method"),
        }
        Ok(json!(self.video.matrix.lock().unwrap().list()))
    }

    /// Allows an authenticated peer (e.g. Android tablet) to request a quick extended display
    /// or primary display mirror stream directly from the host without manual matrix setup.
    pub async fn quick_peer_stream(self: &Arc<Self>, peer: &str, method: &str, p: Value) -> Result<Value> {
        let _transaction = self.video.transaction.lock().await;
        if method == "display.quick_stop" {
            self.reclaim_video_peer(peer)?;
            return Ok(json!({"stopped": true}));
        }
        ensure!(!self.platform.status().emergency_latched, "emergency latch active");
        let extend = method == "display.quick_extend";
        ensure!(extend || method == "display.quick_mirror", "unknown display mode");
        let mode = if extend { "extend" } else { "takeover" };
        let limits=StreamLimits::parse(&p)?;
        let requested=if extend {
            let w=p["width"].as_u64().unwrap_or(1920);
            let h=p["height"].as_u64().unwrap_or(1080);
            ensure!((640..=3840).contains(&w) && (480..=2160).contains(&h),"invalid extended display");
            Some((w as u32,h as u32))
        } else {None};
        let running = self.video.active.lock().unwrap().values()
            .find(|a| a.source && a.peer == peer && a.spec.presentation == mode
                && a.spec.bitrate_bps==limits.bitrate()
                && limits.fps.is_none_or(|fps|fps==a.spec.refresh_hz)
                && requested.is_none_or(|size|size==(a.spec.width,a.spec.height)))
            .map(|a| a.session);
        if let Some(session) = running {
            return Ok(json!({"streaming":true,"session":session,"mode":mode}));
        }
        self.reclaim_video_peer(peer)?;
        if extend {
            // Use the negotiated sink topology. Only an owned virtual output may
            // carry an extension. Never silently expose an existing desktop.
            return self.start_mode_locked("extend", peer, &json!({"codec":p["codec"],"requested_size":requested,"fps":limits.fps,"mbps":limits.mbps})).await;
        }
        let primary = self.platform.topology()?.into_iter().find(|m|m.primary).map(|m|m.name);
        let displays = self.enumerate_displays()?;
        let display = displays.iter().find(|d|!d.virtual_display && primary.as_ref()==Some(&d.display_id))
            .or_else(|| displays.iter().find(|d|!d.virtual_display))
            .context("no physical display available on host")?;
        self.start_display(&display.display_id, peer, mode, false, p["codec"].as_str(),limits).await?;
        Ok(json!({"streaming":true,"display_id":display.display_id,"mode":mode}))
    }
    fn stop_display_stream(&self, id: &str) -> Result<()> {
        let sessions: Vec<_> = self
            .video
            .active
            .lock()
            .unwrap()
            .values()
            .filter(|a| a.spec.display_id.as_deref() == Some(id))
            .map(|a| a.session)
            .collect();
        for s in sessions {
            self.stop_video_session(s)?;
        }
        Ok(())
    }
    pub async fn mode_set(self: &Arc<Self>, p: Value) -> Result<Value> {
        let mode = p["mode"].as_str().context("mode required")?;
        ensure!(
            ["coop", "extend", "takeover"].contains(&mode),
            "mode must be coop, extend or takeover"
        );
        let _transaction = self.video.transaction.lock().await;
        if mode == "coop" {
            self.release("mode_coop")?;
            return Ok(self.mode_status());
        }
        let target = p["target"].as_str().context("target required")?;
        self.peer_connection(target)?;
        ensure!(
            !self.platform.status().emergency_latched,
            "emergency latch active"
        );
        if mode == "takeover" {
            ensure!(
                self.video.active.lock().unwrap().is_empty(),
                "stop existing streams before takeover"
            );
        }
        self.start_mode_locked(mode, target, &p).await
    }

    async fn start_mode_locked(self: &Arc<Self>, mode: &str, target: &str, p: &Value) -> Result<Value> {
        let limits=StreamLimits::parse(p)?;
        let mut ephemeral = false;
        let id = if let Some(id) = p["display_id"].as_str() {
            id.to_string()
        } else {
            let monitor = self.peer_primary(target)?;
            let [w,h] = if let Some(size)=p.get("requested_size") {
                serde_json::from_value(size.clone())?
            } else {[monitor.physical[0], monitor.physical[1]]};
            let mut spec = DisplaySpec {
                width: w,
                height: h,
                refresh_millihz: limits.fps.unwrap_or(monitor.refresh_hz) * 1000,
                dpi: monitor.dpi[0],
                rotation: if w >= h {
                    Rotation::Landscape
                } else {
                    Rotation::Portrait
                },
            };
            let service = self.video.service.get().context("video disabled")?;
            let id = match service.create_display(&spec) {
                Ok(id) => id,
                Err(original) if cfg!(windows) && mode == "takeover" => {
                    let primary = self.platform.topology().with_context(|| {
                        format!("virtual display unavailable ({original:#}), cannot query primary monitor")
                    })?.into_iter().find(|m| m.primary)
                        .context("virtual display unavailable and no primary monitor found")?;
                    // The physical monitor is never owned or destroyed by this session.
                    self.start_display(&primary.name, target, mode, false, p["codec"].as_str(),limits)
                        .await.with_context(|| format!(
                            "virtual display unavailable ({original:#}), primary monitor capture failed"
                        ))?;
                    return Ok(self.mode_status());
                }
                Err(original) => {
                    if spec.width == 1920 && spec.height == 1080 && spec.refresh_millihz == 60000 {
                        return Err(original);
                    }
                    spec.width = 1920;
                    spec.height = 1080;
                    spec.refresh_millihz = 60000;
                    spec.rotation = Rotation::Landscape;
                    service.create_display(&spec).with_context(||format!("requested sink mode unavailable ({original:#}); 1080p60 fallback also failed"))?
                }
            };
            if self.platform.status().emergency_latched {
                let _ = service.destroy_display(&id);
                bail!("emergency during display creation");
            }
            let spec = match service.displays().and_then(|all| {
                all.into_iter()
                    .find(|d| d.display_id == id)
                    .map(|d| d.spec)
                    .context("created display not visible to OS")
            }) {
                Ok(spec) => spec,
                Err(e) => {
                    let _ = service.destroy_display(&id);
                    return Err(e);
                }
            };
            if let Err(e) = self
                .video
                .matrix
                .lock()
                .unwrap()
                .register(id.clone(), true, spec)
            {
                let _ = service.destroy_display(&id);
                return Err(e);
            };
            ephemeral = true;
            id
        };
        let result = self
            .start_display(&id, target, mode, ephemeral, p["codec"].as_str(),limits)
            .await;
        if result.is_err() && ephemeral {
            if let Some(service) = self.video.service.get() {
                let _ = service.destroy_display(&id);
            }
            let item = self
                .video
                .matrix
                .lock()
                .unwrap()
                .list()
                .into_iter()
                .find(|d| d.display_id == id);
            if let Some(d) = item {
                let _ = self.video.matrix.lock().unwrap().destroy(&id, d.generation);
            }
        }
        result?;
        Ok(self.mode_status())
    }
    async fn start_display(
        self: &Arc<Self>,
        id: &str,
        peer: &str,
        mode: &str,
        ephemeral: bool,
        codec: Option<&str>,
        limits: StreamLimits,
    ) -> Result<()> {
        use tunakvm_protocol::capability::Codec;
        let local = self.capabilities()?;
        let remote = self.peer_capabilities(peer)?;
        ensure!(
            local
                .roles
                .contains(&tunakvm_protocol::capability::Role::Host)
                && remote
                    .roles
                    .contains(&tunakvm_protocol::capability::Role::DisplaySink),
            "video roles incompatible"
        );
        let chosen = match codec {
            None | Some("auto") => local.codec_with(&remote)?,
            Some("h264") => Codec::H264,
            Some("hevc") => Codec::Hevc,
            Some("lossless") => Codec::BgraLossless,
            _ => bail!("codec must be auto, h264, hevc or lossless"),
        };
        ensure!(
            local.codecs.contains(&chosen) && remote.codecs.contains(&chosen),
            "codec not supported by both authenticated peers"
        );
        let name = match chosen {
            Codec::Hevc => "hevc",
            Codec::H264 => "h264",
            Codec::BgraLossless => "lossless",
        };
        let result = self
            .start_display_once(id, peer, mode, ephemeral, name,limits)
            .await;
        if let Err(error) = &result {
            let mut errors = self.video.negotiation_errors.lock().unwrap();
            if errors.len() >= 8 {
                errors.remove(0);
            }
            errors.push(json!({"peer_id":peer,"codec":name,"error":format!("{error:#}")}));
        }
        if chosen == Codec::Hevc
            && matches!(codec, None | Some("auto"))
            && result.is_err()
            && local.codecs.contains(&Codec::H264)
            && remote.codecs.contains(&Codec::H264)
        {
            tracing::warn!(event="codec_fallback",error=%result.unwrap_err(),codec="h264");
            self.start_display_once(id, peer, mode, ephemeral, "h264",limits)
                .await
        } else {
            result
        }
    }
    async fn start_display_once(
        self: &Arc<Self>,
        id: &str,
        peer: &str,
        mode: &str,
        ephemeral: bool,
        codec: &str,
        limits: StreamLimits,
    ) -> Result<()> {
        ensure!(self.server_allows(peer, "allow_video"), "video disabled for peer");
        ensure!(
            ["extend", "takeover"].contains(&mode),
            "invalid presentation"
        );
        ensure!(
            !self.platform.status().emergency_latched,
            "emergency latch active"
        );
        let item = self
            .enumerate_displays()?
            .into_iter()
            .find(|d| d.display_id == id)
            .context("unknown display")?;
        ensure!(!item.streaming, "display already streaming");
        self.video
            .matrix
            .lock()
            .unwrap()
            .assign(id, item.generation, peer)?;
        let connection = self.peer_connection(peer)?;
        let service = self.video.service.get().context("video disabled")?.fork()?;
        let spec = VideoSpec {
            width: item.spec.width,
            height: item.spec.height,
            refresh_hz: ((item.spec.refresh_millihz + 500) / 1000).min(limits.fps.unwrap_or(240)),
            bitrate_bps: limits.bitrate(),
            edge: self.peer_edge(peer),
            display_id: Some(id.into()),
            codec: codec.into(),
            presentation: mode.into(),
        };
        spec.validate()?;
        let prefix = u32::from_le_bytes(
            blake3::hash(self.node_id.as_bytes()).as_bytes()[..4]
                .try_into()
                .unwrap(),
        ) as u64;
        let sequence = self
            .video
            .next_session
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        ensure!(
            sequence <= u32::MAX as u64,
            "video session IDs exhausted; restart daemon"
        );
        let session = ((prefix & 0x1f_ffff) << 32) | sequence;
        self.video.active.lock().unwrap().insert(
            session,
            Active {
                peer: peer.into(),
                session,
                source: true,
                spec: spec.clone(),
                connection: connection.stable_id(),
                service: service.clone(),
                ephemeral: false,
            },
        );
        let (tx, mut rx) = tokio::sync::watch::channel(None);
        let request = spec.clone();
        let result: Result<()> = async {
            self.module_call(
                peer,
                "video.enter",
                json!({"owner":self.node_id,"session":session,"spec":spec}),
            )
            .await?;
            self.ensure_video_session(peer, session)?;
            tokio::task::spawn_blocking(move || service.capture(request, tx)).await??;
            self.ensure_video_session(peer, session)?;
            {
                let mut active = self.video.active.lock().unwrap();
                let current = active
                    .get_mut(&session)
                    .context("video session cancelled during setup")?;
                self.video
                    .matrix
                    .lock()
                    .unwrap()
                    .stream(id, item.generation, true)?;
                current.ephemeral = ephemeral;
            }
            self.video
                .ready
                .store(true, std::sync::atomic::Ordering::Release);
            if mode == "takeover" {
                self.platform.set_edges(vec![])?;
            }
            let app = self.clone();
            let peer = peer.to_string();
            let stream_header=json!({"channel":"video/1","session":session,"display_id":id,"generation":item.generation});
            let task = tokio::spawn(async move {
                let result: Result<()> = async {
                    let mut stream = connection.open_uni().await?;
                    stream.set_priority(0)?;
                    tunakvm_protocol::transport::write_frame(
                        &mut stream,
                        &stream_header,
                    )
                    .await?;
                    while rx.changed().await.is_ok() {
                        app.ensure_video_session(&peer, session)?;
                        let frame = rx
                            .borrow_and_update()
                            .clone()
                            .context("missing video frame")?;
                        tokio::time::timeout(Duration::from_millis(800), async {
                            stream.write_u32_le(frame.len() as u32).await?;
                            tokio::io::AsyncWriteExt::write_all(&mut stream, &frame).await
                        })
                        .await??;
                    }
                    Ok(())
                }
                .await;
                if let Err(e) = result {
                    tracing::warn!(event="video_sender_end",error=%e);
                }
                // Remove our task before cleanup, so it cannot abort itself mid cleanup.
                app.video.sender.lock().unwrap().remove(&session);
                let _ = app.stop_video_session(session);
            });
            self.video.sender.lock().unwrap().insert(session, task);
            Ok(())
        }
        .await;
        if let Err(e) = result {
            let _ = self.stop_video_session(session);
            return Err(e);
        }
        Ok(())
    }
    pub fn ensure_video_session(&self, peer: &str, session: u64) -> Result<Active> {
        ensure!(
            !self.platform.status().emergency_latched,
            "emergency latch active"
        );
        let active = self
            .video
            .active
            .lock()
            .unwrap()
            .get(&session)
            .cloned()
            .context("video session cancelled")?;
        ensure!(
            active.peer == peer && self.peer_connection(peer)?.stable_id() == active.connection,
            "video connection changed"
        );
        Ok(active)
    }
    pub async fn video_enter(self: &Arc<Self>, peer: &str, p: Value) -> Result<Value> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Enter {
            owner: String,
            session: u64,
            spec: VideoSpec,
        }
        let p: Enter = serde_json::from_value(p)?;
        ensure!(p.owner == peer, "video owner mismatch");
        p.spec.validate()?;
        let _transaction = self.video.transaction.lock().await;
        ensure!(
            !self.platform.status().emergency_latched,
            "emergency latch active"
        );
        ensure!(
            !self.video.active.lock().unwrap().contains_key(&p.session),
            "session ID conflict"
        );
        ensure!(
            !self
                .video
                .cancelled
                .lock()
                .unwrap()
                .get(peer)
                .is_some_and(|s| *s >= p.session),
            "cancelled video request"
        );
        let connection = self.peer_connection(peer)?;
        let service = self.video.service.get().context("video disabled")?.fork()?;
        let weak = Arc::downgrade(self);
        let owner = peer.to_string();
        let session = p.session;
        let _ = service.set_presented_callback(Arc::new(move |pts_100ns| {
            if let Some(app) = weak.upgrade() {
                let _ = app.send_control(&owner, Control::VideoPresented { session, pts_100ns });
            }
        }));
        let request = p.spec.clone();
        let worker = service.clone();
        tokio::task::spawn_blocking(move || worker.render(request)).await??;
        self.video.active.lock().unwrap().insert(
            p.session,
            Active {
                peer: peer.into(),
                session: p.session,
                source: false,
                spec: p.spec.clone(),
                connection: connection.stable_id(),
                service,
                ephemeral: false,
            },
        );
        self.video
            .ready
            .store(true, std::sync::atomic::Ordering::Release);
        if p.spec.presentation == "takeover" {
            if let Err(error)=self.switch(peer) {
                let _=self.stop_video_session(p.session);
                return Err(error);
            }
            self.platform.set_edges(vec![])?;
        }
        Ok(self.mode_status())
    }
    pub async fn video_streams(
        self: Arc<Self>,
        connection: quinn::Connection,
        peer: String,
    ) -> Result<()> {
        loop {
            let mut stream = connection.accept_uni().await?;
            if !self.server_allows(&peer, "allow_video") { continue; }
            let app = self.clone();
            let peer = peer.clone();
            let connection_id = connection.stable_id();
            tokio::spawn(async move {
                let mut owned = None;
                let result: Result<()> = async {
                    let header: Value = tokio::time::timeout(
                        Duration::from_secs(1),
                        tunakvm_protocol::transport::read_frame(&mut stream),
                    )
                    .await??;
                    if header["channel"] == "camera/jpeg/1" {
                        let seq = header["seq"].as_u64().context("camera sequence required")?;
                        let jpeg = tokio::time::timeout(Duration::from_millis(600),
                            stream.read_to_end(98304)).await??;
                        return app.receive_camera(&peer, connection_id, seq, jpeg);
                    }
                    ensure!(header["channel"] == "video/1", "unknown video channel");
                    let session = header["session"].as_u64().context("session required")?;
                    let active = app.ensure_video_session(&peer, session)?;
                    ensure!(
                        !active.source && active.connection == connection_id,
                        "video stream ownership mismatch"
                    );
                    owned = Some(session);
                    loop {
                        let current = app.ensure_video_session(&peer, session)?;
                        ensure!(current.connection == connection_id, "stale stream");
                        let length = stream.read_u32_le().await? as usize;
                        ensure!(
                            length > 0 && length <= active.spec.bytes() + 64,
                            "video size limit"
                        );
                        let mut bytes = vec![0; length];
                        tokio::time::timeout(
                            Duration::from_millis(800),
                            stream.read_exact(&mut bytes),
                        )
                        .await??;
                        active.service.present(bytes)?;
                    }
                }
                .await;
                if let Err(e) = result {
                    tracing::warn!(event="video_receiver_end",error=%e);
                }
                if let Some(session) = owned {
                    let matching = app
                        .video
                        .active
                        .lock()
                        .unwrap()
                        .get(&session)
                        .is_some_and(|a| a.connection == connection_id);
                    if matching {
                        let _ = app.stop_video_session(session);
                    }
                }
            });
        }
    }
}
