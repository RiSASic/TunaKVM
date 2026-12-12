use crate::config::Config;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, watch};
use tunakvm_platform::{
    key_state::{KeyBitmap, KeyStroke},
    traits::*,
};
use tunakvm_protocol::transport::*;
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Control {
    VideoPresented {
        session: u64,
        pts_100ns: i64,
    },
    ExitTakeover {
        session: u64,
    },
    ClipboardAck {
        generation: String,
    },
    ModuleRequest {
        id: u64,
        method: String,
        params: Value,
    },
    ModuleReply {
        id: u64,
        result: Option<Value>,
        error: Option<String>,
    },
    ClipboardOffer {
        offer: tunakvm_platform::services::ClipboardOffer,
    },
    Hello {
        version: u16,
        node_id: String,
        topology: Vec<Monitor>,
        capabilities: tunakvm_protocol::capability::Capabilities,
    },
    Heartbeat {
        seq: u64,
    },
    Focus {
        epoch: u64,
        active: bool,
    },
    Key {
        epoch: u64,
        packet: Packet,
    },
    TestHeartbeatPause {
        milliseconds: u64,
    },
    UnifiedInput {
        epoch: u64,
        frame: tunakvm_protocol::input::InputFrame,
    },
    ForceReleaseAllKeys,
    ReturnFocus {
        fraction: f64,
    },
    Place {
        epoch: u64,
        x: i32,
        y: i32,
    },
}
#[derive(Debug, Serialize, Deserialize)]
struct Datagram {
    seq: u64,
    epoch: u64,
    packet: Packet,
}
/// Deterministic single-side dial arbitration by lexicographical certificate fingerprint.
/// The peer with the strictly greater fingerprint acts as the active Initiator; the smaller
/// fingerprint acts as the passive Responder (falling back to probing after 6s offline).
pub fn is_dial_initiator(local_fingerprint: &str, peer_fingerprint: &str) -> bool {
    local_fingerprint > peer_fingerprint
}

struct PeerState {
    session_token: u64,
    capabilities: tunakvm_protocol::capability::Capabilities,
    connection: quinn::Connection,
    sender: mpsc::Sender<Control>,
    topology: Vec<Monitor>,
    receive_epoch: Option<u64>,
    last_seq: u64,
    connected_at: Instant,
}
struct State {
    peers: HashMap<String, PeerState>,
    focus: Option<(String, u64)>,
    sent: KeyBitmap,
    last_release: String,
    last_disconnect: Option<Instant>,
    last_gap_ms: Option<u128>,
    last_release_us: Option<u128>,
    last_heartbeat_release_ms: Option<u128>,
    last_disconnect_error: String,
}
struct EndpointCtx {
    endpoint: quinn::Endpoint,
    cert: Vec<u8>,
    key: Vec<u8>,
}

pub struct App {
    pub video: crate::modules::video::VideoState,
    pub scene: crate::modules::scene::SceneState,
    pub peer_edges: Mutex<std::collections::BTreeMap<String, String>>,
    pub topology_transaction: tokio::sync::Mutex<()>,
    pub usb: crate::modules::usb::UsbState,
    pending: Mutex<
        HashMap<
            u64,
            (
                String,
                tokio::sync::oneshot::Sender<std::result::Result<Value, String>>,
            ),
        >,
    >,
    pub audio: crate::modules::audio::AudioState,
    pub clipboard: crate::modules::clipboard::ClipboardState,
    pub group: Mutex<crate::group_store::GroupManager>,
    endpoint_ctx: Mutex<Option<EndpointCtx>>,
    active_dialers: Mutex<std::collections::HashSet<String>>,
    pub node_id: String,
    pub platform: Arc<dyn Desktop>,
    pub config: Config,
    state: Mutex<State>,
    pub stopping: AtomicBool,
    pub test_rpc: bool,
    epoch: AtomicU64,
    session_counter: AtomicU64,
    pub key_mapping: Mutex<tunakvm_protocol::input::KeyMapping>,
    pub focus_notify: tokio::sync::Notify,
    pub reconnect_notify: tokio::sync::Notify,
    pub shutdown: watch::Sender<bool>,
}
impl App {
    pub fn new(
        id: String,
        p: Arc<dyn Desktop>,
        c: Config,
        test_rpc: bool,
        shutdown: watch::Sender<bool>,
    ) -> Arc<Self> {
        let group_mgr = crate::group_store::GroupManager::load(&c.identity_dir);
        Arc::new(Self {
            key_mapping: Default::default(),
            clipboard: Default::default(),
            audio: Default::default(),
            usb: Default::default(),
            scene: Default::default(),
            video: Default::default(),
            pending: Default::default(),
            group: Mutex::new(group_mgr),
            endpoint_ctx: Mutex::new(None),
            active_dialers: Mutex::new(std::collections::HashSet::new()),
            node_id: id,
            platform: p,
            peer_edges: Mutex::new(c.peer_edges.clone()),
            topology_transaction: tokio::sync::Mutex::new(()),
            config: c,
            state: Mutex::new(State {
                peers: HashMap::new(),
                focus: None,
                sent: KeyBitmap::default(),
                last_release: "startup".into(),
                last_disconnect: None,
                last_gap_ms: None,
                last_release_us: None,
                last_heartbeat_release_ms: None,
                last_disconnect_error: String::new(),
            }),
            stopping: AtomicBool::new(false),
            test_rpc,
            epoch: AtomicU64::new(1),
            session_counter: AtomicU64::new(1),
            focus_notify: tokio::sync::Notify::new(),
            reconnect_notify: tokio::sync::Notify::new(),
            shutdown,
        })
    }
    pub fn is_peer_connected(&self, peer: &str) -> bool {
        self.state
            .lock()
            .unwrap()
            .peers
            .get(peer)
            .is_some_and(|p| p.connection.close_reason().is_none())
    }

    pub fn attach_endpoint_identity(
        self: &Arc<Self>,
        endpoint: quinn::Endpoint,
        cert: Vec<u8>,
        key: Vec<u8>,
    ) {
        *self.endpoint_ctx.lock().unwrap() = Some(EndpointCtx {
            endpoint,
            cert,
            key,
        });
        let _ = self.refresh_group_peers();
    }

    pub fn is_trusted_peer(&self, peer_fp: &str) -> bool {
        if self
            .config
            .trusted_peers
            .iter()
            .any(|p| p.fingerprint == peer_fp)
        {
            return true;
        }
        let g = self.group.lock().unwrap();
        if let Some(roster) = g.roster() {
            if roster.revoked_device_ids.iter().any(|r| r == peer_fp) {
                return false;
            }
            return roster
                .members
                .iter()
                .any(|m| m.device_id == peer_fp && !m.revoked);
        }
        false
    }

    /// Hot-reloads the running QUIC endpoint's trusted certificate set (static trusted_peers +
    /// active device group members), disconnects revoked members, and spawns dialers for new
    /// group peers without restarting the daemon.
    pub fn refresh_group_peers(self: &Arc<Self>) -> Result<()> {
        let mut all_certs: Vec<Vec<u8>> = Vec::new();
        for p in &self.config.trusted_peers {
            if let Ok(bytes) = std::fs::read(&p.certificate) {
                all_certs.push(bytes);
            }
        }
        let (group_certs, group_peers, revoked_ids) = {
            let g = self.group.lock().unwrap();
            let _ = g.materialize_peer_certs();
            let revoked = g
                .roster()
                .map(|r| r.revoked_device_ids.clone())
                .unwrap_or_default();
            (
                g.trusted_cert_bytes(&self.node_id),
                g.peer_entries(&self.node_id),
                revoked,
            )
        };
        all_certs.extend(group_certs);

        // Close any active connections belonging to revoked group members.
        if !revoked_ids.is_empty() {
            let mut st = self.state.lock().unwrap();
            for rev in &revoked_ids {
                if let Some(ps) = st.peers.remove(rev) {
                    ps.connection.close(3u32.into(), b"group membership revoked");
                }
            }
        }

        let endpoint_opt = {
            let mut ctx_guard = self.endpoint_ctx.lock().unwrap();
            if let Some(ctx) = ctx_guard.as_mut() {
                tunakvm_protocol::transport::reload_trusted(
                    &mut ctx.endpoint,
                    &ctx.cert,
                    &ctx.key,
                    &all_certs,
                )?;
                Some(ctx.endpoint.clone())
            } else {
                None
            }
        };

        if let Some(endpoint) = endpoint_opt {
            for peer in group_peers.into_iter().filter(|p| p.connect) {
                self.spawn_peer_dialer(endpoint.clone(), peer);
            }
        }
        self.trigger_reconnect("group_roster_updated");
        Ok(())
    }

