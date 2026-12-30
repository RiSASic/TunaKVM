#[path = "controller.rs"]
mod controller;
use crate::config::Config;
use tunakvm_protocol::lease::Lease;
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
use tunakvm_protocol::group::{DevicePermissions, GroupRole};

fn enrollment_options(params: &Value) -> Result<(GroupRole, DevicePermissions)> {
    let role = serde_json::from_value::<Option<GroupRole>>(params["role"].clone())?
        .unwrap_or(GroupRole::Member);
    let permissions = serde_json::from_value::<Option<DevicePermissions>>(params["permissions"].clone())?
        .unwrap_or_else(|| match role {
            GroupRole::Admin => DevicePermissions::admin_default(),
            GroupRole::Member => DevicePermissions::member_default(),
            GroupRole::Restricted => DevicePermissions::restricted_default(),
        });
    Ok((role, permissions))
}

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
    InputProbe { epoch: u64, seq: u64 },
    InputAck { epoch: u64, seq: u64 },
    Focus {
        epoch: u64,
        active: bool,
        #[serde(default, skip_serializing_if="Option::is_none")]
        return_edge: Option<String>,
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
    ForceReleaseAllKeys {
        #[serde(default)]
        secure_desktop_active: bool,
        #[serde(default)]
        epoch: Option<u64>,
    },
    ReturnFocus {
        #[serde(default)]
        epoch: Option<u64>,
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
    outbound: bool,
    camera: crate::modules::camera::Camera,
    session_token: u64,
    capabilities: tunakvm_protocol::capability::Capabilities,
    connection: quinn::Connection,
    sender: mpsc::Sender<Control>,
    urgent: mpsc::Sender<Control>,
    executor: tokio::runtime::Handle,
    topology: Vec<Monitor>,
    receive_epoch: Option<u64>,
    return_edge: Option<String>,
    last_epoch: Option<u64>,
    last_seq: u64,
    connected_at: Instant,
}
impl PeerState {
    fn accepts_input(&self) -> bool {
        self.live() && self.capabilities.features.input_control_ack &&
            (self.capabilities.platform!="android" ||
             self.capabilities.roles.contains(&tunakvm_protocol::capability::Role::Host))
    }

    fn send_release(&self, frame: Control) {
        // Only receiver revocations may overtake the ordinary FIFO. In
        // particular Focus(false) must never overtake the matching Focus(true).
        let frame = match frame {
            f @ Control::ForceReleaseAllKeys { .. } => match self.urgent.try_send(f) {
                Ok(()) => return,
                Err(e) => e.into_inner(),
            },
            other => other,
        };
        // A congested input stream must never tear down video or QUIC.
        if let Err(mpsc::error::TrySendError::Full(frame)) = self.sender.try_send(frame) {
            let tx = self.sender.clone();
            self.executor.spawn(async move {
                let _ = tx.send(frame).await;
            });
        }
    }

    fn live(&self) -> bool {
        !self.sender.is_closed() && self.connection.close_reason().is_none()
    }
}

// stop_video_session synchronously calls release("focus_switch") for takeover.
tokio::task_local! { static VIDEO_OWNER: String; }

struct State {
    lease_epoch: u64,
    buttons: std::collections::BTreeSet<u8>,
    peers: HashMap<String, PeerState>,
    pending_focus: Option<(String, u64)>,
    lease: Option<Lease>,
    generation: u64,
    focus: Option<(String, u64)>,
    sent: KeyBitmap,
    last_release: String,
    last_disconnect: Option<Instant>,
    last_gap_ms: Option<u128>,
    last_release_us: Option<u128>,
    last_heartbeat_release_ms: Option<u128>,
    last_disconnect_error: String,
    secure_rejections: HashMap<String, Instant>,
}
impl State {
    fn secure_rejected(&self, peer: &str) -> bool {
        self.secure_rejections.get(peer).is_some_and(|at| at.elapsed() < Duration::from_secs(4))
    }
    fn note_secure_rejection(&mut self, peer: &str) {
        self.secure_rejections.retain(|_, at| at.elapsed() < Duration::from_secs(4));
        self.secure_rejections.insert(peer.to_owned(), Instant::now());
    }
    fn receiving_valid(&self, peer:&str, epoch:u64, generation:u64)->bool {
        self.generation==generation &&
            self.peers.get(peer).is_some_and(|p|p.receive_epoch==Some(epoch)) &&
            self.lease.as_ref().is_some_and(|l|l.granted() && Instant::now()<l.deadline)
    }
    fn owns_input(&self, peer: &str) -> bool {
        self.pending_focus.as_ref().is_some_and(|(id,_)| id==peer)
            || self.focus.as_ref().is_some_and(|(id, _)| id == peer)
            || self
                .peers
                .get(peer)
                .is_some_and(|p| p.receive_epoch.is_some())
    }
}

struct EndpointCtx {
    endpoint: quinn::Endpoint,
    cert: Vec<u8>,
    key: Vec<u8>,
}

pub struct App {
    pub(crate) sharing: crate::modules::sharing::Sharing,
    pub(crate) server: crate::server_client::Server,
    pub video: crate::modules::video::VideoState,
    pub scene: crate::modules::scene::SceneState,
    entries: crate::modules::entry::Entries,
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
    endpoints: Mutex<crate::endpoints::EndpointManager>,
    active_dialers: Mutex<std::collections::HashSet<String>>,
    pub node_id: String,
    pub platform: Arc<dyn Desktop>,
    pub config: Config,
    state: Mutex<State>,
    auto_edge_switch: AtomicBool,
    pub stopping: AtomicBool,
    pub test_rpc: bool,
    epoch: AtomicU64,
    session_change: Mutex<HashMap<String, Arc<Mutex<()>>>>,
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
            sharing: crate::modules::sharing::Sharing::load(&c.identity_dir),
            key_mapping: Default::default(),
            clipboard: Default::default(),
            audio: Default::default(),
            usb: Default::default(),
            scene: Default::default(),
            video: Default::default(),
            pending: Default::default(),
            group: Mutex::new(group_mgr),
            server: crate::server_client::Server::load(&c,p.as_ref()),
            endpoint_ctx: Mutex::new(None),
            endpoints: Default::default(),
            active_dialers: Mutex::new(std::collections::HashSet::new()),
            node_id: id,
            platform: p,
            entries: crate::modules::entry::Entries::load(&c.identity_dir),
            peer_edges: Mutex::new(c.peer_edges.clone()),
            topology_transaction: tokio::sync::Mutex::new(()),
            config: c,
            state: Mutex::new(State {
                lease_epoch: 0,
                buttons: Default::default(),
                peers: HashMap::new(),
                pending_focus: None, lease: None, generation: 0,
                focus: None,
                sent: KeyBitmap::default(),
                last_release: "startup".into(),
                last_disconnect: None,
                last_gap_ms: None,
                last_release_us: None,
                last_heartbeat_release_ms: None,
                last_disconnect_error: String::new(),
                secure_rejections: HashMap::new(),
            }),
            auto_edge_switch: AtomicBool::new(true),
            stopping: AtomicBool::new(false),
            test_rpc,
            epoch: AtomicU64::new(1),
            session_change: Default::default(),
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
            .is_some_and(|p| p.live())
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

    fn server_device_name(&self, id: &str) -> Option<String> {
        self.server.routes.lock().unwrap().get(id)?.device_name.clone()
    }

    pub fn is_trusted_peer(&self, peer_fp: &str) -> bool {
        let peer_fp = peer_fp.to_ascii_lowercase();
        let peer_fp = peer_fp.as_str();
        let g = self.group.lock().unwrap();
        if let Some(roster) = g.roster() {
            if roster.revoked_device_ids.iter().any(|r| r.eq_ignore_ascii_case(peer_fp)) {
                return false;
            }
            if let Some(member) = roster.members.iter().find(|m| m.device_id.eq_ignore_ascii_case(peer_fp)) {
                return !member.revoked;
            }
        }
        self.config.trusted_peers.iter().any(|p| p.fingerprint.eq_ignore_ascii_case(peer_fp))
            || self.server.routes.lock().unwrap().contains_key(peer_fp)
    }

    pub(crate) fn close_untrusted<'a>(&self, ids: impl Iterator<Item=&'a String>) {
        for id in ids {
            if !self.is_trusted_peer(id) {
                if let Some(p) = self.state.lock().unwrap().peers.get(id) {
                    p.connection.close(3u32.into(), b"group membership removed");
                }
            }
        }
    }

    // Read on every attempt. A roster refresh must not leave a captured, stale address.
    async fn dial_addresses(&self, id: &str) -> Vec<std::net::SocketAddr> {
        let mut addresses = Vec::new();
        let mut add = |addr: std::net::SocketAddr| {
            if addr.port() != 0 && !addr.ip().is_unspecified() && !addr.ip().is_multicast()
                && !addresses.contains(&addr)
            {
                addresses.push(addr);
            }
        };
        for peer in &self.config.trusted_peers {
            if peer.connect && peer.fingerprint == id {
                add(peer.address);
            }
        }
        if let Some(route) = self.server.routes.lock().unwrap().get(id) {
            for &addr in &route.addresses { add(addr); }
        }
        let names = {
            let group = self.group.lock().unwrap();
            let mut names = Vec::new();
            if let Some(member) = group.roster().and_then(|r| r.members.iter().find(|m| m.device_id == id && !m.revoked)) {
                for ep in &member.endpoints {
                    if let Ok(addr) = ep.parse() {
                        add(addr);
                    } else if names.len() < 4 && ep.len() <= 259 {
                        names.push(ep.clone());
                    }
                }
            }
            names
        };
        // Never hold roster or transport locks across a system resolver call.
        for name in names {
            let Some((host, port)) = name.rsplit_once(':') else { continue };
            let Ok(port) = port.parse::<u16>() else { continue };
            if port == 0 || host.is_empty() || !host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'.'|b'-')) {
                continue;
            }
            if let Ok(Ok(found)) = tokio::time::timeout(
                Duration::from_millis(250), tokio::net::lookup_host((host,port)),
            ).await {
                for addr in found.take(8) {
                    add(addr);
                }
            }
        }
        if !self.is_trusted_peer(id) {
            return Vec::new();
        }
        self.endpoints.lock().unwrap().merge(id, &mut addresses, Instant::now());
        addresses
    }

    fn remember_discovery(&self, devices: &[Value]) {
        self.endpoints.lock().unwrap().observe(devices, |id| self.is_trusted_peer(id), Instant::now());
    }

    fn refresh_routes(self: &Arc<Self>) {
        if !self.endpoints.lock().unwrap().refresh_due(Instant::now()) {
            return;
        }
        let app = self.clone();
        tokio::spawn(async move {
            if let Ok(report) = tunakvm_protocol::discovery::discover_with_report(
                Vec::new(), Vec::new(), None, 650
            ).await {
                app.remember_discovery(&report.devices);
            }
        });
    }

    /// Hot-reloads the running QUIC endpoint's trusted certificate set (static trusted_peers +
    /// active device group members), disconnects revoked members, and spawns dialers for new
    /// group peers without restarting the daemon.
    pub fn refresh_group_peers(self: &Arc<Self>) -> Result<()> {
        let mut all_certs: Vec<Vec<u8>> = Vec::new();
        for p in &self.config.trusted_peers {
            if self.is_trusted_peer(&p.fingerprint) {
                all_certs.push(std::fs::read(&p.certificate)?);
            }
        }
        let (group_certs, mut group_peers, revoked_ids) = {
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
        let routes = self.server.routes.lock().unwrap().clone();
        for (fingerprint, route) in routes {
            if !self.is_trusted_peer(&fingerprint) { continue; }
            all_certs.push(route.cert);
            if let Some(&address) = route.addresses.first() {
                group_peers.push(crate::config::Peer {
                    fingerprint, address, certificate: Default::default(), connect: true,
                });
            }
        }

        // Close any active connections belonging to revoked group members.
        if !revoked_ids.is_empty() {
            // Leave the slot to connection() so its token-checked cleanup releases input and displays.
            let st = self.state.lock().unwrap();
            for rev in &revoked_ids {
                if let Some(ps) = st.peers.get(rev) {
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
        let e = endpoint;
        tokio::spawn(async move {
            const INITIATOR_INTERVAL: Duration = Duration::from_millis(1500);
            use crate::endpoints::MAX_RETRY_DELAY;
            const RESPONDER_PROBE_INITIAL: Duration = Duration::from_millis(800);

            let is_initiator = is_dial_initiator(&a.node_id, &peer.fingerprint);
            let mut route = 0usize;
            let mut offline_since: Option<Instant> = None;
            let mut responder_backoff = RESPONDER_PROBE_INITIAL;
            let mut stop = a.shutdown.subscribe();

            // Never-exiting reconnect loop: only terminates on explicit daemon shutdown.
            loop {
                if a.stopping.load(Ordering::Relaxed) || *stop.borrow() || !a.is_trusted_peer(&peer.fingerprint) {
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

                // Stagger simultaneous online notifications so peers do not replace each other’s session.
                let server_online = a.server.routes.lock().unwrap().get(&peer.fingerprint)
                    .is_some_and(|r| r.online && !r.addresses.is_empty());
                // A blocked inbound UDP path should not cost the full offline retry cap.
                // A wakeup recomputes the remaining grace rather than opening parallel dials.
                let grace = Duration::from_millis(if server_online { 500 } else { 750 });
                if !is_initiator && since.elapsed() < grace {
                    tokio::select! {
                        _ = stop.changed() => break,
                        _ = a.reconnect_notify.notified() => {},
                        _ = tokio::time::sleep(grace.saturating_sub(since.elapsed())) => {}
                    }
                    continue;
                }

                // Double-check before dialing in case an inbound connection arrived.
                if a.is_peer_connected(&peer.fingerprint) {
                    offline_since = None;
                    continue;
                }

                let addresses = a.dial_addresses(&peer.fingerprint).await;
                if addresses.is_empty() {
                    tokio::select! {
                        _ = stop.changed() => break,
                        _ = a.reconnect_notify.notified() => {},
                        _ = tokio::time::sleep(MAX_RETRY_DELAY) => {},
                    }
                    continue;
                }
                let address = crate::endpoints::next_address(&addresses, &mut route);
                let mut established_at=None;
                let attempt_started = Instant::now();
                let result = async {
                    // Quinn clones retain their default client config across trust reloads.
                    let e = a.endpoint_ctx.lock().unwrap().as_ref()
                        .map(|ctx| ctx.endpoint.clone()).unwrap_or_else(|| e.clone());
                    let c = crate::endpoints::dial_pinned(&e, address, &peer.fingerprint).await?;
                    route = 0;
                    established_at=Some(Instant::now());
                    a.clone().connection(c, true).await
                }
                .await;

                if let Err(err) = result {
                    if route >= addresses.len() && !a.test_rpc && !a.is_peer_connected(&peer.fingerprint) {
                        a.refresh_routes();
                    }
                    tracing::warn!(
                        event = "connect_retry",
                        peer = %peer.fingerprint,
                        initiator = is_initiator,
                        error = %err
                    );
                }

                if a.stopping.load(Ordering::Relaxed) || *stop.borrow() || !a.is_trusted_peer(&peer.fingerprint) {
                    break;
                }

                // If a session died immediately (<1s), enforce full backoff without 0ms wake-burst
                // to prevent rapid reconnect flapping in the UI.
                if let Some(at)=established_at {
                    offline_since=None;
                    responder_backoff=RESPONDER_PROBE_INITIAL;
                    if at.elapsed()>=Duration::from_secs(1) {
                        continue;
                    }
                }
                let short_lived = attempt_started.elapsed() < Duration::from_secs(1);
                let sleep_dur = if is_initiator {
                    INITIATOR_INTERVAL
                } else {
                    let d = responder_backoff;
                    responder_backoff = (responder_backoff * 2).min(MAX_RETRY_DELAY);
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
                .filter(|(_, p)| p.live())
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
        let ready = self.video.service.get().and_then(|service| {
            service.readiness().map_err(|error| {
                tracing::warn!(event="video_probe_unavailable", %error);
            }).ok()
        });
        Ok(Capabilities {
            platform: std::env::consts::OS.into(),
            roles: if ready.is_some() {
                vec![Role::Host, Role::DisplaySink, Role::InputSource]
            } else {
                vec![Role::InputSource]
            },
            features: Features {
                input_control_ack: true,audio_epoch:true,audio_opus:self.audio.factory.get().is_some(),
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
            codecs: if ready.is_some() {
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
    pub fn audio_targets(&self, focus_only: bool) -> Vec<(quinn::Connection,bool)> {
        let s = self.state.lock().unwrap();
        s.peers
            .iter()
            .filter(|(id,p)| p.live() && p.capabilities.features.audio_epoch && self.server_allows(id, "allow_audio"))
            .filter(|(id, _)| {
                !focus_only
                    || s.focus.as_ref().is_some_and(|(f, _)| f == *id)
                    || s.peers.get(*id).is_some_and(|p| p.receive_epoch.is_some())
            })
            .map(|(_, p)| (p.connection.clone(),p.capabilities.features.audio_opus))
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
    pub(crate) fn receive_camera(&self, peer:&str, connection:usize, seq:u64, bytes:Vec<u8>) -> Result<()> {
        anyhow::ensure!(self.server_allows(peer,"allow_video"),"camera denied");
        let mut state=self.state.lock().unwrap();
        let p=state.peers.get_mut(peer).context("unknown camera peer")?;
        anyhow::ensure!(p.live() && p.connection.stable_id()==connection,"camera connection changed");
        p.camera.push(seq,bytes)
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
        for (id,p) in &s.peers {
            if matches!(frame, Control::ClipboardOffer { .. }) && !self.server_allows(id, "allow_file") {
                continue;
            }
            if p.sender.try_send(frame.clone()).is_err() {
                if matches!(frame, Control::ClipboardOffer { .. }) {
                    tracing::warn!(event="clipboard_offer_queue_full");continue;
                }
                p.connection.close(1u32.into(), b"control queue full");
            }
        }
    }
    fn return_edge(&self, peer: &str, inferred: Option<&str>) -> String {
        let role = self.sharing.controller();
        if role.owner == peer {
            return inferred.unwrap_or(&role.edge).to_owned();
        }
        self.peer_edges.lock().unwrap().get(peer).cloned()
            .unwrap_or_else(|| inferred.unwrap_or(&self.config.edge).to_owned())
    }
    // Serialize capture changes with lease ownership, including disconnect cleanup.
    fn release_locked(&self, s: &mut State, reason: &str, notify_receiver: bool) -> Result<()> {
        // Invalidate native interception before attempting any peer notification.
        let started=Instant::now();
        let forwarding = self.platform.set_forwarding(false);
        if let Some(lease)=s.lease.take() {
            let age_ms=started.saturating_duration_since(lease.deadline-tunakvm_protocol::lease::TTL).as_millis() as u64;
            tracing::info!(event="input_release", reason, epoch=s.lease_epoch,age_ms,granted=lease.granted(),unclip_us=started.elapsed().as_micros() as u64);
        }
        if let Some((id, epoch)) = s.focus.take().or_else(|| s.pending_focus.take()) {
            if let Some(p) = s.peers.get(&id) {
                let keys = s.sent.pressed().into_iter().map(|k| Packet::Key {
                    vk: k.vk,
                    scan: k.scan,
                    extended: k.extended,
                    down: false,
                });
                let buttons = s.buttons.iter().map(|&button| Packet::Button {
                    button,
                    down: false,
                });
                for packet in keys.chain(buttons) {
                    if p.sender.try_send(Control::Key { epoch, packet }).is_err() {
                        break;
                    }
                }
                p.send_release(Control::Focus {
                    epoch,
                    active: false,
                    return_edge: None,
                });
            }
        }
        let mut restore_edges = false;
        for p in s.peers.values_mut() {
            if let Some(epoch) = p.receive_epoch.take() {
                restore_edges = true;
                p.return_edge = None;
                if notify_receiver {
                    p.send_release(Control::ForceReleaseAllKeys { epoch: Some(epoch), secure_desktop_active: self.platform.secure_desktop_active() });
                }
            }
        }
        s.lease_epoch += 1;
        s.sent = KeyBitmap::default();
        s.buttons.clear();
        s.last_release = reason.into();
        self.focus_notify.notify_one();
        let released = forwarding.and(self.platform.release());
        if restore_edges && !self.takeover_active() {
            self.restore_desktop_edges()?;
        }
        released
    }

    pub fn restore_desktop_edges(&self) -> Result<()> {
        let role = self.sharing.controller();
        if role.follows(&self.node_id) {
            return self.platform.set_edges(vec![role.edge]);
        }
        let peers = self.peer_edges.lock().unwrap();
        let mut edges: Vec<_> = peers.values().cloned().collect();
        // Unassigned PCs still use the configured default even with a mapped tablet.
        if !edges.contains(&self.config.edge) {
            edges.push(self.config.edge.clone());
        }
        self.platform.set_edges(edges)
    }

    pub(crate) fn restore_after_takeover(&self) -> Result<()> {
        let s = self.state.lock().unwrap();
        if !self.takeover_active() && !s.peers.values().any(|p| p.receive_epoch.is_some()) {
            self.restore_desktop_edges()?;
        }
        Ok(())
    }

    pub fn release(&self, reason: &str) -> Result<()> {
        // The motion worker repeats cleanup after send_packet has already revoked
        // the failed lease. A different controller may have acquired it since.
        if reason == "motion_error" {
            return Ok(());
        }
        if reason == "video_safety" && !self.platform.status().emergency_latched {
            let failed: Vec<_> = self
                .video
                .active
                .lock()
                .unwrap()
                .values()
                .filter(|a| a.service.status()["running"] == false)
                .map(|a| (a.peer.clone(), a.session))
                .collect();
            for (peer, session) in failed {
                VIDEO_OWNER.sync_scope(peer, || self.stop_video_session(session))?;
            }
            return Ok(());
        }
        let result = {
            let mut s = self.state.lock().unwrap();
            if reason == "focus_switch"
                && VIDEO_OWNER
                    .try_with(|id| !s.owns_input(id))
                    .unwrap_or(false)
            {
                return Ok(());
            }
            self.release_locked(&mut s, reason, true)
        };
        if matches!(
            reason,
            "emergency"
                | "video_safety"
                | "emergency_latch"
                | "test_emergency"
                | "session_changed"
                | "mode_coop"
                | "shutdown"
        ) {
            result.and(self.stop_takeover())
        } else {
            result
        }
    }

    pub fn switch(&self, target: &str) -> Result<()> {
        self.switch_at(target, None)
    }
    fn switch_at(&self, target: &str, crossing: Option<(&str, f64)>) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        if target != "local" {
            anyhow::ensure!(!s.secure_rejected(target), "对端正在使用 Windows 安全桌面，请在对端解锁后重试");
            anyhow::ensure!(self.platform.sharing_ready(), "local input unavailable");
        }
        self.release_locked(&mut s, "focus_switch", true)?;
        if target == "local" {
            return Ok(());
        }
        anyhow::ensure!(self.sharing.allows(target, "allow_input"), "input disabled locally");
        if self.platform.status().emergency_latched {
            bail!("emergency latch active");
        }
        let epoch = s.lease_epoch;
        let p = s
            .peers
            .get(target)
            .filter(|p| p.live())
            .context("target is not connected")?;
        if !p.accepts_input() {
            tracing::warn!(event="input_refused",target,reason="missing input_control_ack or input sink role");
            bail!("target lacks input_control_ack or input sink role; exclusive control refused");
        }
        let selected = self.entries.selected(target);
        let placement = if crossing.is_some() || selected.is_some() {
            crate::modules::entry::resolve(&p.topology, selected.as_deref())?.map(|rect| {
                let side = self.peer_edge(target);
                let (edge, fraction) = crossing.unwrap_or((&side, 0.5));
                crate::modules::mode::edge_point(rect, edge, fraction, true)
            })
        } else { None };
        let mut lease = Lease::new(Instant::now());
        let seq = lease.probe(Instant::now()).context("input lease expired")?;
        p.sender
            .try_send(Control::Focus {
                epoch,
                active: true,
                return_edge: Some(crate::modules::mode::opposite(&self.peer_edge(target)).into()),
            })
            .context("focus queue full")?;
        let queued = p.sender.try_send(Control::InputProbe { epoch, seq }).and_then(|_| {
            match placement {
                Some((x,y)) => p.sender.try_send(Control::Place { epoch, x, y }),
                None => Ok(()),
            }
        });
        self.platform.prepare_capture();
        s.pending_focus = Some((target.into(), epoch));
        s.generation = self.platform.input_generation();
        s.lease = Some(lease);
        if queued.is_err() {
            self.release_locked(&mut s, "probe_queue_full", true)?;
            bail!("input probe queue full");
        }
        tracing::info!(event="focus_pending",target,epoch);
        Ok(())
    }

    fn update_routes(&self, s: &State) {
        self.platform.input_routes(s.peers.iter().any(|(id,p)| p.accepts_input() && self.sharing.allows(id,"allow_input")));
    }

    fn lease_tick(&self, peer: &str, token: u64) {
        let mut s = self.state.lock().unwrap();
        if !s.owns_input(peer) || !s.peers.get(peer).is_some_and(|p| p.session_token==token) {
            return;
        }
        let now = Instant::now();
        let reason = if s.lease.as_ref().is_none_or(|l| now>=l.deadline) {
            "input_lease_timeout"
        } else if self.platform.secure_desktop_active() {
            "secure_desktop_active"
        } else if s.generation != self.platform.input_generation() {
            "native_revoked"
        } else if !self.server_allows(peer,"allow_input") || !self.platform.input_ready() {
            "input_unavailable"
        } else {
            if let Some((_,epoch))=s.focus.as_ref().or(s.pending_focus.as_ref()).cloned() {
                if let Some(seq)=s.lease.as_mut().and_then(|l| l.probe(now)) {
                    let _=s.peers[peer].sender.try_send(Control::InputProbe { epoch, seq });
                }
            }
            return;
        };
        let _ = self.release_locked(&mut s, reason, true);
        drop(s);
        self.stop_input_overlay(peer);
    }

    fn stop_input_overlay(&self, peer: &str) {
        let sessions: Vec<_> = self.video.active.lock().unwrap().values()
            .filter(|a| a.peer==peer && a.spec.presentation=="takeover")
            .map(|a| a.session).collect();
        for id in sessions {
            let _=VIDEO_OWNER.sync_scope(peer.to_owned(), || self.stop_video_session(id));
        }
    }

    fn assigned_input_bounds(&self, peer: &str) -> Result<Option<[i32; 4]>> {
        let active = self
            .video
            .active
            .lock()
            .unwrap()
            .values()
            .find(|a| a.source && a.peer == peer)
            .cloned();
        let Some(active)=active else{return Ok(None)};
        let Some(id) = active.spec.display_id else{return Ok(None)};
        active.service.display_bounds(&id).ok().or_else(|| {
            self.platform
                .topology()
                .ok()?
                .into_iter()
                .find(|m| m.name == id)
                .map(|m| m.rect)
        }).map(Some).context("assigned input display unavailable")
    }
    fn inject_peer_packet(&self, peer: &str, packet: &Packet) -> Result<()> {
        if let Some(bounds) = self.assigned_input_bounds(peer)? {
            self.platform.inject_in_display(packet, bounds)
        } else {
            self.platform.inject(packet)
        }
    }
    pub fn remote_active(&self) -> bool {
        self.state.lock().unwrap().focus.is_some()
    }
    pub fn send_captured(&self, generation:u64, packet:Packet)->Result<()> {
        self.send_for_generation(Some(generation),packet)
    }
    pub fn send_packet(&self, packet: Packet) -> Result<()> {
        self.send_for_generation(None,packet)
    }
    fn send_for_generation(&self, generation:Option<u64>, packet:Packet)->Result<()> {
        let mut s = self.state.lock().unwrap();
        if generation.is_some_and(|g|g!=s.generation || g!=self.platform.input_generation() || s.focus.is_none()) {return Ok(())}
        let result = self.forward_packet(&mut s, packet);
        if result.is_err() && s.focus.is_some() {
            let owner=s.focus.as_ref().unwrap().0.clone();
            let _ = self.release_locked(&mut s, "input_error", true);
            drop(s);
            self.stop_input_overlay(&owner);
        }
        result
    }

    fn forward_packet(&self, s: &mut State, mut packet: Packet) -> Result<()> {
        let (id, epoch) = s.focus.clone().context("focus is local")?;
        let p = s
            .peers
            .get(&id)
            .filter(|p| p.live())
            .context("peer disconnected")?;
        if *self.key_mapping.lock().unwrap() == tunakvm_protocol::input::KeyMapping::Raw
            && ((std::env::consts::OS == "macos") != (p.capabilities.platform == "macos"))
        {
            if let Packet::Key {
                vk, scan, extended, ..
            } = &mut packet
            {
                let before = *vk;
                *vk = match *vk {
                    0x11 | 0xa2 => 0x5b,
                    0xa3 => 0x5c,
                    0x5b => 0xa2,
                    0x5c => 0xa3,
                    v => v,
                };
                if before != *vk { *scan = 0; *extended = matches!(*vk, 0x5b | 0x5c | 0xa3); }
            }
        }
        match packet {
            // Android's entity receiver accepts all packet kinds in the ordered control
            // envelope. Keep focus, press, drag and release on one stream for that sink.
            Packet::Motion { .. } | Packet::Wheel { .. }
                if p.capabilities.platform != "android" =>
            {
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
                } else if let Packet::Button { button, down } = packet {
                    if down {
                        s.buttons.insert(button);
                    } else {
                        s.buttons.remove(&button);
                    }
                }
            }
        }
        Ok(())
    }
    pub fn status(&self) -> Result<Value> {
        let s = self.state.lock().unwrap();
        let mut live_ids: Vec<_> = s
            .peers
            .iter()
            .filter(|(_, p)| p.live())
            .map(|(id, p)| (id, p))
            .collect();
        live_ids.sort_by(|a, b| a.0.cmp(b.0));
        let peers = live_ids.into_iter().map(|(id,p)| json!({
            "id":id, "platform":p.capabilities.platform, "device_name":self.server_device_name(id), "connected":true, "quic_connected":true,
            "input_focused":s.owns_input(id) && s.pending_focus.is_none(),
            "input_control_ack":p.capabilities.features.input_control_ack,"input_sink":p.accepts_input() && !s.secure_rejected(id),
            "video_active":self.video.active.lock().unwrap().values().any(|a| &a.peer == id),
            "address":p.connection.remote_address(),"rtt_ms":p.connection.rtt().as_secs_f64()*1000.,"connected_ms":p.connected_at.elapsed().as_millis()})).collect::<Vec<_>>();
        let mut value = json!({"node_id":self.node_id,"listen":self.config.listen,"listening":!self.stopping.load(Ordering::SeqCst),"controlled_by":s.peers.iter().find(|(_,p)|p.live() && p.receive_epoch.is_some()).map(|(id,_)|id),"online":!peers.is_empty(),"peers":peers,"focus":s.focus.as_ref().map(|x|x.0.as_str()).unwrap_or("local"),"sent_keys":s.sent.count(),"last_release":s.last_release,"last_disconnect_error":s.last_disconnect_error,"disconnect_release_us":s.last_release_us,"last_heartbeat_release_ms":s.last_heartbeat_release_ms,"last_reconnect_gap_ms":s.last_gap_ms,"input":self.platform.status(),"working_set_bytes":self.platform.memory_bytes()?,"test_rpc":self.test_rpc});
        value["secure_desktop_peers"] = json!(s.secure_rejections.keys()
            .filter(|id| s.secure_rejected(id)).collect::<Vec<_>>());
        value["controller"] = json!(self.sharing.controller());
        value["pending_focus"] = json!(s.pending_focus.as_ref().map(|(id,_)|id));
        drop(s);
        value["auto_edge_switch"] = json!(self.auto_edge_switch.load(Ordering::Relaxed));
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
            json!({"local":{"node_id":self.node_id,"monitors":self.platform.topology()?},"peers":s.peers.iter().map(|(id,p)|json!({"node_id":id,"monitors":p.topology,"edge":self.peer_edge(id),"entry_monitor":self.entries.selected(id)})).collect::<Vec<_>>()}),
        )
    }
    // A tablet in receiver mode can share the default side with a mapped PC.
    // Honor explicit layout first, then prefer a desktop for ambiguous defaults.
    fn input_target(&self, s: &State, side: Option<&str>) -> Option<String> {
        let role = self.sharing.controller();
        if role.follows(&self.node_id) {
            return s.peers.get(&role.owner)
                .filter(|p| p.accepts_input() && !s.secure_rejected(&role.owner)
                    && self.sharing.allows(&role.owner, "allow_input")
                    && side.is_none_or(|edge| edge == role.edge))
                .map(|_| role.owner);
        }
        let edges = self.peer_edges.lock().unwrap();
        s.peers.iter()
            .filter(|(id, p)| p.accepts_input() && !s.secure_rejected(id)
                && self.sharing.allows(id, "allow_input")
                && side.is_none_or(|edge| edges.get(*id).unwrap_or(&self.config.edge) == edge))
            .min_by_key(|(id, p)| (!edges.contains_key(*id), p.capabilities.platform == "android", *id))
            .map(|(id, _)| id.clone())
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
                    DesktopEvent::LocalMouseMotion(generation) => {
                        let mut s = self.state.lock().unwrap();
                        if generation == self.platform.input_generation() && generation == s.generation
                            && !self.takeover_active()
                            && s.peers.values().any(|p| p.receive_epoch.is_some()
                                && p.capabilities.platform == "android")
                        {
                            self.release_locked(&mut s, "local_mouse", true)?;
                        }
                        Ok(())
                    }
                    DesktopEvent::Emergency => self.release("emergency"),
                    DesktopEvent::SessionLocked => self.release("session_changed"),
                    DesktopEvent::NativeToggle(g) if g!=self.platform.input_generation() => Ok(()),
                    DesktopEvent::Toggle | DesktopEvent::NativeToggle(_) if self.takeover_active() => Ok(()),
                    DesktopEvent::Edge { .. } | DesktopEvent::NativeEdge { .. } if self.takeover_active() => Ok(()),
                    DesktopEvent::Toggle | DesktopEvent::NativeToggle(_) => {
                        let target = {
                            let s = self.state.lock().unwrap();
                            if s.focus.is_some() || s.pending_focus.is_some() {
                                "local".into()
                            } else {
                                self.input_target(&s, None).unwrap_or_else(|| "local".into())
                            }
                        };
                        self.switch(&target)
                    }
                    DesktopEvent::Input(p) => self.send_packet(p),
                    DesktopEvent::Captured { generation,packet } => self.send_captured(generation,packet),
                    DesktopEvent::Edge { ref side, fraction } | DesktopEvent::NativeEdge { ref side, fraction, .. } => {
                        let side=side.clone();
                        let mut state = self.state.lock().unwrap();
                        let incoming = state
                            .peers
                            .iter()
                            .find_map(|(id, p)| p.receive_epoch.map(|epoch| (id.clone(), epoch)));
                        if let DesktopEvent::NativeEdge{generation,returning,..}=e {
                            if generation!=self.platform.input_generation() || returning!=incoming.is_some() ||
                                state.focus.is_some() || state.pending_focus.is_some(){return Ok(())}
                        }
                        if incoming.is_none() && !self.auto_edge_switch.load(Ordering::Relaxed){return Ok(())}
                        if let Some((from_id, epoch)) = incoming {
                            // 仅当触碰的边缘与该控制源所在方位匹配时才返回焦点，
                            // 避免鼠标在被控机其他屏幕边缘误弹回或卡在边界。
                            let expected_return_edge = self.return_edge(&from_id, state.peers[&from_id].return_edge.as_deref());
                            if side == expected_return_edge {
                                if let Some(p) = state.peers.get(&from_id) {
                                    p.send_release(Control::ReturnFocus {
                                        epoch: Some(epoch),
                                        fraction,
                                    });
                                }
                                self.release_locked(&mut state, "edge_return", false)
                            } else {
                                Ok(())
                            }
                        } else {
                            let target = self.input_target(&state, Some(&side));
                            drop(state);
                            if let Some(t) = target {
                                self.switch_at(&t, Some((&side, fraction)))
                            } else {
                                Ok(())
                            }
                        }
                    }
                }
            })();
            if let Err(e) = result {
                tracing::warn!(event="input_event_error",error=%e);
            }
        }
    }
    pub async fn network(self: Arc<Self>, endpoint: quinn::Endpoint) {
        while !self.platform.sharing_ready() {
            if self.stopping.load(Ordering::Acquire) { return; }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        tokio::spawn(self.clone().server_loop());
        for peer in self
            .config
            .trusted_peers
            .iter()
            .filter(|p| p.connect)
            .cloned()
        {
            self.spawn_peer_dialer(endpoint.clone(), peer);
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
        if !self.platform.sharing_ready() {
            connection.close(3u32.into(), b"desktop permission required");
            bail!("desktop permission required");
        }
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
                topology: self.platform.topology().unwrap_or_else(|error| {
                    tracing::warn!(event="topology_unavailable", %error);
                    Vec::new()
                }),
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
        if !self.is_trusted_peer(&peer) {
            connection.close(2u32.into(), b"membership revoked during hello");
            bail!("membership revoked during hello");
        }

        let (tx, mut rx) = mpsc::channel(256);
        let (urgent, mut revokes) = mpsc::channel(8);
        // Serialize replacement and teardown only for this authenticated peer.
        let change = self
            .session_change
            .lock()
            .unwrap()
            .entry(peer.clone())
            .or_default()
            .clone();
        let token;
        let preempted_old = {
            let _change = change.lock().unwrap();
            token = self.session_counter.fetch_add(1, Ordering::SeqCst);
            let mut s = self.state.lock().unwrap();
            // Crossed handshakes can complete in opposite orders. Both sides retain
            // the connection opened by the elected initiator. A genuine same-direction
            // replacement or a restart after the handshake window still preempts.
            if s.peers.get(&peer).is_some_and(|old| {
                old.live() && old.outbound != outbound
                    && old.connected_at.elapsed() < Duration::from_secs(1)
                    && outbound != is_dial_initiator(&self.node_id,&peer)
            }) {
                connection.close(3u32.into(), b"duplicate crossed handshake");
                tracing::info!(event="session_duplicate_skipped",token);
                return Ok(());
            }
            if s.owns_input(&peer) {
                let _ = self.release_locked(&mut s, "session_replaced", true);
            }
            let old = s.peers.remove(&peer);
            drop(s);
            if old.is_some() {
                self.pending
                    .lock()
                    .unwrap()
                    .retain(|_, (id, _)| id != &peer);
                let _ = VIDEO_OWNER.sync_scope(peer.clone(), || self.reclaim_video_peer(&peer));
            }
            self.video.cancelled.lock().unwrap().remove(&peer);
            let mut s = self.state.lock().unwrap();
            if let Some(at) = s.last_disconnect {
                s.last_gap_ms = Some(at.elapsed().as_millis());
            }
            s.secure_rejections.remove(&peer);
            s.peers.insert(
                peer.clone(),
                PeerState {
                    outbound,
                    camera: Default::default(),
                    session_token: token,
                    capabilities,
                    connection: connection.clone(),
                    sender: tx,
                    urgent,
                    executor: tokio::runtime::Handle::current(),
                    topology,
                    receive_epoch: None,
                    return_edge: None,
                    last_epoch: None,
                    last_seq: 0,
                    connected_at: Instant::now(),
                },
            );
            self.update_routes(&s);
            self.audio.reset(&peer);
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
        self.refresh_controller(&peer);
        // A connection is not a clipboard change. Never replay stale local data.
        let usb_app = self.clone();
        tokio::spawn(async move {
            usb_app.usb_reconcile().await;
        });
        tracing::info!(event = "connected", peer = %peer, token, outbound);
        let read_app = self.clone();
        let read_peer = peer.clone();
        let last_heartbeat = Arc::new(Mutex::new(Instant::now()));
        let heartbeat_observed = last_heartbeat.clone();
        // A native clipboard may immediately call the synchronous ReadAt adapter.
        // Keep it off the QUIC reader and coalesce pending offers to the newest snapshot.
        let (offers, mut pending_offer) = watch::channel(None);
        let clipboard_app = self.clone();
        let clipboard_peer = peer.clone();
        let clipboard_loop = async move {
            while pending_offer.changed().await.is_ok() {
                let Some((revision,offer)) = pending_offer.borrow_and_update().clone() else { continue };
                let app = clipboard_app.clone();
                let id = clipboard_peer.clone();
                let task = tokio::task::spawn_blocking(move || {
                    if !app.state.lock().unwrap().peers.get(&id)
                        .is_some_and(|session| session.session_token == token) {
                        return Ok(());
                    }
                    app.receive_clipboard(&id, offer,revision)
                });
                match task.await {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => tracing::warn!(event="clipboard_receive_ignored", peer=%clipboard_peer, %error),
                    Err(error) => tracing::warn!(event="clipboard_worker_failed", peer=%clipboard_peer, %error),
                }
            }
            std::future::pending::<()>().await;
        };
        let read_loop = async move {
            const HEARTBEAT_TIMEOUT: Duration = Duration::from_millis(5000);
            let mut deadline = tokio::time::Instant::now() + HEARTBEAT_TIMEOUT;
            loop {
                let frame: Control = tokio::time::timeout_at(deadline, read_frame(&mut reader))
                    .await
                    .context("heartbeat timeout")??;
                if !read_app.state.lock().unwrap().peers.get(&read_peer)
                    .is_some_and(|session| session.session_token == token) {
                    break Ok::<(), anyhow::Error>(());
                }
                if matches!(frame, Control::Heartbeat { .. }) {
                    *heartbeat_observed.lock().unwrap() = Instant::now();
                    deadline = tokio::time::Instant::now() + HEARTBEAT_TIMEOUT;
                }
                if let Control::ClipboardOffer { offer } = frame {
                    if read_app.config.clipboard.enabled && read_app.server_allows(&read_peer,"allow_file") {
                        let revision=read_app.clipboard.revision.fetch_add(1,Ordering::AcqRel)+1;
                        offers.send_replace(Some((revision,offer)));
                    }
                    continue;
                }
                read_app.received(&read_peer, token, frame)?;
            }
        };
        let desktop = self.platform.clone();
        let transport = connection.clone();
        let write_loop = async move {
            let mut beat = tokio::time::interval(Duration::from_millis(500));
            let mut seq = 0;
            loop {
                tokio::select! {
                    biased;
                    Some(frame) = revokes.recv() => write_frame(&mut writer,&frame).await?,
                    _ = beat.tick() => {
                        if !desktop.sharing_ready() {
                            if desktop.secure_desktop_active() {
                                transport.close(3u32.into(), b"secure desktop");
                            }
                            bail!("desktop permission lost");
                        }
                        seq += 1;
                        write_frame(&mut writer, &Control::Heartbeat { seq }).await?;
                    },
                    c = rx.recv() => {
                        let frame = c.context("control writer closed")?;
                        if let Control::TestHeartbeatPause { milliseconds } = frame {
                            tokio::time::sleep(Duration::from_millis(milliseconds.min(7000))).await;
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
        let audio_change=change.clone();
        let data_loop = async move {
            loop {
                let data = data_conn.read_datagram().await?;
                if data.starts_with(b"LKA1"){continue}
                if data.starts_with(b"LKA2") {
                    let Ok(_audio_guard)=audio_change.try_lock() else {continue};
                    let sessions=data_app.state.lock().unwrap();
                    if !sessions.peers.get(&data_peer).is_some_and(|p|p.session_token==token && p.capabilities.features.audio_epoch){continue}
                    let focused = sessions.focus.as_ref().is_some_and(|(id,_)| id==&data_peer)
                        || sessions.peers[&data_peer].receive_epoch.is_some();
                    drop(sessions);
                    if !focused && data_app.audio.settings.lock().unwrap().route=="focus" {continue}
                    if !data_app.server_allows(&data_peer,"allow_audio") { continue; }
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
                if !s.receiving_valid(&data_peer,d.epoch,data_app.platform.input_generation()){continue}
                let p = s.peers.get_mut(&data_peer).context("disconnected")?;
                if p.session_token != token {
                    bail!("datagram from superseded session");
                }
                if p.receive_epoch == Some(d.epoch) && d.seq > p.last_seq && data_app.server_allows(&data_peer, "allow_input") {
                    if !matches!(d.packet, Packet::Motion { .. } | Packet::Wheel { .. }) {
                        bail!("invalid realtime packet");
                    }
                    p.last_seq = d.seq;
                    if let Err(error) = data_app.inject_peer_packet(&data_peer, &d.packet) {
                        tracing::warn!(event="input_cancelled", %error);
                        let _ = data_app.release_locked(&mut s, "input_error", true);
                        drop(s);
                        data_app.stop_input_overlay(&data_peer);
                    }
                }
            }
        };
        let video_loop = self.clone().video_streams(connection.clone(), peer.clone());
        let file_loop = self.clone().file_streams(connection.clone());
        let mut stop = self.shutdown.subscribe();
        let ticker = async {
            let mut timer = tokio::time::interval(Duration::from_millis(15));
            timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                timer.tick().await;
                self.lease_tick(&peer, token);
            }
        };
        let result: Result<()> = tokio::select! {_=ticker=>Ok(()),_=clipboard_loop=>Ok(()),r=video_loop=>r,r=read_loop=>r,r=write_loop=>r,r=data_loop=>r,r=file_loop=>r,_=stop.changed()=>Ok(())};
        // Only clean up peer state if this session is still the active owner (not preempted).
        let disconnected = Instant::now();
        let _change = change.lock().unwrap();
        let removed_current = {
            let mut s = self.state.lock().unwrap();
            let is_current = s
                .peers
                .get(&peer)
                .is_some_and(|p| p.session_token == token);
            if is_current {
                let secure = matches!(connection.close_reason(),
                    Some(quinn::ConnectionError::ApplicationClosed(ref reason))
                    if reason.reason.as_ref() == b"secure desktop");
                if secure { s.note_secure_rejection(&peer); }
                if s.owns_input(&peer) {
                    let reason = if secure { "secure_desktop_active" } else { "disconnected" };
                    let _ = self.release_locked(&mut s, reason, false);
                }
                self.audio.reset(&peer);
                s.peers.remove(&peer);
                self.update_routes(&s);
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
            let _ = VIDEO_OWNER.sync_scope(peer.clone(), || self.reclaim_video_peer(&peer));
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
    fn received(self: &Arc<Self>, peer: &str, token: u64, frame: Control) -> Result<()> {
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
                let change = self.session_change.lock().unwrap().get(peer).cloned();
                let _change = change.as_ref().map(|lock| lock.lock().unwrap());
                if !self.state.lock().unwrap().peers.get(peer).is_some_and(|p| p.session_token == token) {
                    return Ok(());
                }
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
                    VIDEO_OWNER.sync_scope(peer.to_owned(), || self.stop_video_session(session))?;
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
                }
                return Ok(());
            }
            Control::ClipboardAck { generation } => {
                if let Some((id, at)) = self.clipboard.sent.lock().unwrap().as_ref() {
                    if *id == generation {
                        tracing::info!(event="clipboard_ack",rtt_ms=at.elapsed().as_millis() as u64);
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
                            | "group.request_join"
                            | "display.quick_extend"
                            | "display.quick_mirror"
                            | "display.quick_stop"
                    );
                    let grant = match method.as_str() {
                        "topology.peer_edge" => "allow_input",
                        "video.enter" | "display.quick_extend" | "display.quick_mirror" |
                        "display.quick_stop" | "display.read" | "display.list" | "display.probe" => "allow_video",
                        name if name.starts_with("audio.") => "allow_audio",
                        _ => "local_only",
                    };
                    let result = if method == "controller.layout" {
                        a.controller_layout(&peer)
                    } else if method == "controller.changed" && a.sharing.controller().owner == peer {
                        a.refresh_controller(&peer);
                        Ok(json!({"queued":true}))
                    } else if method == "controller.policy" {
                        a.delegated_policy(&peer, params).await
                    } else if !permitted || !a.server_allows(&peer,grant) {
                        Err(anyhow::anyhow!("remote module method forbidden"))
                    } else if method == "topology.peer_edge" && params["peer_id"] != peer {
                        Err(anyhow::anyhow!("topology identity mismatch"))
                    } else if matches!(method.as_str(),"usb.import"|"usb.assign") && !a.sharing.allows(&peer,"usb") {
                        Err(anyhow::anyhow!("USB disabled locally"))
                    } else if method == "usb.import" && params["owner"] != peer {
                        Err(anyhow::anyhow!("USB exporter identity mismatch"))
                    } else if method == "video.enter" {
                        a.video_enter(&peer, params).await
                    } else if matches!(
                        method.as_str(),
                        "display.quick_extend" | "display.quick_mirror" | "display.quick_stop"
                    ) {
                        a.quick_peer_stream(&peer, &method, params).await
                    } else if method == "group.request_join" && params["device_id"] != peer {
                        Err(anyhow::anyhow!("join identity mismatch"))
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
                    if let Some(p) = s.peers.get(&peer).filter(|p| p.session_token == token) {
                        let _ = p.sender.try_send(frame);
                    }
                });
                return Ok(());
            }
            _ => {}
        }
        let mut s = self.state.lock().unwrap();
        let was_owner=s.owns_input(peer);
        let rejected=matches!(frame,Control::ForceReleaseAllKeys{..});
        let phase = match &frame {
            Control::InputProbe{..} => "receiver_probe",
            Control::InputAck{..} => "controller_ack",
            Control::Focus{..} => "focus",
            Control::Key{..}|Control::UnifiedInput{..} => "inject",
            _ => "control",
        };
        let result = self.receive_input(&mut s, peer, token, frame);
        let failed=result.is_err();
        if let Err(error) = result {
            tracing::warn!(event="input_cancelled", reason=phase, epoch=s.lease_epoch, secure_desktop_active=self.platform.secure_desktop_active(), peer, %error);
            if s.owns_input(peer) {
                let _ = self.release_locked(&mut s, "input_error", true);
            }
        }
        if was_owner && !s.owns_input(peer) && (failed || rejected) {
            drop(s);
            self.stop_input_overlay(peer);
        }
        Ok(())
    }

    fn receive_input(&self, s: &mut State, peer: &str, token: u64, frame: Control) -> Result<()> {
        let Some(p) = s.peers.get(peer).filter(|p| p.session_token == token) else {
            return Ok(());
        };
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
            Control::InputAck { epoch, seq } => {
                if !s.pending_focus.as_ref().or(s.focus.as_ref()).is_some_and(|(id,e)|id==peer && *e==epoch) {return Ok(())}
                // A remote ACK can race the hook installation. Wait for the
                // next probe rather than blocking the control stream.
                if s.pending_focus.is_some() && !self.platform.capture_ready(){return Ok(())}
                let lease=s.lease.as_mut().context("missing input lease")?;
                if !lease.ack(seq,Instant::now()) {return Ok(())}
                self.platform.arm_input(s.generation,lease.deadline,false)?;
                if s.pending_focus.is_some() {
                    self.platform.set_forwarding(true)?;
                    s.focus=s.pending_focus.take();
                    self.focus_notify.notify_one();
                    tracing::info!(event="focus_granted",peer,epoch);
                }
            }
            Control::InputProbe { epoch, seq } => {
                if p.receive_epoch!=Some(epoch) {return Ok(())}
                let lease=s.lease.as_mut().context("missing receiver lease")?;
                let first=!lease.granted();
                if !lease.receive(seq,Instant::now()) {return Ok(())}
                anyhow::ensure!(self.platform.input_ready() && self.server_allows(peer,"allow_input"), "input unavailable");
                self.platform.arm_input(s.generation,lease.deadline,true)?;
                if let Some([left,top,right,bottom])=self.assigned_input_bounds(peer)? {
                    if first {self.platform.place_cursor((left+right)/2,(top+bottom)/2)?;}
                }
                p.sender.try_send(Control::InputAck { epoch, seq }).context("input ACK queue full")?;
            }
            Control::Focus { epoch, active, return_edge } => {
                if p.last_epoch
                    .is_some_and(|last| epoch < last || (active && epoch == last))
                {
                    return Ok(());
                }
                let renewing = p.receive_epoch.is_some();
                s.peers.get_mut(peer).unwrap().last_epoch = Some(epoch);
                if !active {
                    // Releases for older epochs cannot affect a later grant.
                    if renewing {
                        self.release_locked(s, "remote_release", false)?;
                    }
                    return Ok(());
                }
                if !s.peers[peer].capabilities.features.input_control_ack || !self.platform.input_ready()
                    || !self.server_allows(peer,"allow_input")
                    || (self.takeover_active()
                        && !self
                            .video
                            .active
                            .lock()
                            .unwrap()
                            .values()
                            .any(|a| a.source && a.peer == peer))
                {
                    s.peers[peer].send_release(Control::ForceReleaseAllKeys { epoch: Some(epoch), secure_desktop_active: self.platform.secure_desktop_active() });
                    return Ok(());
                }
                self.release_locked(s, "incoming_focus", !renewing)?;
                s.generation = self.platform.input_generation();
                s.lease = Some(Lease::new(Instant::now()));
                let p = s.peers.get_mut(peer).unwrap();
                p.return_edge = return_edge.filter(|e| matches!(e.as_str(),"left"|"right"|"top"|"bottom"));
                p.receive_epoch = Some(epoch);
                if !self.takeover_active() {
                    self.platform.set_edges(vec![self.return_edge(peer, p.return_edge.as_deref())])?;
                }
                p.last_seq = 0;
            }
            Control::ForceReleaseAllKeys { epoch, secure_desktop_active } => {
                if s.focus
                    .as_ref().or(s.pending_focus.as_ref())
                    .is_some_and(|(id, current)| id == peer && epoch == Some(*current))
                    || (epoch.is_none() && p.receive_epoch.is_some())
                {
                    if secure_desktop_active { s.note_secure_rejection(peer); }
                    self.release_locked(s, if secure_desktop_active {"secure_desktop_active"} else {"remote_release"}, false)?;
                }
            }
            Control::UnifiedInput { epoch, frame } => {
                if s.receiving_valid(peer,epoch,self.platform.input_generation()) {
                    if matches!(frame, tunakvm_protocol::input::InputFrame::InputPen { .. }) && !self.server_allows(peer, "allow_pen") {
                        bail!("pen input disabled");
                    }
                    frame.validate()?;
                    if matches!(frame, tunakvm_protocol::input::InputFrame::InputReleaseAll) {
                        self.platform.release_injected()?;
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
                                self.assigned_input_bounds(peer)?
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
                                self.platform
                                    .inject_mapped(&frame, self.assigned_input_bounds(peer)?)?;
                            }
                        } else {
                            self.platform
                                .inject_mapped(&frame, self.assigned_input_bounds(peer)?)?;
                        }
                    }
                }
            }
            Control::Key { epoch, packet } => {
                if s.receiving_valid(peer,epoch,self.platform.input_generation()) {
                    if matches!(packet, Packet::Motion { .. } | Packet::Wheel { .. }) {
                        bail!("realtime packet on key channel");
                    }
                    self.inject_peer_packet(peer, &packet)?;
                }
            }
            Control::ReturnFocus { epoch, fraction } => {
                if !s
                    .focus
                    .as_ref()
                    .is_some_and(|(id, current)| id == peer && epoch == Some(*current))
                {
                    return Ok(());
                }
                self.release_locked(s, "remote_edge_return", false)?;
                let topology = self.platform.topology()?;
                let (x, y) = crate::modules::mode::desktop_edge_point(
                    &topology,
                    &self.peer_edge(peer),
                    fraction,
                )?;
                self.platform.place_cursor(x, y)?;
            }
            Control::Place { epoch, x, y } => {
                if s.receiving_valid(peer,epoch,self.platform.input_generation()) {
                    let monitors = self.platform.topology()?;
                    if let Some(m) = monitors
                        .iter()
                        .find(|m| x >= m.rect[0] && x < m.rect[2] && y >= m.rect[1] && y < m.rect[3])
                    {
                        if let Some([l,t,r,b])=self.assigned_input_bounds(peer)? {
                            if x<l || x>=r || y<t || y>=b {
                                tracing::info!(event="input_place_centered",epoch);
                                return self.platform.place_cursor(l+(r-l)/2,t+(b-t)/2);
                            }
                        }
                        let (x, y) = crate::modules::mode::inset(m.rect, (x, y));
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
    fn network_diagnostics(&self, mut report: Value) -> Value {
        use crate::endpoints::path_type;
        use std::net::SocketAddr;
        let mut lan = Vec::new();
        let mut tailscale = Vec::new();
        for ip in tunakvm_protocol::discovery::diagnostic_addresses() {
            match path_type(ip.into()) {
                "lan" => lan.push(ip),
                "tailscale" => tailscale.push(ip),
                _ => {}
            }
        }
        let mut paths = std::collections::BTreeMap::<String, Vec<SocketAddr>>::new();
        for p in &self.config.trusted_peers {
            if self.is_trusted_peer(&p.fingerprint) {
                paths
                    .entry(p.fingerprint.clone())
                    .or_default()
                    .push(p.address);
            }
        }
        for (id, route) in self.server.routes.lock().unwrap().iter() {
            paths.entry(id.clone()).or_default().extend(&route.addresses);
        }
        if let Some(r) = self.group.lock().unwrap().roster() {
            for m in &r.members {
                if !m.revoked
                    && m.device_id != self.node_id
                    && !r.revoked_device_ids.contains(&m.device_id)
                {
                    paths.entry(m.device_id.clone()).or_default().extend(
                        m.endpoints
                            .iter()
                            .filter_map(|ep| ep.parse::<SocketAddr>().ok()),
                    );
                }
            }
        }
        let live: HashMap<_, _> = self
            .state
            .lock()
            .unwrap()
            .peers
            .iter()
            .filter(|(_, p)| p.live())
            .map(|(id, p)| (id.clone(), p.connection.remote_address()))
            .collect();
        for id in live.keys() {
            paths.entry(id.clone()).or_default();
        }
        let mut peers = Vec::new();
        let hints = self.endpoints.lock().unwrap();
        for (id, mut addresses) in paths {
            hints.merge(&id, &mut addresses, Instant::now());
            let current = live.get(&id).or_else(|| addresses.first());
            peers.push(json!({
                "device_id": id, "device_name": self.server_device_name(&id), "connected": live.contains_key(&id), "address": current,
                "address_type": current.map_or("other", |a| path_type(a.ip())),
                "addresses": addresses,
            }));
        }
        report["lan_addresses"] = json!(lan);
        report["tailscale_addresses"] = json!(tailscale);
        // Discovery currently uses UDP broadcast and unicast only.
        report["mdns_enabled"] = json!(false);
        report["mdns_status"] = json!("disabled");
        report["peer_paths"] = json!(peers);
        report
    }

    pub fn rpc<'a>(
        self: &'a Arc<Self>,
        method: &'a str,
        params: Value,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value>> + Send + 'a>> {
        Box::pin(async move {
            if !matches!(method, "permissions.get" | "status" | "node.status" | "release" | "controller.select"
                | "stop" | "emergency" | "usb.serial.stop" | "clipboard.cancel" | "display.stream.stop"
                | "display.destroy" | "group.server.disconnect")
                && !self.platform.sharing_ready()
            {
                bail!("desktop permission required");
            }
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
                "permissions.get" => {
                    let system = self.platform.system_permissions();
                    let input = self.platform.status();
                    let secure = self.platform.secure_desktop_active();
                    let ready = self.platform.sharing_ready() && !secure && !input.uipi_blocked
                        && !input.emergency_latched && (!cfg!(target_os="macos")
                            || system.as_ref().is_some_and(|v| v["input_ready"] == true));
                    Ok(json!({"platform":std::env::consts::OS,"secure_desktop_active":secure,
                        "sharing_ready":ready,"system":system,"input":input,
                        "video":self.video.service.get().and_then(|v|v.readiness().ok())}))
                }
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
                        self.remember_discovery(&report.devices);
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
                    self.remember_discovery(&report.devices);
                    Ok(self.network_diagnostics(json!(report)))
                }
                "group.rotate_key" => {
                    let roster = self
                        .group
                        .lock()
                        .unwrap()
                        .rotate_key(self.platform.as_ref(), &self.node_id)?;
                    self.broadcast_group_roster(&roster);
                    Ok(json!({ "roster": roster }))
                }
                "group.request_join" => {
                    let request = serde_json::from_value(params)?;
                    self.group.lock().unwrap().request_join(request)?;
                    Ok(json!({"pending": true}))
                }
                "group.approve_join" => {
                    let id = params["device_id"].as_str().context("device_id required")?;
                    let approve = params["approve"]
                        .as_bool()
                        .context("approve must be boolean")?;
                    let (role, permissions) = enrollment_options(&params)?;
                    let roster = self.group.lock().unwrap().approve_join(
                        self.platform.as_ref(),
                        &self.node_id,
                        id,
                        approve,
                        role,
                        permissions,
                    )?;
                    if let Some(r) = &roster {
                        self.broadcast_group_roster(r);
                        self.refresh_group_peers()?;
                    }
                    Ok(json!({"approved": approve, "roster": roster}))
                }
                "group.server.status" => Ok(self.server.status()),
                "group.server.join" | "group.server.disconnect" => self.server_change(method, params).await,
                "group.status" => {
                    let connected_ids: std::collections::HashSet<String> = {
                        let st = self.state.lock().unwrap();
                        st.peers
                            .iter()
                            .filter(|(_, p)| p.live())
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
                            "pending_requests": g.pending_requests(),
                            "admin_key_fingerprint": &roster.admin_signing_pubkey_hex[..16],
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
                            "pending_requests": [],
                            "admin_key_fingerprint": null,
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
                    let (role, permissions) = enrollment_options(&params)?;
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
                "controller.select" => self.select_controller(
                    params["owner"].as_str().context("missing owner")?.to_owned(), false).await,
                "controller.manage" => self.manage_peer(params).await,
                "sharing.init" | "sharing.set" => {
                    let rules = serde_json::from_value(params)?;
                    let app=self.clone();
                    let init=method=="sharing.init";
                    // No live USB tunnel may outlast a successful revocation.
                    let _export=self.usb.transaction.lock().await;
                    let _import=self.usb.import_transaction.lock().await;
                    self.check_usb_rules(&rules)?;
                    let stored=tokio::task::spawn_blocking(move ||
                        app.sharing.save(&app.config.identity_dir,rules,init)).await??;
                    let mut s=self.state.lock().unwrap();
                    self.update_routes(&s);
                    if s.peers.iter().any(|(id,p)| (s.owns_input(id)||p.receive_epoch.is_some())
                        && !self.sharing.allows(id,"allow_input")) {
                        self.release_locked(&mut s,"sharing_revoked",true)?;
                    }
                    Ok(json!(stored))
                }
                "camera.take" => {
                    let peer=params["peer"].as_str().context("camera peer required")?;
                    anyhow::ensure!(self.server_allows(peer,"allow_video"),"camera denied");
                    let frame=self.state.lock().unwrap().peers.get_mut(peer)
                        .filter(|p|p.live()).context("camera offline")?.camera.take();
                    Ok(json!({"jpeg":frame.map(hex::encode)}))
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
                "input.set_auto_edge" => {
                    let enabled = params["enabled"].as_bool().context("enabled must be boolean")?;
                    self.auto_edge_switch.store(enabled, Ordering::Relaxed);
                    Ok(json!({"ok":true,"auto_edge_switch":enabled}))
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
                "topology.set_entry_monitor" => {
                    let peer = params["peer_id"].as_str().context("missing peer")?.to_owned();
                    let name: Option<String> = serde_json::from_value(
                        params.get("monitor").context("missing monitor")?.clone())?;
                    {
                        let state = self.state.lock().unwrap();
                        let p = state.peers.get(&peer).filter(|p| p.live()).context("peer offline")?;
                        crate::modules::entry::resolve(&p.topology, name.as_deref())?;
                    }
                    let app = self.clone();
                    tokio::task::spawn_blocking(move || {
                        app.entries.save(&app.config.identity_dir, &peer, name)
                    }).await??;
                    self.topology()
                }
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
                            .try_send(Control::TestHeartbeatPause { milliseconds: 6000 })?;
                    }
                    Ok(json!({"heartbeat_pause_ms":6000}))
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
    mod input_smoke { include!("input_smoke.rs"); }
    #[cfg(target_os="linux")]
    mod serial_smoke { include!("serial_smoke.rs"); }
    mod server_smoke {
        include!("server_smoke.rs");
    }
    use super::*;
    use crate::config::{ClipboardConfig, Config, CoreMode, Peer};
    use std::path::PathBuf;

    #[derive(Default)]
    struct DummyDesktop {
        second_screen: AtomicBool,
        denied: AtomicBool,
        forwarding: AtomicBool,
        fail_inject: AtomicBool,
        packets: Mutex<Vec<Packet>>,
        edges: Mutex<Vec<String>>,
        cursor: Mutex<(i32, i32)>,
    }
    impl Desktop for DummyDesktop {
        fn sharing_ready(&self) -> bool { !self.denied.load(Ordering::Acquire) }
        fn set_edges(&self, edges: Vec<String>) -> Result<()> {
            *self.edges.lock().unwrap() = edges;
            Ok(())
        }
        fn set_forwarding(&self, enabled: bool) -> Result<()> {
            self.forwarding.store(enabled, Ordering::SeqCst);
            Ok(())
        }
        fn inject(&self, packet: &Packet) -> Result<()> {
            if self.fail_inject.load(Ordering::SeqCst) {
                bail!("test injection failure");
            }
            self.packets.lock().unwrap().push(packet.clone());
            Ok(())
        }
        fn release(&self) -> Result<()> {
            Ok(())
        }
        fn place_cursor(&self, x: i32, y: i32) -> Result<()> {
            *self.cursor.lock().unwrap() = (x,y);
            Ok(())
        }
        fn topology(&self) -> Result<Vec<Monitor>> {
            let mut monitors = vec![Monitor {
                name: "DISPLAY1".into(),
                rect: [0, 0, 1920, 1080],
                physical: [1920, 1080],
                dpi: [96, 96],
                primary: true,
                refresh_hz: 60,
            }];
            if self.second_screen.load(Ordering::Acquire) {
                monitors.push(Monitor { name:"DISPLAY5".into(), rect:[1920,0,3360,2560],
                    primary:false, physical:[1440,2560], dpi:[120,120], refresh_hz:120 });
            }
            Ok(monitors)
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
            group_server: None,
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

    #[tokio::test]
    async fn mutual_default_trust_and_asymmetric_edge_roundtrip() -> Result<()> {
        let (a, ak) = generate_identity()?;
        let (b, bk) = generate_identity()?;
        let dir = std::env::temp_dir().join(format!("tuna-edges-{}", fingerprint(&a)));
        std::fs::create_dir(&dir)?;
        let bind = "127.0.0.1:0".parse()?;
        let ea = endpoint(bind, &a, &ak, &[b.clone()])?;
        let eb = endpoint(bind, &b, &bk, &[a.clone()])?;
        let make = |local: &[u8], peer: &[u8], upper: bool| -> Result<_> {
            let path = dir.join(fingerprint(peer));
            std::fs::write(&path, peer)?;
            let pin = if upper { fingerprint(peer).to_uppercase() } else { fingerprint(peer) };
            let file = dir.join("config.toml");
            let cert = if upper { PathBuf::from(fingerprint(peer)) } else { path };
            std::fs::write(&file, format!(r#"
                listen = "127.0.0.1:0"
                identity_dir = "."
                [[trusted_peers]]
                address = "192.168.1.101:24872"
                certificate = '{}'
                fingerprint = "{pin}"
            "#, cert.display()))?;
            let mut cfg = Config::load(&file)?;
            cfg.identity_dir = dir.join("identities").join(fingerprint(local));
            std::fs::create_dir_all(&cfg.identity_dir)?;
            assert!(!cfg.trusted_peers[0].connect);
            assert_eq!(cfg.trusted_peers[0].fingerprint, fingerprint(peer));
            let desktop = Arc::new(DummyDesktop::default());
            let app = App::new(fingerprint(local), desktop.clone(), cfg, true, watch::channel(false).0);
            assert!(app.is_trusted_peer(&pin));
            let (tx, rx) = mpsc::channel(16);
            tokio::spawn(app.clone().events(rx));
            Ok((app, desktop, tx))
        };
        let (x, dx, tx) = make(&a, &b, true)?;
        let (y, dy, ty) = make(&b, &a, false)?;
        dy.second_screen.store(true, Ordering::Release);
        dx.denied.store(true, Ordering::Release);
        assert_eq!(x.rpc("permissions.get", json!({})).await?["sharing_ready"], false);
        assert!(x.rpc("input.set_auto_edge", json!({"enabled":false})).await.is_err());
        x.rpc("release", json!({})).await?;
        dx.denied.store(false, Ordering::Release);
        assert_eq!(x.status()?["auto_edge_switch"], true);
        assert!(x.rpc("input.set_auto_edge", json!({"enabled":1})).await.is_err());
        x.attach_endpoint_identity(ea.clone(), a, ak);
        y.attach_endpoint_identity(eb.clone(), b, bk);
        tokio::spawn(y.clone().network(eb.clone()));
        let conn = crate::endpoints::dial_pinned(&ea, eb.local_addr()?, &y.node_id.to_uppercase()).await?;
        tokio::spawn(x.clone().connection(conn, true));
        wait_until(|| x.is_peer_connected(&y.node_id) && y.is_peer_connected(&x.node_id)).await?;
        x.peer_edges.lock().unwrap().insert(y.node_id.clone(), "right".into());
        let disabled = x.rpc("input.set_auto_edge", json!({"enabled":false})).await?;
        assert_eq!(disabled, json!({"ok":true,"auto_edge_switch":false}));
        assert_eq!(x.status()?["auto_edge_switch"], false);
        let (edge_tx, edge_rx) = mpsc::channel(1);
        edge_tx.send(DesktopEvent::Edge { side:"right".into(), fraction:0.5 }).await?;
        drop(edge_tx);
        x.clone().events(edge_rx).await;
        assert_eq!(x.focus_target(), "local");
        x.rpc("input.set_auto_edge", json!({"enabled":true})).await?;
        for (side, back, explicit) in [("right","left",false),("left","right",false),("top","bottom",false),("bottom","top",false),("right","top",true)] {
            x.peer_edges.lock().unwrap().insert(y.node_id.clone(),side.into());
            if explicit { y.peer_edges.lock().unwrap().insert(x.node_id.clone(),back.into()); }
            tx.send(DesktopEvent::NativeEdge { generation:dx.input_generation(), returning:false, side:side.into(), fraction:0.5 }).await?;
            let entry = crate::modules::mode::edge_point([0,0,1920,1080],side,0.5,true);
            wait_until(|| dx.forwarding.load(Ordering::SeqCst) && *dy.cursor.lock().unwrap()==entry && dy.edges.lock().unwrap().as_slice()==[back]).await?;
            assert!(dx.forwarding.load(Ordering::SeqCst));
            ty.send(DesktopEvent::NativeEdge { generation:dy.input_generation(), returning:true, side:back.into(), fraction:0.5 }).await?;
            wait_until(|| x.focus_target()=="local").await?;
            assert_eq!(*dx.cursor.lock().unwrap(),crate::modules::mode::edge_point([0,0,1920,1080],side,0.5,false));
        }
        x.peer_edges.lock().unwrap().insert(y.node_id.clone(),"top".into());
        y.peer_edges.lock().unwrap().insert(x.node_id.clone(),"bottom".into());
        let set = |monitor: Value| x.rpc("topology.set_entry_monitor",
            json!({"peer_id":y.node_id, "monitor":monitor}));
        let saved = set(json!("DISPLAY5")).await?;
        assert_eq!(saved["peers"][0]["entry_monitor"], "DISPLAY5");
        assert!(set(json!("disconnected")).await.is_err());
        tx.send(DesktopEvent::NativeEdge { generation:dx.input_generation(), returning:false,
            side:"top".into(), fraction:0.5 }).await?;
        wait_until(|| dx.forwarding.load(Ordering::SeqCst) && *dy.cursor.lock().unwrap()==(2639,2551)).await?;
        ty.send(DesktopEvent::NativeEdge { generation:dy.input_generation(), returning:true,
            side:"bottom".into(), fraction:0.5 }).await?;
        wait_until(|| x.focus_target()=="local").await?;
        assert!(set(Value::Null).await?["peers"][0]["entry_monitor"].is_null());
        // A lock may race either the ACK or active control. Ignore stale denials.
        for granted in [false, true] {
            x.switch(&y.node_id)?;
            if granted { wait_until(|| x.focus_target()==y.node_id).await?; }
            let (token, epoch) = {
                let s=x.state.lock().unwrap();
                (s.peers[&y.node_id].session_token, s.lease_epoch)
            };
            let deny = |epoch| x.received(&y.node_id,token,Control::ForceReleaseAllKeys {
                epoch:Some(epoch), secure_desktop_active:true,
            });
            deny(epoch-1)?;
            assert!(!x.state.lock().unwrap().secure_rejected(&y.node_id));
            deny(epoch)?;
            assert_eq!(x.focus_target(),"local");
            assert!(!dx.forwarding.load(Ordering::SeqCst));
            assert_eq!(x.status()?["peers"][0]["input_sink"],false);
            assert!(x.switch(&y.node_id).is_err());
            x.state.lock().unwrap().secure_rejections.insert(y.node_id.clone(),
                Instant::now()-Duration::from_secs(5));
        }
        // A paired peer cannot give itself management authority over another desktop.
        let owner = json!({"owner":x.node_id});
        let target = json!({"peer":y.node_id});
        assert!(x.module_call(&y.node_id,"controller.select",owner.clone()).await.is_err());
        let local = |method:&str, params:Value| crate::ipc::dispatch(
            json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}), &x);
        assert_eq!(local("controller.select",owner.clone()).await.unwrap()["result"]["owner"],x.node_id);
        assert_eq!(local("controller.policy",json!({})).await.unwrap()["error"]["code"],-32601);
        assert!(x.rpc("controller.manage",target.clone()).await.is_err());
        y.rpc("controller.select",owner).await?;
        assert_eq!(y.peer_edge(&x.node_id), "bottom");
        assert!(y.rpc("topology.set_peer_edge",json!({"peer_id":x.node_id,"edge":"top"})).await.is_err());
        assert!(y.module_call(&x.node_id,"topology.peer_edge",
            json!({"peer_id":y.node_id,"edge":"top"})).await.is_err());
        x.rpc("topology.set_peer_edge",json!({"peer_id":y.node_id,"edge":"left"})).await?;
        wait_until(|| y.peer_edge(&x.node_id) == "right").await?;
        x.switch(&y.node_id)?;
        wait_until(|| x.focus_target() == y.node_id).await?;
        let limits = json!({"input":false,"audio":false,"clipboard":false,"usb":false});
        x.rpc("controller.manage",json!({"peer":y.node_id,"limits":limits})).await?;
        wait_until(|| x.focus_target() == "local").await?;
        assert_eq!(local("controller.manage",target.clone()).await.unwrap()["result"]["effective"],limits);
        let saved = crate::modules::sharing::Sharing::load(&y.config.identity_dir);
        assert!(!saved.allows(&x.node_id,"allow_pen"));
        assert_eq!(saved.controller().edge,"right");
        y.rpc("sharing.set",json!({"allowInput":true,"allowClipboard":true,
            "allowAudio":false,"allowUsb":true,"inputBlacklist":[],"clipboardBlacklist":[],
            "audioBlacklist":[],"usbBlacklist":[]})).await?;
        let effective = x.rpc("controller.manage",json!({"peer":y.node_id,
            "limits":{"input":true,"audio":true,"clipboard":true,"usb":true}})).await?;
        assert_eq!(effective["effective"]["audio"],false);
        assert_eq!(effective["effective"]["input"],true);
        y.rpc("controller.select",json!({"owner":""})).await?;
        assert!(x.rpc("controller.manage",target).await.is_err());
        assert_eq!(y.peer_edge(&x.node_id),"bottom");

        dx.denied.store(true, Ordering::Release);
        wait_until(|| !x.is_peer_connected(&y.node_id) && !y.is_peer_connected(&x.node_id)).await?;
        ea.close(0u32.into(), b"done");
        eb.close(0u32.into(), b"done");
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[tokio::test]
    async fn group_join_approval_and_rotation() -> Result<()> {
        use crate::group_store::GroupManager;
        use tunakvm_protocol::group::{accept_updated_roster, GroupRoster};
        let (local, _) = generate_identity()?;
        let (remote, _) = generate_identity()?;
        let id = fingerprint(&remote);
        let dir = std::env::temp_dir().join(format!("tuna-group-{}", fingerprint(&local)));
        let addr = "127.0.0.1:24872".parse()?;
        let mut cfg = make_config(addr, addr, id.clone());
        cfg.trusted_peers.clear();
        cfg.identity_dir = dir.clone();
        let app = App::new(
            fingerprint(&local),
            Arc::new(DummyDesktop::default()),
            cfg,
            false,
            watch::channel(false).0,
        );
        app.group.lock().unwrap().create_group(
            &DummyDesktop::default(),
            "Home Studio".into(),
            "admin".into(),
            &local,
            vec![],
        )?;
        let req = json!({"device_id": id, "alias": "Laptop", "platform": "linux",
            "device_certificate_hex": hex::encode(&remote), "endpoints": ["100.64.2.5:24872"]});
        let mut bad = req.clone();
        bad["device_id"] = json!("other");
        assert!(app.rpc("group.request_join", bad).await.is_err());
        app.rpc("group.request_join", req.clone()).await?;
        assert_eq!(
            app.rpc("group.status", json!({})).await?["pending_requests"][0],
            req
        );
        app.rpc(
            "group.approve_join",
            json!({"device_id":id,"approve":false}),
        )
        .await?;
        assert!(!app.is_trusted_peer(&id));
        app.rpc("group.request_join", req).await?;
        app.rpc(
            "group.approve_join",
            json!({"device_id":id,"approve":true,"role":"restricted"}),
        )
        .await?;
        let status = app.rpc("group.status", json!({})).await?;
        assert_eq!(status["pending_requests"], json!([]));
        assert_eq!(status["members"][1]["role"], "restricted");
        assert_eq!(
            app.network_diagnostics(json!({}))["peer_paths"][0]["address_type"],
            "tailscale"
        );
        assert!(status["roster"].get("admin_rotations").is_none());
        let legacy: GroupRoster = serde_json::from_value(status["roster"].clone())?;
        assert_eq!(legacy.roster_version, 2);
        assert_eq!(
            status["admin_key_fingerprint"],
            &legacy.admin_signing_pubkey_hex[..16]
        );
        let mut follower = GroupManager::load(&dir.join("peer"));
        follower.import_roster(legacy.clone())?;
        assert!(follower.rotate_key(&DummyDesktop::default(), &app.node_id).is_err());
        let blocked = dir.join("group_roster.json.tmp");
        std::fs::create_dir(&blocked)?;
        assert!(app.rpc("group.rotate_key", json!({})).await.is_err());
        assert_eq!(GroupManager::load(&dir).roster(), Some(&legacy));
        assert_eq!(app.group.lock().unwrap().roster(), Some(&legacy));
        std::fs::remove_dir(blocked)?;
        app.rpc("group.rotate_key", json!({})).await?;
        let mut loaded = GroupManager::load(&dir);
        let rotated = loaded.roster().unwrap().clone();
        assert_ne!(
            legacy.admin_signing_pubkey_hex,
            rotated.admin_signing_pubkey_hex
        );
        assert_eq!(rotated.roster_version, 3);
        for (a, b) in legacy.members.iter().zip(&rotated.members) {
            assert_eq!(a.device_id, b.device_id);
            assert_ne!(a.membership.signature_hex, b.membership.signature_hex);
        }
        let revoked = loaded.remove_member(&DummyDesktop::default(), &id)?;
        let latest = loaded.rotate_key(&DummyDesktop::default(), &app.node_id)?;
        assert_eq!(revoked.revoked_device_ids, latest.revoked_device_ids);
        assert!(latest.revoked_device_ids.contains(&id));
        assert!(latest.members.iter().all(|m| m.device_id != id));
        follower.import_roster(latest.clone())?;
        assert!(accept_updated_roster(Some(&latest), rotated).is_err());
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[tokio::test]
    async fn roster_updates_routes_and_revocation_overrides_static_trust() -> Result<()> {
        use tunakvm_protocol::group::{DevicePermissions, GroupRole};
        let (local, _) = generate_identity()?;
        let (remote, _) = generate_identity()?;
        let id = fingerprint(&remote);
        let dir = std::env::temp_dir().join(format!("tuna-test-{}", fingerprint(&local)));
        std::fs::create_dir(&dir)?;
        let first = "127.0.0.1:24872".parse()?;
        let second = "[::1]:24872".parse()?;
        let mut cfg = make_config(first, first, id.clone());
        cfg.identity_dir = dir.clone();
        let app = App::new(fingerprint(&local), Arc::new(DummyDesktop::default()), cfg, false, watch::channel(false).0);
        {
            let mut g = app.group.lock().unwrap();
            g.create_group(&DummyDesktop::default(), "test".into(), "local".into(), &local, vec![])?;
            g.enroll_member(&DummyDesktop::default(), &app.node_id, "peer".into(), "test".into(),
                &remote, vec![first.to_string(), "[::1]:24872".into(), "0.0.0.0:0".into(), "localhost:24873".into()],
                GroupRole::Member, DevicePermissions::member_default())?;
        }
        let routes = app.dial_addresses(&id).await;
        assert_eq!(&routes[..2], &[first, second]);
        assert!(routes.iter().any(|a| a.ip().is_loopback() && a.port() == 24873));
        assert!(app.is_trusted_peer(&id));
        app.group.lock().unwrap().remove_member(&DummyDesktop::default(), &id)?;
        assert!(!app.is_trusted_peer(&id));
        assert!(app.dial_addresses(&id).await.is_empty());
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn local_audio_preference_survives_remote_override() -> Result<()> {
        use tunakvm_platform::services::*;
        struct Sink;
        impl AudioService for Sink {
            fn devices(&self) -> Result<Vec<AudioDevice>> { Ok(vec![]) }
            fn configure(&self, _: AudioSettings) -> Result<()> { Ok(()) }
            fn receive(&self, _: String, _: AudioFrame) -> Result<()> { Ok(()) }
            fn status(&self) -> Result<serde_json::Value> { Ok(serde_json::Value::Null) }
            fn stop(&self) -> Result<()> { Ok(()) }
        }
        let dir = std::env::temp_dir().join(format!("tuna-audio-{}", std::process::id()));
        std::fs::create_dir(&dir)?;
        let make = || {
            let addr = "127.0.0.1:1".parse().unwrap();
            let mut cfg = make_config(addr, addr, "peer".into());
            cfg.identity_dir = dir.clone();
            let app = App::new("local".into(), Arc::new(DummyDesktop::default()), cfg, false, watch::channel(false).0);
            assert!(app.audio.service.set(Arc::new(Sink)).is_ok());
            app
        };
        let app = make();
        assert!(app.audio_rpc("audio.configure",json!({"send_enabled":true,"microphone":true})).is_err());
        app.audio_rpc("audio.route",json!({"mode":"focus"}))?;
        assert_eq!(app.audio.settings.lock().unwrap().route,"focus");
        app.audio_rpc("audio.route",json!({"mode":"mix"}))?;
        assert_eq!(app.audio.settings.lock().unwrap().route,"mix");
        let method = "audio.set_transceiver";
        app.audio_request(method, serde_json::json!({"send_enabled":false,"receive_enabled":true}), true)?;
        app.audio_rpc(method, serde_json::json!({"send_enabled":false,"receive_enabled":false}))?;
        app.restore_audio_preferences()?;
        assert!(!app.audio.settings.lock().unwrap().receive_enabled, "startup retry replaced a live override");
        drop(app);
        let restarted = make();
        restarted.restore_audio_preferences()?;
        assert!(restarted.audio.settings.lock().unwrap().receive_enabled);
        std::fs::remove_file(dir.join("audio-preferences.json"))?;
        std::fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn deterministic_dial_arbitration_is_strictly_asymmetric() {
        let a = "0000000000000000000000000000000000000000000000000000000000000001";
        let b = "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff";
        assert!(!is_dial_initiator(a, b));
        assert!(is_dial_initiator(b, a));
        assert!(!is_dial_initiator(a, a));
    }

    async fn wait_until(mut ready: impl FnMut() -> bool) -> Result<()> {
        tokio::time::timeout(Duration::from_secs(8), async {
            while !ready() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await?;
        Ok(())
    }

    #[tokio::test]
    async fn focus_switch_and_disconnect_preserve_other_session() -> Result<()> {
        exercise_input_isolation(false).await
    }

    #[tokio::test]
    async fn heartbeat_timeout_restores_capture_without_stopping_other_video() -> Result<()> {
        exercise_input_isolation(true).await
    }

    async fn exercise_input_isolation(pause_heartbeat: bool) -> Result<()> {
        use tunakvm_platform::video::{VideoService, VideoSpec};
        struct Video;
        impl VideoService for Video {
            fn readiness(&self) -> Result<Value> {
                Ok(Value::Null)
            }
            fn capture(&self, _: VideoSpec, _: watch::Sender<Option<Arc<Vec<u8>>>>) -> Result<()> {
                unreachable!()
            }
            fn render(&self, _: VideoSpec) -> Result<()> {
                unreachable!()
            }
            fn present(&self, _: Vec<u8>) -> Result<()> {
                unreachable!()
            }
            fn stop(&self) -> Result<()> {
                panic!("unrelated video stopped")
            }
            fn status(&self) -> Value {
                Value::Null
            }
        }

        let addr = "127.0.0.1:0".parse()?;
        let (cert, key) = generate_identity()?;
        let (ca, ka) = generate_identity()?;
        let (cb, kb) = generate_identity()?;
        let a = fingerprint(&ca);
        let b = fingerprint(&cb);
        let hub = endpoint(addr, &cert, &key, &[ca.clone(), cb.clone()])?;
        let mut cfg = make_config(hub.local_addr()?, addr, a.clone());
        cfg.trusted_peers
            .extend(make_config(addr, addr, b.clone()).trusted_peers);
        for peer in &mut cfg.trusted_peers {
            peer.connect = false;
        }
        let desktop = Arc::new(DummyDesktop::default());
        let app = App::new(
            fingerprint(&cert),
            desktop.clone(),
            cfg,
            true,
            watch::channel(false).0,
        );
        tokio::spawn(app.clone().network(hub.clone()));
        let remote = Arc::new(DummyDesktop::default());
        let mut endpoints = Vec::new();
        let mut clients = Vec::new();
        for (c, k) in [(ca, ka), (cb, kb)] {
            let ep = endpoint(addr, &c, &k, &[cert.clone()])?;
            let cfg = make_config(ep.local_addr()?, hub.local_addr()?, fingerprint(&cert));
            let client = App::new(
                fingerprint(&c),
                remote.clone(),
                cfg,
                true,
                watch::channel(false).0,
            );
            let conn = connect_device(&ep, hub.local_addr()?).await?;
            clients.push(client.clone());
            tokio::spawn(client.connection(conn, true));
            endpoints.push(ep);
        }
        wait_until(|| app.is_peer_connected(&a) && app.is_peer_connected(&b)).await?;
        // PC1 receives a tablet lease, then a local mouse crosses to PC2.
        if !pause_heartbeat {
            let token = app.state.lock().unwrap().peers[&b].session_token;
            let motion = |generation| {
                let app = app.clone();
                async move {
                    let (tx, rx) = mpsc::channel(1);
                    tx.try_send(DesktopEvent::LocalMouseMotion(generation)).unwrap();
                    drop(tx);
                    app.events(rx).await;
                }
            };
            app.received(&b, token, Control::Focus { epoch: 1, active: true, return_edge: None })?;
            motion(0).await;
            assert_eq!(app.status()?["controlled_by"], b, "preserve desktop controller");
            let original = {
                let mut state = app.state.lock().unwrap();
                let caps = &mut state.peers.get_mut(&b).unwrap().capabilities;
                std::mem::replace(&mut caps.platform, "android".into())
            };
            app.peer_edges.lock().unwrap().insert(b.clone(), "left".into());
            motion(1).await;
            assert_eq!(app.status()?["controlled_by"], b, "ignore stale motion");
            motion(0).await;
            assert!(app.status()?["controlled_by"].is_null());
            assert!(desktop.edges.lock().unwrap().contains(&"right".to_string()));
            {
                let mut edges = app.peer_edges.lock().unwrap();
                edges.clear();
                edges.insert(a.clone(), "right".into());
            }
            assert_eq!(app.input_target(&app.state.lock().unwrap(), None), Some(a.clone()));
            let (tx, rx) = mpsc::channel(1);
            tx.try_send(DesktopEvent::NativeEdge {
                generation: 0, returning: false, side: "right".into(), fraction: 0.5,
            }).unwrap();
            drop(tx);
            app.clone().events(rx).await;
            wait_until(|| app.focus_target() == a).await?;
            app.switch("local")?;
            app.state.lock().unwrap().peers.get_mut(&b).unwrap().capabilities.platform = original;
            app.peer_edges.lock().unwrap().clear();
        }
        let conn = app.peer_connection(&a)?.stable_id();
        app.video.active.lock().unwrap().insert(42, crate::modules::video::Active {
            peer: a.clone(), session: 42, source: true, connection: conn, ephemeral: false,
            spec: serde_json::from_value(json!({"width":1280,"height":720,"refresh_hz":60,"edge":"right","presentation":"extend"}))?,
            service: Arc::new(Video),
        });
        let press = || -> Result<()> {
            app.send_packet(Packet::Key {
                vk: 0xa2,
                scan: 29,
                extended: false,
                down: true,
            })?;
            app.send_packet(Packet::Button {
                button: 1,
                down: true,
            })
        };
        app.state.lock().unwrap().peers.get_mut(&a).unwrap().capabilities.features.input_control_ack=false;
        assert!(app.switch(&a).unwrap_err().to_string().contains("input_control_ack"));
        assert!(!desktop.forwarding.load(Ordering::SeqCst));
        app.state.lock().unwrap().peers.get_mut(&a).unwrap().capabilities.features.input_control_ack=true;
        app.switch(&a)?;
        // No executor yield yet: enqueueing Focus cannot capture the desktop.
        assert_eq!(app.focus_target(),"local");
        assert!(!desktop.forwarding.load(Ordering::SeqCst));
        let a_token=app.state.lock().unwrap().peers[&a].session_token;
        app.received(&a,a_token,Control::InputAck{epoch:0,seq:1})?;
        assert!(!desktop.forwarding.load(Ordering::SeqCst));
        wait_until(|| app.focus_target()==a).await?;
        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert_eq!(app.focus_target(),a);
        press()?;
        app.switch(&b)?;
        wait_until(|| remote.packets.lock().unwrap().len() >= 4).await?;
        {
            let packets = remote.packets.lock().unwrap();
            assert!(matches!(
                packets[2],
                Packet::Key {
                    vk: 0xa2,
                    down: false,
                    ..
                }
            ));
            assert!(matches!(
                packets[3],
                Packet::Button {
                    button: 1,
                    down: false
                }
            ));
        }
        let token = app.state.lock().unwrap().peers[&b].session_token;
        app.received(
            &b,
            token,
            Control::Focus {
                epoch: 10,
                active: true,
                return_edge: None,
            },
        )?;
        assert!(!desktop.forwarding.load(Ordering::SeqCst));
        app.received(&b,token,Control::Place{epoch:10,x:70,y:70})?;
        assert_ne!(*desktop.cursor.lock().unwrap(),(70,70));
        app.received(&b,token,Control::InputProbe{epoch:10,seq:1})?;
        desktop.fail_inject.store(true, Ordering::SeqCst);
        app.received(
            &b,
            token,
            Control::Key {
                epoch: 10,
                packet: Packet::Button {
                    button: 1,
                    down: true,
                },
            },
        )?;
        assert!(app.status()?["controlled_by"].is_null());
        assert!(app.is_peer_connected(&b));
        app.switch(&b)?;
        wait_until(|| app.focus_target()==b).await?;
        app.received(
            &b,
            token,
            Control::Focus {
                epoch: 10,
                active: true,
                return_edge: None,
            },
        )?;
        app.received(
            &b,
            token,
            Control::ReturnFocus {
                epoch: Some(1),
                fraction: 0.5,
            },
        )?;
        assert_eq!(app.focus_target(), b);
        press()?;
        assert!(desktop.forwarding.load(Ordering::SeqCst));
        if pause_heartbeat {
            clients[1].send_control(
                &app.node_id,
                Control::TestHeartbeatPause { milliseconds: 6000 },
            )?;
        } else {
            endpoints[1].close(0u32.into(), b"restart");
        }
        tokio::time::timeout(Duration::from_millis(1000), wait_until(|| !desktop.forwarding.load(Ordering::SeqCst))).await??;
        wait_until(|| !app.state.lock().unwrap().peers.contains_key(&b)).await?;
        assert_eq!(app.focus_target(), "local");
        assert!(!desktop.forwarding.load(Ordering::SeqCst));
        assert!(app.state.lock().unwrap().buttons.is_empty());
        let status = app.status()?;
        if pause_heartbeat {
            assert!(status["last_disconnect_error"]
                .as_str()
                .unwrap()
                .contains("heartbeat timeout"));
        }
        assert_eq!(status["sent_keys"], 0);
        assert_eq!(status["peers"][0]["id"], a);
        assert_eq!(status["peers"][0]["video_active"], true);
        assert_eq!(status["peers"][0]["quic_connected"], true);
        assert_eq!(app.peer_connection(&a)?.stable_id(), conn);
        assert!(app.video.active.lock().unwrap().contains_key(&42));
        Ok(())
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
            Arc::new(DummyDesktop::default()),
            make_config(addr_a, addr_b, fp_b.clone()),
            true,
            stop_a.clone(),
        );
        let app_b = App::new(
            fp_b.clone(),
            Arc::new(DummyDesktop::default()),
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

        // A stalled writer should recover without replacing a healthy session.
        let before_pause = app_a.peer_connection(&fp_b)?.stable_id();
        app_b.send_control(&fp_a, Control::TestHeartbeatPause { milliseconds: 2800 })?;
        tokio::time::sleep(Duration::from_millis(3200)).await;
        assert_eq!(app_a.peer_connection(&fp_b)?.stable_id(), before_pause);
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

        // macOS and Linux read text synchronously inside publish(). A nested block_on
        // here used to panic, leaving a stale peer entry on the receiving machine.
        use tunakvm_platform::services::{ClipboardOffer, ClipboardService, ClipboardSnapshot, ReadAt};
        struct EagerClipboard(tokio::sync::mpsc::Sender<Vec<u8>>);
        impl ClipboardService for EagerClipboard {
            fn publish(&self, offer: ClipboardOffer, reader: Arc<dyn ReadAt>) -> Result<()> {
                let data = reader.read_at(offer.formats[0].id, 0, 8)?;
                self.0.blocking_send(data)?;
                Ok(())
            }
            fn stop(&self) -> Result<()> { Ok(()) }
            fn clear_cache(&self) -> Result<()> { Ok(()) }
        }
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        assert!(app_b.clipboard.service.set(Arc::new(EagerClipboard(tx))).is_ok());
        let source = crate::modules::files::Source::snapshot(format!("{fp_a}-1000"), ClipboardSnapshot {
            roots: vec![],
            formats: vec![("CF_UNICODETEXT".into(), vec![65,0,0,0])],
        })?;
        let offer = source.offer.clone();
        *app_a.clipboard.source.lock().unwrap() = Some(Arc::new(source));
        app_a.send_control(&fp_b, Control::ClipboardOffer { offer })?;
        let data = tokio::time::timeout(Duration::from_secs(3), rx.recv()).await?;
        assert_eq!(data, Some(vec![65,0,0,0]));
        *app_a.clipboard.source.lock().unwrap() = None;
        assert!(app_b.is_peer_connected(&fp_a));

        // Test 1: Session preemption — open a fresh connection from A to B while old session is alive.
        let old_token_b = app_b.state.lock().unwrap().peers.get(&fp_a).unwrap().session_token;
        let fresh_conn = connect_device(&ep_a, addr_b).await?;
        let preempt_task = tokio::spawn(app_a.clone().connection(fresh_conn, true));
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut preempted = false;
        while Instant::now() < deadline {
            if let Some(p) = app_b.state.lock().unwrap().peers.get(&fp_a) {
                if p.session_token > old_token_b && p.live() {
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