    fn spawn_peer_dialer(self: &Arc<Self>, endpoint: quinn::Endpoint, peer: crate::config::Peer) {
        {
            let mut dialers = self.active_dialers.lock().unwrap();
            if !dialers.insert(peer.fingerprint.clone()) {
                return;
            }
        }
        let a = self.clone();
        tokio::spawn(async move {
            const INITIATOR_INTERVAL: Duration = Duration::from_millis(1500);
            const RESPONDER_GRACE: Duration = Duration::from_secs(6);
            const RESPONDER_PROBE_INITIAL: Duration = Duration::from_secs(3);
            const RESPONDER_PROBE_MAX: Duration = Duration::from_secs(6);

            let is_initiator = is_dial_initiator(&a.node_id, &peer.fingerprint);
            let mut offline_since: Option<Instant> = None;
            let mut responder_backoff = RESPONDER_PROBE_INITIAL;
            let mut stop = a.shutdown.subscribe();

            loop {
                if a.stopping.load(Ordering::Relaxed) || *stop.borrow() {
                    break;
                }
                if !a.is_trusted_peer(&peer.fingerprint) {
                    break;
                }
                if a.is_peer_connected(&peer.fingerprint) {
                    offline_since = None;
                    responder_backoff = RESPONDER_PROBE_INITIAL;
                    tokio::select! {
                        _ = stop.changed() => break,
                        _ = a.reconnect_notify.notified() => {}
                        _ = tokio::time::sleep(Duration::from_millis(500)) => {}
                    }
                    continue;
                }
                let now = Instant::now();
                let since = *offline_since.get_or_insert(now);
                let should_dial = is_initiator || since.elapsed() >= RESPONDER_GRACE;
                if should_dial {
                    if let Ok(Ok(conn)) = tokio::time::timeout(
                        Duration::from_secs(3),
                        connect_device(&endpoint, peer.address),
                    )
                    .await
                    {
                        let a2 = a.clone();
                        tokio::spawn(async move {
                            if let Err(e) = a2.connection(conn, true).await {
                                tracing::debug!(event = "group_dial_session_ended", error = %e);
                            }
                        });
                        tokio::time::sleep(Duration::from_millis(500)).await;
                        continue;
                    }
                }
                let delay = if is_initiator {
                    INITIATOR_INTERVAL
                } else {
                    let d = responder_backoff;
                    responder_backoff = (responder_backoff + Duration::from_secs(1)).min(RESPONDER_PROBE_MAX);
                    d
                };
                tokio::select! {
                    _ = stop.changed() => break,
                    _ = a.reconnect_notify.notified() => {
                        responder_backoff = RESPONDER_PROBE_INITIAL;
                    }
                    _ = tokio::time::sleep(delay) => {}
                }
            }
            a.active_dialers.lock().unwrap().remove(&peer.fingerprint);
        });
    }

    pub fn broadcast_group_roster(self: &Arc<Self>, roster: &tunakvm_protocol::group::GroupRoster) {
        let Ok(payload) = serde_json::to_value(roster) else {
            return;
        };
        let senders: Vec<(String, mpsc::Sender<Control>)> = {
            let st = self.state.lock().unwrap();
            st.peers
                .iter()
                .filter(|(_, p)| p.connection.close_reason().is_none())
                .map(|(k, p)| (k.clone(), p.sender.clone()))
                .collect()
        };
        for (_, tx) in senders {
            let id = self.session_counter.fetch_add(1, Ordering::Relaxed);
            let _ = tx.try_send(Control::ModuleRequest {
                id,
                method: "group.roster.sync".into(),
                params: json!({ "roster": payload }),
            });
        }
    }
    /// Immediately reset reconnect backoff timers (e.g. on OS wake or network interface change).
    pub fn trigger_reconnect(&self, reason: &str) {
        tracing::info!(event = "reconnect_triggered", reason);
        self.reconnect_notify.notify_waiters();
    }
    pub fn capabilities(&self) -> Result<tunakvm_protocol::capability::Capabilities> {
        use tunakvm_protocol::capability::{Capabilities, Codec, Features, Role};
        let video = self.video.service.get();
        let ready = video.map(|s| s.readiness()).transpose()?;
        Ok(Capabilities {
            platform: std::env::consts::OS.into(),
            roles: if video.is_some() {
                vec![Role::Host, Role::DisplaySink, Role::InputSource]
            } else {
                vec![Role::InputSource]
            },
            features: Features {
                virtual_display: ready
                    .as_ref()
                    .is_some_and(|v| v["virtual_display"].as_bool().unwrap_or(v["ready"] == true)),
                hardware_encode: ready
                    .as_ref()
                    .is_some_and(|v| v["hardware_encode_available"] == true),
                hardware_decode: ready
                    .as_ref()
                    .is_some_and(|v| v["hardware_decode_available"] == true),
                touch: false,
                stylus: false,
                audio_capture: self.audio.service.get().is_some(),
                usb_ip: self.usb.service.get().is_some(),
            },
            codecs: if video.is_some() {
                ready
                    .as_ref()
                    .and_then(|v| v["codecs"].as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|c| match c.as_str() {
                                Some("h264") => Some(Codec::H264),
                                Some("hevc") => Some(Codec::Hevc),
                                Some("lossless" | "bgra_lossless") => Some(Codec::BgraLossless),
                                _ => None,
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            } else {
                vec![]
            },
            max_displays: ready
                .as_ref()
                .and_then(|v| v["max_displays"].as_u64())
                .unwrap_or(0)
                .min(64) as u32,
        })
    }
    pub fn focus_target(&self) -> String {
        self.state
            .lock()
            .unwrap()
            .focus
            .as_ref()
            .map(|(id, _)| id.clone())
            .unwrap_or_else(|| "local".into())
    }
    pub fn audio_targets(&self, focus_only: bool) -> Vec<quinn::Connection> {
        let s = self.state.lock().unwrap();
        s.peers
            .iter()
            .filter(|(id, _)| {
                !focus_only
                    || s.focus.as_ref().is_some_and(|(f, _)| f == *id)
                    || s.peers.get(*id).is_some_and(|p| p.receive_epoch.is_some())
            })
            .map(|(_, p)| p.connection.clone())
            .collect()
    }
    pub fn send_control(&self, peer: &str, frame: Control) -> Result<()> {
        self.state
            .lock()
            .unwrap()
            .peers
            .get(peer)
            .context("peer disconnected")?
            .sender
            .try_send(frame)
            .context("control queue full")?;
        Ok(())
    }
    pub fn next_sequence(&self) -> u64 {
        self.epoch.fetch_add(1, Ordering::Relaxed)
    }
    pub fn peer_primary(&self, peer: &str) -> Result<Monitor> {
        self.state
            .lock()
            .unwrap()
            .peers
            .get(peer)
            .context("peer offline")?
            .topology
            .iter()
            .find(|m| m.primary)
            .cloned()
            .context("peer primary monitor missing")
    }
    pub fn peer_capabilities(
        &self,
        peer: &str,
    ) -> Result<tunakvm_protocol::capability::Capabilities> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .peers
            .get(peer)
            .context("peer offline")?
            .capabilities
            .clone())
    }
    pub fn peer_connection(&self, peer: &str) -> Result<quinn::Connection> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .peers
            .get(peer)
            .context("peer not connected")?
            .connection
            .clone())
    }
    pub fn broadcast(&self, frame: Control) {
        let s = self.state.lock().unwrap();
        for p in s.peers.values() {
            if p.sender.try_send(frame.clone()).is_err() {
                p.connection.close(1u32.into(), b"control queue full");
            }
        }
    }
    pub fn release(&self, reason: &str) -> Result<()> {
        let video_cleanup = if reason == "focus_switch" {
            Ok(())
        } else {
            self.stop_takeover()
        };
        self.platform.set_forwarding(false)?;
        let mut s = self.state.lock().unwrap();
        let held = s.sent.pressed();
        if let Some((id, epoch)) = s.focus.clone() {
            if let Some(p) = s.peers.get(&id) {
                for k in held {
                    if p.sender
                        .try_send(Control::Key {
                            epoch,
                            packet: Packet::Key {
                                vk: k.vk,
                                scan: k.scan,
                                extended: k.extended,
                                down: false,
                            },
                        })
                        .is_err()
                    {
                        p.connection.close(1u32.into(), b"release queue full");
                        break;
                    }
                }
            }
        }
        for p in s.peers.values_mut() {
            p.receive_epoch = None;
            if p.sender.try_send(Control::ForceReleaseAllKeys).is_err() {
                p.connection.close(1u32.into(), b"release queue full");
            }
        }
        s.focus = None;
        s.sent = KeyBitmap::default();
        s.last_release = reason.into();
        self.focus_notify.notify_one();
        drop(s);
        self.platform.release()?;
        tracing::info!(event = "release", reason);
        video_cleanup
    }
    pub fn switch(&self, target: &str) -> Result<()> {
        self.release("focus_switch")?;
        if target == "local" {
            return Ok(());
        }
        if self.platform.status().emergency_latched {
            bail!("emergency latch active");
        }
        let epoch = self.epoch.fetch_add(1, Ordering::SeqCst);
        let mut s = self.state.lock().unwrap();
        let p = s.peers.get(target).context("target is not connected")?;
        p.sender
            .try_send(Control::Focus {
                epoch,
                active: true,
            })
            .context("focus queue full")?;
        if let Err(e) = self.platform.set_forwarding(true) {
            let _ = p.sender.try_send(Control::ForceReleaseAllKeys);
            return Err(e);
        }
        s.focus = Some((target.into(), epoch));
        self.focus_notify.notify_one();
        tracing::info!(event = "focus", target, epoch);
        Ok(())
    }
    fn assigned_input_bounds(&self, peer: &str) -> Option<[i32; 4]> {
        let active = self
            .video
            .active
            .lock()
            .unwrap()
            .values()
            .find(|a| a.source && a.peer == peer)
            .cloned()?;
        let id = active.spec.display_id?;
        active.service.display_bounds(&id).ok().or_else(|| {
            self.platform
                .topology()
                .ok()?
                .into_iter()
                .find(|m| m.name == id)
                .map(|m| m.rect)
        })
    }
    fn inject_peer_packet(&self, peer: &str, packet: &Packet) -> Result<()> {
        if let Some(bounds) = self.assigned_input_bounds(peer) {
            self.platform.inject_in_display(packet, bounds)
        } else {
            self.platform.inject(packet)
        }
    }
    pub fn remote_active(&self) -> bool {
        self.state.lock().unwrap().focus.is_some()
    }
    pub fn send_packet(&self, mut packet: Packet) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        let (id, epoch) = s.focus.clone().context("focus is local")?;
        let p = s.peers.get(&id).context("peer disconnected")?;
        if *self.key_mapping.lock().unwrap() == tunakvm_protocol::input::KeyMapping::Raw
            && ((std::env::consts::OS == "macos") != (p.capabilities.platform == "macos"))
        {
            if let Packet::Key {
                vk, scan, extended, ..
            } = &mut packet
            {
                *vk = match *vk {
                    0x11 | 0xa2 => 0x5b,
                    0xa3 => 0x5c,
                    0x5b => 0xa2,
                    0x5c => 0xa3,
                    v => v,
                };
                *scan = 0;
                *extended = matches!(*vk, 0x5b | 0x5c | 0xa3);
            }
        }
        match packet {
            Packet::Motion { .. } | Packet::Wheel { .. } => {
                let d = Datagram {
                    seq: self.epoch.fetch_add(1, Ordering::Relaxed),
                    epoch,
                    packet,
                };
                p.connection.send_datagram(serde_json::to_vec(&d)?.into())?;
            }
            _ => {
                p.sender
                    .try_send(Control::Key {
                        epoch,
                        packet: packet.clone(),
                    })
                    .context("control input queue full")?;
                if let Packet::Key {
                    vk,
                    scan,
                    extended,
                    down,
                } = packet
                {
                    s.sent.update(KeyStroke { vk, scan, extended }, down);
                }
            }
        }
        Ok(())
    }
    pub fn status(&self) -> Result<Value> {
        let s = self.state.lock().unwrap();
        let peers=s.peers.iter().map(|(id,p)|json!({"id":id,"address":p.connection.remote_address(),"rtt_ms":p.connection.rtt().as_secs_f64()*1000.,"connected_ms":p.connected_at.elapsed().as_millis()})).collect::<Vec<_>>();
        let mut value = json!({"node_id":self.node_id,"listen":self.config.listen,"listening":!self.stopping.load(Ordering::SeqCst),"controlled_by":s.peers.iter().find(|(_,p)|p.receive_epoch.is_some()).map(|(id,_)|id),"online":!peers.is_empty(),"peers":peers,"focus":s.focus.as_ref().map(|x|x.0.as_str()).unwrap_or("local"),"sent_keys":s.sent.count(),"last_release":s.last_release,"last_disconnect_error":s.last_disconnect_error,"disconnect_release_us":s.last_release_us,"last_heartbeat_release_ms":s.last_heartbeat_release_ms,"last_reconnect_gap_ms":s.last_gap_ms,"input":self.platform.status(),"working_set_bytes":self.platform.memory_bytes()?,"test_rpc":self.test_rpc});
        drop(s);
        value["mode"] = self.mode_status();
        value["audio"] = match self.audio.service.get() {
            Some(a) => a
                .status()
                .unwrap_or_else(|e| json!({"error":e.to_string()})),
            None => Value::Null,
        };
        value["usb"] = self.usb.status();
        value["scene"] = self.scene_status();
        value["clipboard"] = self.clipboard.progress.status();
        Ok(value)
    }
    pub fn topology(&self) -> Result<Value> {
        let s = self.state.lock().unwrap();
        Ok(
            json!({"local":{"node_id":self.node_id,"monitors":self.platform.topology()?},"peers":s.peers.iter().map(|(id,p)|json!({"node_id":id,"monitors":p.topology,"edge":self.peer_edge(id)})).collect::<Vec<_>>()}),
        )
    }
    pub async fn events(self: Arc<Self>, mut rx: mpsc::Receiver<DesktopEvent>) {
        while let Some(e) = rx.recv().await {
            if let DesktopEvent::Scene(name) = e {
                let a = self.clone();
                tokio::spawn(async move {
                    if let Err(e) = a.scene_apply(&name).await {
                        tracing::warn!(event="hotkey_scene_failed",scene=name,error=%e);
                    }
                });
                continue;
            }
            let result = (|| -> Result<()> {
                match e {
                    DesktopEvent::Scene(_) => bail!("unexpected scene event"),
                    DesktopEvent::Emergency => self.release("emergency"),
                    DesktopEvent::SessionLocked => self.release("session_changed"),
                    DesktopEvent::Toggle if self.takeover_active() => Ok(()),
                    DesktopEvent::Edge { .. } if self.takeover_active() => Ok(()),
                    DesktopEvent::Toggle => {
                        let target = {
                            let s = self.state.lock().unwrap();
                            if s.focus.is_some() {
                                "local".into()
                            } else {
                                s.peers.keys().next().cloned().unwrap_or("local".into())
                            }
                        };
                        self.switch(&target)
                    }
                    DesktopEvent::Input(p) => self.send_packet(p),
                    DesktopEvent::Edge { side, fraction } => {
                        let incoming = {
                            let s = self.state.lock().unwrap();
                            s.peers
                                .iter()
                                .find(|(_, p)| p.receive_epoch.is_some())
                                .map(|(_, p)| p.sender.clone())
                        };
                        if let Some(tx) = incoming {
                            tx.try_send(Control::ReturnFocus { fraction })
                                .context("return queue full")
                                .and_then(|_| self.release("edge_return"))
                        } else {
                            let target = {
                                let s = self.state.lock().unwrap();
                                s.peers
                                    .keys()
                                    .find(|id| self.peer_edge(id) == side)
                                    .cloned()
                            };
                            if let Some(t) = target {
                                self.switch(&t)?;
                                let s = self.state.lock().unwrap();
                                let peer =
                                    s.peers.get(&t).context("peer lost during edge switch")?;
                                let epoch = s.focus.as_ref().context("focus lost")?.1;
                                let m = peer
                                    .topology
                                    .iter()
                                    .find(|m| m.primary)
                                    .context("remote primary monitor missing")?;
                                let (x, y) =
                                    crate::modules::mode::edge_point(m.rect, &side, fraction, true);
                                peer.sender
                                    .try_send(Control::Place { epoch, x, y })
                                    .context("placement queue full")?;
                                Ok(())
                            } else {
                                Ok(())
                            }
                        }
                    }
                }
            })();
            if let Err(e) = result {
                tracing::warn!(event="input_event_error",error=%e);
                let _ = self.release("input_error");
            }
        }
    }
    pub async fn network(self: Arc<Self>, endpoint: quinn::Endpoint) {
        for peer in self
            .config
            .trusted_peers
            .iter()
            .filter(|p| p.connect)
            .cloned()
        {
            let a = self.clone();
            let e = endpoint.clone();
            tokio::spawn(async move {
                const INITIATOR_INTERVAL: Duration = Duration::from_millis(1500);
                const RESPONDER_GRACE: Duration = Duration::from_secs(6);
                const RESPONDER_PROBE_INITIAL: Duration = Duration::from_secs(3);
                const RESPONDER_PROBE_MAX: Duration = Duration::from_secs(6);

                let is_initiator = is_dial_initiator(&a.node_id, &peer.fingerprint);
                let mut offline_since: Option<Instant> = None;
                let mut responder_backoff = RESPONDER_PROBE_INITIAL;
                let mut stop = a.shutdown.subscribe();

                // Never-exiting reconnect loop: only terminates on explicit daemon shutdown.
                loop {
                    if a.stopping.load(Ordering::Relaxed) || *stop.borrow() {
                        break;
                    }
                    if a.is_peer_connected(&peer.fingerprint) {
                        offline_since = None;
                        responder_backoff = RESPONDER_PROBE_INITIAL;
                        tokio::select! {
                            _ = stop.changed() => break,
                            _ = a.reconnect_notify.notified() => {}
                            _ = tokio::time::sleep(Duration::from_millis(500)) => {}
                        }
                        continue;
                    }

                    let since = *offline_since.get_or_insert_with(Instant::now);

                    // Responder passively waits for the Initiator during the first 6s offline.
                    if !is_initiator && since.elapsed() < RESPONDER_GRACE {
                        let remaining = RESPONDER_GRACE.saturating_sub(since.elapsed());
                        let wait = remaining.min(Duration::from_millis(500));
                        let mut woke_by_event = false;
                        tokio::select! {
                            _ = stop.changed() => break,
                            _ = a.reconnect_notify.notified() => {
                                // Only break grace early if already offline for > 1.5s and
                                // an OS wake/network event explicitly asked for immediate retry.
                                if since.elapsed() >= Duration::from_millis(1500) {
                                    woke_by_event = true;
                                }
                            }
                            _ = tokio::time::sleep(wait) => {}
                        }
                        if !woke_by_event {
                            continue;
                        }
                    }

                    // Double-check before dialing in case an inbound connection arrived.
                    if a.is_peer_connected(&peer.fingerprint) {
                        offline_since = None;
                        continue;
                    }

                    let attempt_started = Instant::now();
                    let result = async {
                        let c = tokio::time::timeout(
                            Duration::from_millis(1400),
                            connect_device(&e, peer.address),
                        )
                        .await??;
                        if peer_fingerprint(&c)? != peer.fingerprint {
                            c.close(2u32.into(), b"pin mismatch");
                            bail!("pin mismatch");
                        }
                        a.clone().connection(c, true).await
                    }
                    .await;

                    if let Err(err) = result {
                        tracing::warn!(
                            event = "connect_retry",
                            peer = %peer.fingerprint,
                            initiator = is_initiator,
                            error = %err
                        );
                    }

                    if a.stopping.load(Ordering::Relaxed) || *stop.borrow() {
                        break;
                    }

                    // If a session died immediately (<1s), enforce full backoff without 0ms wake-burst
                    // to prevent rapid reconnect flapping in the UI.
                    let short_lived = attempt_started.elapsed() < Duration::from_secs(1);
                    let sleep_dur = if is_initiator {
                        INITIATOR_INTERVAL
                    } else {
                        let d = responder_backoff;
                        responder_backoff = (responder_backoff * 2).min(RESPONDER_PROBE_MAX);
                        d
                    };
                    if short_lived {
                        tokio::select! {
                            _ = stop.changed() => break,
                            _ = tokio::time::sleep(sleep_dur) => {}
                        }
                    } else {
                        tokio::select! {
                            _ = stop.changed() => break,
                            _ = a.reconnect_notify.notified() => {
                                responder_backoff = RESPONDER_PROBE_INITIAL;
                            }
                            _ = tokio::time::sleep(sleep_dur) => {}
                        }
                    }
                }
            });
        }
        while let Some(incoming) = endpoint.accept().await {
            let a = self.clone();
            tokio::spawn(async move {
                match incoming.await {
                    Ok(c) => {
                        if let Err(e) = a.connection(c, false).await {
                            tracing::warn!(event="session_end",error=%e);
                        }
                    }
                    Err(e) => tracing::warn!(event="tls_reject",error=%e),
                }
            });
            if self.stopping.load(Ordering::Relaxed) {
                break;
            }
        }
    }
    async fn connection(
        self: Arc<Self>,
        connection: quinn::Connection,
        outbound: bool,
    ) -> Result<()> {
        let peer = peer_fingerprint(&connection)?;
        if !self.is_trusted_peer(&peer) {
            connection.close(2u32.into(), b"untrusted certificate");
            bail!("untrusted certificate");
        }
        let (mut writer, mut reader) = tokio::time::timeout(Duration::from_secs(2), async {
            if outbound {
                connection.open_bi().await
            } else {
                connection.accept_bi().await
            }
        })
        .await??;
        writer
            .set_priority(i32::MAX)
            .context("control stream priority")?;
        write_frame(
            &mut writer,
            &Control::Hello {
                version: tunakvm_protocol::PROTOCOL_VERSION,
                node_id: self.node_id.clone(),
                topology: self.platform.topology()?,
                capabilities: self.capabilities()?,
            },
        )
        .await?;
        let hello: Control =
            tokio::time::timeout(Duration::from_secs(2), read_frame(&mut reader)).await??;
        let (topology, capabilities) = match hello {
            Control::Hello {
                version: tunakvm_protocol::PROTOCOL_VERSION,
                node_id,
                topology,
                capabilities,
            } if node_id == peer => {
                capabilities.validate()?;
                (topology, capabilities)
            }
            _ => {
                bail!("invalid peer hello");
            }
        };
        self.video.cancelled.lock().unwrap().remove(&peer);
        let (tx, mut rx) = mpsc::channel(256);
        let token = self.session_counter.fetch_add(1, Ordering::SeqCst);
        let preempted_old = {
            let mut s = self.state.lock().unwrap();
            let old = s.peers.remove(&peer);
            if let Some(at) = s.last_disconnect {
                s.last_gap_ms = Some(at.elapsed().as_millis());
            }
            s.peers.insert(
                peer.clone(),
                PeerState {
                    session_token: token,
                    capabilities,
                    connection: connection.clone(),
                    sender: tx,
                    topology,
                    receive_epoch: None,
                    last_seq: 0,
                    connected_at: Instant::now(),
                },
            );
            old.map(|o| (o.session_token, o.connection))
        };
        if let Some((old_token, old_conn)) = preempted_old {
            tracing::info!(
                event = "session_preempted",
                peer = %peer,
                old_token,
                new_token = token
            );
            old_conn.close(3u32.into(), b"preempted by newer authenticated session");
        }
        if let Some(source) = self.clipboard.source.lock().unwrap().as_ref() {
            if let Some(p) = self.state.lock().unwrap().peers.get(&peer) {
                let _ = p.sender.try_send(Control::ClipboardOffer {
                    offer: source.offer.clone(),
                });
            }
        }
        let usb_app = self.clone();
        tokio::spawn(async move {
            usb_app.usb_reconcile().await;
        });
        tracing::info!(event = "connected", peer = %peer, token, outbound);
        let read_app = self.clone();
        let read_peer = peer.clone();
        let last_heartbeat = Arc::new(Mutex::new(Instant::now()));
        let heartbeat_observed = last_heartbeat.clone();
        let read_loop = async move {
            const HEARTBEAT_TIMEOUT: Duration = Duration::from_millis(2500);
            let mut deadline = tokio::time::Instant::now() + HEARTBEAT_TIMEOUT;
            loop {
                let frame: Control = tokio::time::timeout_at(deadline, read_frame(&mut reader))
                    .await
                    .context("heartbeat timeout")??;
                if matches!(frame, Control::Heartbeat { .. }) {
                    *heartbeat_observed.lock().unwrap() = Instant::now();
                }
                deadline = tokio::time::Instant::now() + HEARTBEAT_TIMEOUT;
                read_app.received(&read_peer, frame)?;
            }
        };
        let write_loop = async move {
            let mut beat = tokio::time::interval(Duration::from_millis(500));
            let mut seq = 0;
            loop {
                tokio::select! {
                    _ = beat.tick() => {
                        seq += 1;
                        write_frame(&mut writer, &Control::Heartbeat { seq }).await?;
                    },
                    c = rx.recv() => {
                        let frame = c.context("control writer closed")?;
                        if let Control::TestHeartbeatPause { milliseconds } = frame {
                            tokio::time::sleep(Duration::from_millis(milliseconds.min(5000))).await;
                        } else {
                            write_frame(&mut writer, &frame).await?;
                        }
                    }
                }
            }
        };
        let data_app = self.clone();
        let data_peer = peer.clone();
        let data_conn = connection.clone();
        let data_loop = async move {
            loop {
                let data = data_conn.read_datagram().await?;
                if data.starts_with(b"LKA1") {
                    if let Err(e) = data_app.audio.receive(&data_peer, &data) {
                        tracing::warn!(event="audio_receive",error=%e);
                    }
                    continue;
                }
                if data.len() > 2048 {
                    bail!("oversized datagram");
                }
                let d: Datagram = serde_json::from_slice(&data)?;
                let mut s = data_app.state.lock().unwrap();
                let p = s.peers.get_mut(&data_peer).context("disconnected")?;
                if p.receive_epoch == Some(d.epoch) && d.seq > p.last_seq {
                    if !matches!(d.packet, Packet::Motion { .. } | Packet::Wheel { .. }) {
                        bail!("invalid realtime packet");
                    }
                    p.last_seq = d.seq;
                    data_app.inject_peer_packet(&data_peer, &d.packet)?;
                }
            }
        };
        let video_loop = self.clone().video_streams(connection.clone(), peer.clone());
        let file_loop = self.clone().file_streams(connection.clone());
        let mut stop = self.shutdown.subscribe();
        let result: Result<()> = tokio::select! {r=video_loop=>r,r=read_loop=>r,r=write_loop=>r,r=data_loop=>r,r=file_loop=>r,_=stop.changed()=>Ok(())};
        // Only clean up peer state if this session is still the active owner (not preempted).
        let disconnected = Instant::now();
        let removed_current = {
            let mut s = self.state.lock().unwrap();
            let is_current = s
                .peers
                .get(&peer)
                .is_some_and(|p| p.session_token == token);
            if is_current {
                s.peers.remove(&peer);
                s.last_disconnect = Some(disconnected);
                s.last_disconnect_error = result
                    .as_ref()
                    .err()
                    .map(|e| format!("{e:#}"))
                    .unwrap_or_else(|| "shutdown".into());
            }
            is_current
        };
        if removed_current {
            for lease in self.usb.leases.lock().unwrap().values_mut() {
                if lease.owner == peer {
                    lease.state = "disconnected".into();
                }
            }
            self.pending.lock().unwrap().retain(|_, (p, _)| p != &peer);
            let _ = self.reclaim_video_peer(&peer);
            if self.focus_target() == peer {
                let _ = self.platform.set_forwarding(false);
                self.state.lock().unwrap().focus = None;
            }
            let _ = self.platform.release();
            self.state.lock().unwrap().last_release_us = Some(disconnected.elapsed().as_micros());
            self.state.lock().unwrap().last_heartbeat_release_ms =
                Some(last_heartbeat.lock().unwrap().elapsed().as_millis());
            // Wake dial loops immediately so initiator reconnects without stale backoff.
            self.reconnect_notify.notify_waiters();
            tracing::info!(event = "disconnected", peer = %peer, token);
        } else {
            tracing::info!(event = "preempted_session_cleaned", peer = %peer, token);
        }
        connection.close(0u32.into(), b"session closed");
        result
    }
    fn received(self: &Arc<Self>, peer: &str, frame: Control) -> Result<()> {
        match frame {
            Control::VideoPresented { session, pts_100ns } => {
                let active = self.video.active.lock().unwrap().get(&session).cloned();
                if let Some(active) = active {
                    if active.peer != peer || !active.source {
                        bail!("presentation feedback ownership mismatch");
                    }
                    let _ = active.service.acknowledge_presented(pts_100ns);
                }
                return Ok(());
            }
            Control::ExitTakeover { session } => {
                self.video
                    .cancelled
                    .lock()
                    .unwrap()
                    .entry(peer.into())
                    .and_modify(|s| *s = (*s).max(session))
                    .or_insert(session);
                let active = self
                    .video
                    .active
                    .lock()
                    .unwrap()
                    .get(&session)
                    .filter(|a| a.peer == peer)
                    .cloned();
                if let Some(active) = active {
                    self.stop_video_session(session)?;
                    if active.source {
                        if let Some(id) = active.spec.display_id {
                            let item = self
                                .video
                                .matrix
                                .lock()
                                .unwrap()
                                .list()
                                .into_iter()
                                .find(|d| d.display_id == id && d.virtual_display);
                            if let Some(item) = item {
                                self.video
                                    .service
                                    .get()
                                    .context("video disabled")?
                                    .destroy_display(&id)?;
                                self.video
                                    .matrix
                                    .lock()
                                    .unwrap()
                                    .destroy(&id, item.generation)?;
                            }
                        }
                    }
                    self.platform.release()?;
                }
                return Ok(());
            }
            Control::ClipboardAck { generation } => {
                if let Some((id, at)) = self.clipboard.sent.lock().unwrap().as_ref() {
                    if *id == generation {
                        *self.clipboard.ack_ms.lock().unwrap() =
                            Some(at.elapsed().as_secs_f64() * 1000.);
                    }
                }
                return Ok(());
            }
            Control::ModuleReply { id, result, error } => {
                let mut pending = self.pending.lock().unwrap();
                if pending.get(&id).is_some_and(|(p, _)| p == peer) {
                    if let Some((_, tx)) = pending.remove(&id) {
                        let _ = tx.send(match error {
                            Some(e) => Err(e),
                            None => result.ok_or_else(|| "missing module result".into()),
                        });
                    }
                }
                return Ok(());
            }
            Control::ModuleRequest { id, method, params } => {
                let a = self.clone();
                let peer = peer.to_owned();
                tokio::spawn(async move {
                    let permitted = matches!(
                        method.as_str(),
                        "video.enter"
                            | "topology.peer_edge"
                            | "audio.configure"
                            | "audio.set_transceiver"
                            | "audio.status"
                            | "audio.route"
                            | "audio.set-peer"
                            | "display.read"
                            | "display.list"
                            | "display.probe"
                            | "display.set-input"
                            | "display.set-brightness"
                            | "display.set-vcp"
                            | "usb.assign"
                            | "usb.status"
                            | "usb.import"
                            | "usb.release-import"
                            | "group.roster.sync"
                    );
                    let result = if !permitted {
                        Err(anyhow::anyhow!("remote module method forbidden"))
                    } else if method == "topology.peer_edge" && params["peer_id"] != peer {
                        Err(anyhow::anyhow!("topology identity mismatch"))
                    } else if method == "usb.import" && params["owner"] != peer {
                        Err(anyhow::anyhow!("USB exporter identity mismatch"))
                    } else if method == "video.enter" {
                        a.video_enter(&peer, params).await
                    } else if method == "group.roster.sync" {
                        a.rpc("group.import_roster", params).await
                    } else {
                        a.rpc(&method, params).await
                    };
                    let frame = match result {
                        Ok(v) => Control::ModuleReply {
                            id,
                            result: Some(v),
                            error: None,
                        },
                        Err(e) => Control::ModuleReply {
                            id,
                            result: None,
                            error: Some(format!("{e:#}")),
                        },
                    };
                    let s = a.state.lock().unwrap();
                    if let Some(p) = s.peers.get(&peer) {
                        let _ = p.sender.try_send(frame);
                    }
                });
                return Ok(());
            }
            _ => {}
        }
        if let Control::ClipboardOffer { offer } = frame {
            if let Err(e) = self.receive_clipboard(peer, offer) {
                // Clipboard sync failures (e.g. OS clipboard busy) must never tear down the QUIC session.
                tracing::warn!(event = "clipboard_receive_ignored", peer = %peer, error = %e);
            }
            return Ok(());
        }
        let mut s = self.state.lock().unwrap();
        let p = s.peers.get_mut(peer).context("unknown peer")?;
        match frame {
            Control::ClipboardAck { .. }
            | Control::ModuleReply { .. }
            | Control::ModuleRequest { .. } => {
                bail!("unexpected module dispatch")
            }
            Control::VideoPresented { .. } => bail!("unexpected feedback dispatch"),
            Control::ExitTakeover { .. } => bail!("unexpected takeover dispatch"),
            Control::ClipboardOffer { .. } => bail!("unexpected clipboard dispatch"),
            Control::TestHeartbeatPause { .. } => bail!("test pause is local writer only"),
            Control::Heartbeat { .. } => {}
            Control::Focus { epoch, active } => {
                if self.platform.status().emergency_latched
                    || (self.takeover_active()
                        && !self
                            .video
                            .active
                            .lock()
                            .unwrap()
                            .values()
                            .any(|a| a.source && a.peer == peer))
                {
                    tracing::warn!(event = "focus_rejected_emergency_or_takeover", peer = %peer);
                    return Ok(());
                }
                self.platform.release()?;
                if active {
                    if let Some([left, top, right, bottom]) = self.assigned_input_bounds(peer) {
                        self.platform
                            .place_cursor((left + right) / 2, (top + bottom) / 2)?;
                    }
                }
                p.receive_epoch = if active { Some(epoch) } else { None };
                p.last_seq = 0;
                s.focus = None;
                s.sent = KeyBitmap::default();
                self.focus_notify.notify_one();
            }
            Control::ForceReleaseAllKeys => {
                p.receive_epoch = None;
                self.platform.release()?;
                if s.focus.as_ref().is_some_and(|(id, _)| id == peer) {
                    s.focus = None;
                    s.sent = KeyBitmap::default();
                    s.last_release = "remote_release".into();
                }
            }
            Control::UnifiedInput { epoch, frame } => {
                if p.receive_epoch == Some(epoch) {
                    frame.validate()?;
                    if matches!(frame, tunakvm_protocol::input::InputFrame::InputReleaseAll) {
                        self.platform.release()?;
                    } else {
                        if let tunakvm_protocol::input::InputFrame::InputPointer {
                            dx: _,
                            dy: _,
                            absolute: Some([x, y]),
                            buttons,
                            wheel,
                        } = &frame
                        {
                            if let Some([left, top, right, bottom]) =
                                self.assigned_input_bounds(peer)
                            {
                                self.platform.place_cursor(
                                    left + ((right - left - 1) as f64 * x).round() as i32,
                                    top + ((bottom - top - 1) as f64 * y).round() as i32,
                                )?;
                                self.platform.inject_unified(
                                    &tunakvm_protocol::input::InputFrame::InputPointer {
                                        dx: 0.,
                                        dy: 0.,
                                        absolute: None,
                                        buttons: *buttons,
                                        wheel: *wheel,
                                    },
                                )?;
                            } else {
                                self.platform.inject_unified(&frame)?;
                            }
                        } else {
                            self.platform.inject_unified(&frame)?;
                        }
                    }
                }
            }
            Control::Key { epoch, packet } => {
                if p.receive_epoch == Some(epoch) {
                    if matches!(packet, Packet::Motion { .. } | Packet::Wheel { .. }) {
                        bail!("realtime packet on key channel");
                    }
                    self.inject_peer_packet(peer, &packet)?;
                }
            }
            Control::ReturnFocus { fraction } => {
                drop(s);
                self.release("remote_edge_return")?;
                let topology = self.platform.topology()?;
                let (x, y) = crate::modules::mode::desktop_edge_point(
                    &topology,
                    &self.peer_edge(peer),
                    fraction,
                )?;
                self.platform.place_cursor(x, y)?;
            }
            Control::Place { epoch, x, y } => {
                if p.receive_epoch == Some(epoch) {
                    let monitors = self.platform.topology()?;
                    if monitors
                        .iter()
                        .any(|m| x >= m.rect[0] && x < m.rect[2] && y >= m.rect[1] && y < m.rect[3])
                    {
                        self.platform.place_cursor(x, y)?;
                    } else {
                        bail!("placement outside desktop");
                    }
                }
            }
            Control::Hello { .. } => bail!("duplicate hello"),
        };
        Ok(())
    }
    pub async fn module_call(&self, peer: &str, method: &str, params: Value) -> Result<Value> {
        let id = self.next_sequence();
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.pending.lock().unwrap().insert(id, (peer.into(), tx));
        let sent = (|| -> Result<()> {
            let s = self.state.lock().unwrap();
            s.peers
                .get(peer)
                .context("module peer disconnected")?
                .sender
                .try_send(Control::ModuleRequest {
                    id,
                    method: method.into(),
                    params,
                })
                .context("module queue full")?;
            Ok(())
        })();
        if let Err(e) = sent {
            self.pending.lock().unwrap().remove(&id);
            return Err(e);
        }
        let result = tokio::time::timeout(Duration::from_secs(20), rx).await;
        self.pending.lock().unwrap().remove(&id);
        result
            .context("remote module timeout")?
            .context("remote module cancelled")?
            .map_err(anyhow::Error::msg)
    }
    pub fn rpc<'a>(
        self: &'a Arc<Self>,
        method: &'a str,
        params: Value,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value>> + Send + 'a>> {
        Box::pin(async move {
            if matches!(
                method,
                "display.enumerate"
                    | "display.create"
                    | "display.assign"
                    | "display.resize"
                    | "display.destroy"
                    | "display.stream.start"
                    | "display.stream.stop"
            ) {
                return self.display_matrix_rpc(method, params).await;
            }
            if method.starts_with("display.") {
                let service = self
                    .scene
                    .display
                    .get()
                    .context("display service disabled")?
                    .clone();
                let method = method.to_owned();
                return tokio::task::spawn_blocking(move || service.execute(&method, params))
                    .await?;
            }
            match method {
                "scene.list" => return Ok(json!(self.config.scenes)),
                "scene.status" => return Ok(self.scene_status()),
                "scene.apply" => {
                    return self
                        .scene_apply(params["name"].as_str().context("scene name required")?)
                        .await
                }
                _ => {}
            }
            if method.starts_with("usb.") {
                return self.usb_rpc(method, params).await;
            }
            if method.starts_with("audio.") {
                let app = self.clone();
                let method = method.to_owned();
                return tokio::task::spawn_blocking(move || app.audio_rpc(&method, params)).await?;
            }
            match method {
                "permissions.get" => Ok(
                    json!({"platform":std::env::consts::OS,"input":self.platform.status(),"video":self.video.service.get().map(|v|v.readiness()).transpose()?}),
                ),
                "keyboard.mapping.get" => Ok(json!({"mode":*self.key_mapping.lock().unwrap()})),
                "keyboard.mapping.set" => {
                    let mapping: tunakvm_protocol::input::KeyMapping =
                        serde_json::from_value(params["mode"].clone())?;
                    self.release("focus_switch")?;
                    *self.key_mapping.lock().unwrap() = mapping;
                    Ok(json!({"mode":mapping}))
                }
                "discovery.list" => {
                    let known: Vec<std::net::SocketAddr> = self
                        .config
                        .trusted_peers
                        .iter()
                        .map(|p| p.address)
                        .collect();
                    let target = params["target"].as_str().unwrap_or("255.255.255.255:24874");
                    let timeout_ms = params["timeout_ms"].as_u64().unwrap_or(1200);
                    let parsed: std::net::SocketAddr = target.parse()?;
                    if parsed.ip() == std::net::IpAddr::V4(std::net::Ipv4Addr::BROADCAST) {
                        let report = tunakvm_protocol::discovery::discover_with_report(
                            Vec::new(),
                            known,
                            Some(parsed.port()),
                            timeout_ms,
                        )
                        .await?;
                        Ok(json!(report.devices))
                    } else {
                        Ok(json!(
                            tunakvm_protocol::discovery::discover(parsed, timeout_ms).await?
                        ))
                    }
                }
                "discovery.diagnose" => {
                    let known: Vec<std::net::SocketAddr> = self
                        .config
                        .trusted_peers
                        .iter()
                        .map(|p| p.address)
                        .collect();
                    let timeout_ms = params["timeout_ms"].as_u64().unwrap_or(1200);
                    let report = tunakvm_protocol::discovery::discover_with_report(
                        Vec::new(),
                        known,
                        None,
                        timeout_ms,
                    )
                    .await?;
                    Ok(json!(report))
                }
                "group.status" => {
                    let connected_ids: std::collections::HashSet<String> = {
                        let st = self.state.lock().unwrap();
                        st.peers
                            .iter()
                            .filter(|(_, p)| p.connection.close_reason().is_none())
                            .map(|(k, _)| k.clone())
                            .collect()
                    };
                    let g = self.group.lock().unwrap();
                    let is_admin = g.has_admin_key();
                    if let Some(roster) = g.roster() {
                        let members: Vec<Value> = roster
                            .members
                            .iter()
                            .map(|m| {
                                json!({
                                    "device_id": m.device_id,
                                    "alias": m.alias,
                                    "platform": m.platform,
                                    "role": m.role,
                                    "permissions": m.permissions,
                                    "endpoints": m.endpoints,
                                    "online": m.device_id == self.node_id || connected_ids.contains(&m.device_id),
                                    "is_self": m.device_id == self.node_id,
                                })
                            })
                            .collect();
                        Ok(json!({
                            "active": true,
                            "is_admin": is_admin,
                            "group_id": roster.group_id,
                            "group_name": roster.group_name,
                            "roster_version": roster.roster_version,
                            "admin_device_id": roster.admin_device_id,
                            "members": members,
                            "revoked_device_ids": roster.revoked_device_ids,
                            "roster": roster,
                        }))
                    } else {
                        Ok(json!({
                            "active": false,
                            "is_admin": false,
                            "members": [],
                            "revoked_device_ids": [],
                        }))
                    }
                }
                "group.create" => {
                    let group_name = params["group_name"]
                        .as_str()
                        .context("group_name required")?
                        .to_string();
                    let alias = params["alias"].as_str().unwrap_or("").to_string();
                    let cert = std::fs::read(self.config.identity_dir.join("device.der"))
                        .context("read local device.der")?;
                    let endpoints = params["endpoints"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(|v| v.as_str().map(str::to_string))
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_else(|| {
                            tunakvm_protocol::discovery::enumerate_lan_interfaces()
                                .into_iter()
                                .map(|i| format!("{}:{}", i.local_ip, self.config.listen.port()))
                                .collect()
                        });
                    let roster = {
                        let mut g = self.group.lock().unwrap();
                        g.create_group(self.platform.as_ref(), group_name, alias, &cert, endpoints)?
                    };
                    self.refresh_group_peers()?;
                    Ok(json!({ "roster": roster }))
                }
                "group.invite" => {
                    let alias = params["alias"].as_str().unwrap_or("Member").to_string();
                    let platform = params["platform"].as_str().unwrap_or("unknown").to_string();
                    let cert_der = if let Some(hex_str) = params["certificate_hex"].as_str() {
                        hex::decode(hex_str).context("invalid certificate_hex")?
                    } else if let Some(path_str) = params["certificate_path"].as_str() {
                        std::fs::read(path_str).context("read peer certificate_path")?
                    } else if let Some(dev_id) = params["device_id"].as_str() {
                        let peer = self
                            .config
                            .trusted_peers
                            .iter()
                            .find(|p| p.fingerprint == dev_id)
                            .context("device_id not found in paired trusted_peers; complete SPAKE2 pairing first")?;
                        std::fs::read(&peer.certificate).context("read paired peer certificate")?
                    } else {
                        bail!("certificate_hex, certificate_path, or paired device_id required");
                    };
                    let endpoints: Vec<String> = params["endpoints"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(|v| v.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    let role: tunakvm_protocol::group::GroupRole = params
                        .get("role")
                        .and_then(|v| serde_json::from_value(v.clone()).ok())
                        .unwrap_or(tunakvm_protocol::group::GroupRole::Member);
                    let permissions: tunakvm_protocol::group::DevicePermissions = params
                        .get("permissions")
                        .and_then(|v| serde_json::from_value(v.clone()).ok())
                        .unwrap_or_else(|| match role {
                            tunakvm_protocol::group::GroupRole::Admin => {
                                tunakvm_protocol::group::DevicePermissions::admin_default()
                            }
                            tunakvm_protocol::group::GroupRole::Member => {
                                tunakvm_protocol::group::DevicePermissions::member_default()
                            }
                            tunakvm_protocol::group::GroupRole::Restricted => {
                                tunakvm_protocol::group::DevicePermissions::restricted_default()
                            }
                        });
                    let roster = {
                        let mut g = self.group.lock().unwrap();
                        g.enroll_member(
                            self.platform.as_ref(),
                            &self.node_id,
                            alias,
                            platform,
                            &cert_der,
                            endpoints,
                            role,
                            permissions,
                        )?
                    };
                    self.refresh_group_peers()?;
                    self.broadcast_group_roster(&roster);
                    Ok(json!({ "roster": roster }))
                }
                "group.import_roster" => {
                    let roster_val = params
                        .get("roster")
                        .cloned()
                        .unwrap_or_else(|| params.clone());
                    let incoming: tunakvm_protocol::group::GroupRoster =
                        serde_json::from_value(roster_val)?;
                    let accepted = {
                        let mut g = self.group.lock().unwrap();
                        g.import_roster(incoming)?
                    };
                    self.refresh_group_peers()?;
                    Ok(json!({ "roster": accepted }))
                }
                "group.remove_member" => {
                    let device_id = params["device_id"]
                        .as_str()
                        .context("device_id required")?;
                    let roster = {
                        let mut g = self.group.lock().unwrap();
                        g.remove_member(self.platform.as_ref(), device_id)?
                    };
                    self.refresh_group_peers()?;
                    self.broadcast_group_roster(&roster);
                    Ok(json!({ "roster": roster }))
                }
                "group.set_permissions" => {
                    let device_id = params["device_id"]
                        .as_str()
                        .context("device_id required")?;
                    let role: tunakvm_protocol::group::GroupRole =
                        serde_json::from_value(params["role"].clone())?;
                    let permissions: tunakvm_protocol::group::DevicePermissions =
                        serde_json::from_value(params["permissions"].clone())?;
                    let roster = {
                        let mut g = self.group.lock().unwrap();
                        g.update_permissions(
                            self.platform.as_ref(),
                            &self.node_id,
                            device_id,
                            role,
                            permissions,
                        )?
                    };
                    self.broadcast_group_roster(&roster);
                    Ok(json!({ "roster": roster }))
                }
                "group.sync" => {
                    let roster_opt = self.group.lock().unwrap().roster().cloned();
                    if let Some(roster) = roster_opt {
                        self.broadcast_group_roster(&roster);
                        Ok(json!({ "synced": true, "roster_version": roster.roster_version }))
                    } else {
                        Ok(json!({ "synced": false }))
                    }
                }
                "group.leave" => {
                    {
                        let mut g = self.group.lock().unwrap();
                        g.leave_group()?;
                    }
                    self.refresh_group_peers()?;
                    Ok(json!({ "left": true }))
                }
                "clipboard.status" => Ok(
                    json!({"offer":self.clipboard.remote.lock().unwrap().as_ref().map(|x|&x.1),"source":self.clipboard.source.lock().unwrap().as_ref().map(|s|&s.offer),"metadata_enqueue_rtt_ms":*self.clipboard.ack_ms.lock().unwrap(),"transfer":self.clipboard.progress.status()}),
                ),
                "clipboard.clear-cache" => {
                    self.clipboard
                        .progress
                        .cancelled
                        .store(true, Ordering::Release);
                    self.clipboard.progress.cancel_notify.notify_waiters();
                    self.clipboard
                        .service
                        .get()
                        .context("clipboard disabled")?
                        .clear_cache()?;
                    Ok(json!({"cleared":true}))
                }
                "clipboard.resume" => {
                    self.clipboard
                        .progress
                        .cancelled
                        .store(false, Ordering::Release);
                    Ok(self.clipboard.progress.status())
                }
                "clipboard.cancel" => {
                    self.clipboard
                        .progress
                        .cancelled
                        .store(true, Ordering::Release);
                    self.clipboard.progress.cancel_notify.notify_waiters();
                    Ok(self.clipboard.progress.status())
                }
                "status" | "node.status" => {
                    let app = self.clone();
                    tokio::task::spawn_blocking(move || app.status()).await?
                }
                "capabilities.get" => Ok(
                    json!({"local":self.capabilities()?,"peers":self.state.lock().unwrap().peers.iter().map(|(id,p)|json!({"peer_id":id,"capabilities":p.capabilities})).collect::<Vec<_>>()}),
                ),
                "mode.get" => Ok(self.mode_status()),
                "mode.set" => self.mode_set(params).await,
                "video.status" => Ok(
                    json!({"mode":self.mode_status(),"driver":self.video.service.get().context("video disabled")?.readiness()?}),
                ),
                "topology" => self.topology(),
                "topology.set_peer_edge" => self.set_peer_edge(params).await,
                "topology.peer_edge" => self.apply_peer_edge(params),
                "switch" => {
                    self.switch(params["target"].as_str().context("missing target")?)?;
                    self.status()
                }
                "release" => {
                    self.release("rpc_release")?;
                    self.status()
                }
                "emergency" if self.test_rpc => {
                    self.platform.emergency()?;
                    self.release("test_emergency")?;
                    self.status()
                }
                "test-hotkey" if self.test_rpc => {
                    self.platform.test_emergency_hotkey()?;
                    Ok(json!({"hotkey_sent":true}))
                }
                "stop" if self.test_rpc => {
                    let _ = self.shutdown.send(true);
                    Ok(json!({"stopping":true}))
                }
                "test-heartbeat-pause" if self.test_rpc => {
                    let s = self.state.lock().unwrap();
                    for p in s.peers.values() {
                        p.sender
                            .try_send(Control::TestHeartbeatPause { milliseconds: 3200 })?;
                    }
                    Ok(json!({"heartbeat_pause_ms":3200}))
                }
                "cursor" if self.test_rpc => {
                    self.platform.place_cursor(
                        params["x"].as_i64().context("x required")? as i32,
                        params["y"].as_i64().context("y required")? as i32,
                    )?;
                    self.status()
                }
                "inject-test" if self.test_rpc => {
                    if let Some(events) = params.get("events") {
                        let events: Vec<Packet> = serde_json::from_value(events.clone())?;
                        if events.len() > 1024 {
                            bail!("too many test events");
                        }
                        for p in events {
                            self.send_packet(p)?;
                        }
                    } else {
                        let dx = params["dx"].as_i64().unwrap_or(0).clamp(-32768, 32767) as i32;
                        let dy = params["dy"].as_i64().unwrap_or(0).clamp(-32768, 32767) as i32;
                        self.send_packet(Packet::Motion { dx, dy })?;
                        if let Some(vk) = params["key"].as_u64() {
                            if vk > 255 {
                                bail!("invalid VK");
                            }
                            for down in [true, false] {
                                self.send_packet(Packet::Key {
                                    vk: vk as u16,
                                    scan: 0,
                                    extended: matches!(vk, 0x21..=0x2e | 0x5b | 0x5c | 0xa3 | 0xa5),
                                    down,
                                })?;
                            }
                        }
                    }
                    self.status()
                }
                _ => bail!("unknown or disabled RPC method"),
            }
        })
    }
}

#[cfg(test)]
mod reconnect_stability_tests {
    use super::*;
    use crate::config::{ClipboardConfig, Config, CoreMode, Peer};
    use std::path::PathBuf;

    struct DummyDesktop;
    impl Desktop for DummyDesktop {
        fn set_edges(&self, _: Vec<String>) -> Result<()> {
            Ok(())
        }
        fn set_forwarding(&self, _: bool) -> Result<()> {
            Ok(())
        }
        fn inject(&self, _: &Packet) -> Result<()> {
            Ok(())
        }
        fn release(&self) -> Result<()> {
            Ok(())
        }
        fn place_cursor(&self, _: i32, _: i32) -> Result<()> {
            Ok(())
        }
        fn topology(&self) -> Result<Vec<Monitor>> {
            Ok(vec![Monitor {
                name: "DISPLAY1".into(),
                rect: [0, 0, 1920, 1080],
                physical: [1920, 1080],
                dpi: [96, 96],
                primary: true,
                refresh_hz: 60,
            }])
        }
        fn status(&self) -> DesktopStatus {
            DesktopStatus {
                captured_keys: 0,
                injected_keys: 0,
                injected_buttons: 0,
                injected_events: 0,
                uipi_blocked: false,
                emergency_latched: false,
            }
        }
        fn memory_bytes(&self) -> Result<u64> {
            Ok(0)
        }
        fn protect_secret(&self, b: &[u8]) -> Result<Vec<u8>> {
            Ok(b.to_vec())
        }
        fn unprotect_secret(&self, b: &[u8]) -> Result<Vec<u8>> {
            Ok(b.to_vec())
        }
        fn emergency(&self) -> Result<()> {
            Ok(())
        }
        fn test_emergency_hotkey(&self) -> Result<()> {
            Ok(())
        }
    }

    fn make_config(listen: std::net::SocketAddr, peer_addr: std::net::SocketAddr, peer_fp: String) -> Config {
        Config {
            displays: Default::default(),
            scenes: Default::default(),
            clipboard: ClipboardConfig::default(),
            listen,
            identity_dir: PathBuf::from("."),
            trusted_peers: vec![Peer {
                address: peer_addr,
                fingerprint: peer_fp,
                certificate: PathBuf::from("."),
                connect: true,
            }],
            edge: "right".into(),
            mode: CoreMode::Coop,
            takeover_target: None,
            peer_edges: Default::default(),
            edge_dwell_ms: 150,
            edge_max_speed: 100,
        }
    }

    #[test]
    fn deterministic_dial_arbitration_is_strictly_asymmetric() {
        let a = "0000000000000000000000000000000000000000000000000000000000000001";
        let b = "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff";
        assert!(!is_dial_initiator(a, b));
        assert!(is_dial_initiator(b, a));
        assert!(!is_dial_initiator(a, a));
    }

    #[tokio::test]
    async fn session_preemption_and_ten_round_reconnect_under_two_seconds() -> Result<()> {
        let (cert_a, key_a) = generate_identity()?;
        let (cert_b, key_b) = generate_identity()?;
        let fp_a = fingerprint(&cert_a);
        let fp_b = fingerprint(&cert_b);

        let ep_a = endpoint("127.0.0.1:0".parse()?, &cert_a, &key_a, &[cert_b.clone()])?;
        let ep_b = endpoint("127.0.0.1:0".parse()?, &cert_b, &key_b, &[cert_a.clone()])?;
        let addr_a = ep_a.local_addr()?;
        let addr_b = ep_b.local_addr()?;

        let (stop_a, _) = watch::channel(false);
        let (stop_b, _) = watch::channel(false);
        let app_a = App::new(
            fp_a.clone(),
            Arc::new(DummyDesktop),
            make_config(addr_a, addr_b, fp_b.clone()),
            true,
            stop_a.clone(),
        );
        let app_b = App::new(
            fp_b.clone(),
            Arc::new(DummyDesktop),
            make_config(addr_b, addr_a, fp_a.clone()),
            true,
            stop_b.clone(),
        );

        let task_a = tokio::spawn(app_a.clone().network(ep_a.clone()));
        let task_b = tokio::spawn(app_b.clone().network(ep_b.clone()));

        // Wait for initial symmetric connection (both have connect=true, zero glare).
        let wait_both_online = |timeout_ms: u64| {
            let a = app_a.clone();
            let b = app_b.clone();
            let fa = fp_a.clone();
            let fb = fp_b.clone();
            async move {
                let start = Instant::now();
                while start.elapsed() < Duration::from_millis(timeout_ms) {
                    if a.is_peer_connected(&fb) && b.is_peer_connected(&fa) {
                        return Ok(start.elapsed());
                    }
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
                bail!("peers failed to reconnect within {timeout_ms} ms")
            }
        };

        let init_elapsed = wait_both_online(3000).await?;
        assert!(init_elapsed <= Duration::from_secs(2), "initial connect took {init_elapsed:?}");

        // Hold steady for 3.2 seconds (> 2.5s heartbeat timeout) to verify keepalive.
        tokio::time::sleep(Duration::from_millis(3200)).await;
        assert!(app_a.is_peer_connected(&fp_b), "A dropped during steady keepalive");
        assert!(app_b.is_peer_connected(&fp_a), "B dropped during steady keepalive");

        // Regression test: ClipboardOffer arriving when clipboard service is unavailable must NOT drop QUIC session.
        let _ = app_a.send_control(
            &fp_b,
            Control::ClipboardOffer {
                offer: tunakvm_platform::services::ClipboardOffer {
                    generation: format!("{fp_a}-999"),
                    files: vec![],
                    formats: vec![],
                },
            },
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(app_a.is_peer_connected(&fp_b), "ClipboardOffer error dropped A session");
        assert!(app_b.is_peer_connected(&fp_a), "ClipboardOffer error dropped B session");

        // Test 1: Session preemption — open a fresh connection from A to B while old session is alive.
        let old_token_b = app_b.state.lock().unwrap().peers.get(&fp_a).unwrap().session_token;
        let fresh_conn = connect_device(&ep_a, addr_b).await?;
        let preempt_task = tokio::spawn(app_a.clone().connection(fresh_conn, true));
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut preempted = false;
        while Instant::now() < deadline {
            if let Some(p) = app_b.state.lock().unwrap().peers.get(&fp_a) {
                if p.session_token > old_token_b && p.connection.close_reason().is_none() {
                    preempted = true;
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(preempted, "new authenticated session must preempt existing slot on responder");
        // Ensure old session cleanup did not evict the new session.
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(app_b.is_peer_connected(&fp_a), "old session cleanup evicted preempting session");
        assert_eq!(app_a.state.lock().unwrap().peers.len(), 1);
        assert_eq!(app_b.state.lock().unwrap().peers.len(), 1);

        // Test 2: 10 consecutive forced disconnects, verifying <= 2s auto-recovery every round.
        for round in 1..=10 {
            // Alternate which side forcibly cuts the QUIC connection.
            if round % 2 == 1 {
                if let Ok(conn) = app_a.peer_connection(&fp_b) {
                    conn.close(9u32.into(), b"stress_cut_a");
                }
            } else if let Ok(conn) = app_b.peer_connection(&fp_a) {
                conn.close(9u32.into(), b"stress_cut_b");
            }
            // Wait briefly for disconnect propagation.
            let cut_wait = Instant::now();
            while cut_wait.elapsed() < Duration::from_millis(500) {
                if !app_a.is_peer_connected(&fp_b) || !app_b.is_peer_connected(&fp_a) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let recover_elapsed = wait_both_online(2000).await.with_context(|| {
                format!("round {round} failed to auto-reconnect within 2 seconds")
            })?;
            assert!(
                recover_elapsed <= Duration::from_secs(2),
                "round {round} recovery took {recover_elapsed:?}"
            );
            assert_eq!(app_a.state.lock().unwrap().peers.len(), 1);
            assert_eq!(app_b.state.lock().unwrap().peers.len(), 1);
        }

        // Clean shutdown.
        app_a.stopping.store(true, Ordering::SeqCst);
        app_b.stopping.store(true, Ordering::SeqCst);
        let _ = stop_a.send(true);
        let _ = stop_b.send(true);
        ep_a.close(0u32.into(), b"done");
        ep_b.close(0u32.into(), b"done");
        preempt_task.abort();
        task_a.abort();
        task_b.abort();
        Ok(())
    }
}
