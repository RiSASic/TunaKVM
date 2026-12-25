//! Central membership is a source of direct QUIC pins, independent of session liveness.
use crate::{config::GroupServer, runtime::App};
use anyhow::{ensure, Context, Result};
use quinn::rustls::{
    self,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{pem::PemObject, CertificateDer, ServerName, UnixTime},
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::{Read, Write},
    net::{SocketAddr, TcpStream, ToSocketAddrs},
    sync::{Arc, Mutex},
    time::Duration,
};
use tunakvm_protocol::transport::fingerprint;

#[derive(Debug)]
struct Pin(String, rustls::crypto::WebPkiSupportedAlgorithms);
impl ServerCertVerifier for Pin {
    fn verify_server_cert(
        &self,
        cert: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if fingerprint(cert.as_ref()).eq_ignore_ascii_case(&self.0) {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General("group server pin mismatch".into()))
        }
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &rustls::DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS 1.3 required".into()))
    }
    fn verify_tls13_signature(
        &self,
        msg: &[u8],
        cert: &CertificateDer<'_>,
        sig: &rustls::DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(msg, cert, sig, &self.1)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.1.supported_schemes()
    }
}

async fn request(cfg: &GroupServer, method: &'static str, params: Value) -> Result<Value> {
    let addr = cfg.address.clone();
    let pin = cfg.fingerprint.clone();
    ensure!(
        pin.len() == 64 && pin.bytes().all(|c| c.is_ascii_hexdigit()),
        "trusted server fingerprint required"
    );
    tokio::task::spawn_blocking(move || -> Result<Value> {
        let timeout = Duration::from_secs(4);
        let mut socket = addr
            .to_socket_addrs()?
            .take(4)
            .find_map(|a| TcpStream::connect_timeout(&a, timeout).ok())
            .context("group server unreachable")?;
        socket.set_read_timeout(Some(timeout))?;
        socket.set_write_timeout(Some(timeout))?;
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let verifier = Pin(pin, provider.signature_verification_algorithms);
        let config = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(verifier))
            .with_no_client_auth();
        let mut tls = rustls::ClientConnection::new(Arc::new(config), "localhost".try_into()?)?;
        while tls.is_handshaking() {
            tls.complete_io(&mut socket)?;
        }
        let mut io = rustls::StreamOwned::new(tls, socket);
        let bytes = serde_json::to_vec(&json!({"id":1,"method":method,"params":params}))?;
        ensure!(bytes.len() <= 65536, "group request too large");
        io.write_all(&(bytes.len() as u32).to_be_bytes())?;
        io.write_all(&bytes)?;
        io.flush()?;
        let mut len = [0; 4];
        io.read_exact(&mut len)?;
        let len = u32::from_be_bytes(len) as usize;
        ensure!(len <= 4 * 1024 * 1024, "group response too large");
        let mut bytes = vec![0; len];
        io.read_exact(&mut bytes)?;
        let mut reply: Value = serde_json::from_slice(&bytes)?;
        ensure!(
            reply["id"] == 1 && reply["result"]["members"].is_array(),
            "group request rejected or awaiting approval"
        );
        Ok(reply["result"].take())
    })
    .await?
}

fn encode(cert: &[u8]) -> String {
    const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in cert.chunks(3) {
        let mut block = [0; 4];
        block[1..=chunk.len()].copy_from_slice(chunk);
        let bits = u32::from_be_bytes(block);
        for i in 0..4 {
            out.push(if i > chunk.len() {
                '='
            } else {
                ABC[((bits >> (18 - i * 6)) & 63) as usize] as char
            });
        }
    }
    out
}
#[derive(Clone, PartialEq)]
pub(crate) struct Route {
    pub device_name: Option<String>,
    pub online: bool,
    pub cert: Vec<u8>,
    pub permissions: Value,
    pub addresses: Vec<SocketAddr>,
}
fn routes(members: &[Value], local: &str) -> HashMap<String, Route> {
    let mut routes = HashMap::new();
    for m in members {
        if m["status"] != "approved" {
            continue;
        }
        let Some(encoded) = m["cert_der_b64"].as_str() else {
            continue;
        };
        if encoded.len() > 65536 || encoded.contains(['\r', '\n']) {
            continue;
        }
        let pem = format!("-----BEGIN CERTIFICATE-----\n{encoded}\n-----END CERTIFICATE-----\n");
        let Ok(cert) = CertificateDer::from_pem_slice(pem.as_bytes()) else {
            continue;
        };
        if rustls::RootCertStore::empty().add(cert.clone()).is_err() {
            continue;
        }
        let id = fingerprint(cert.as_ref());
        if id == local {
            continue;
        }
        let addresses = m["lan_addrs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str()?.parse::<SocketAddr>().ok())
            .filter(|a| {
                !a.ip().to_canonical().is_loopback()
                    && !a.ip().is_unspecified()
                    && !a.ip().is_multicast()
                    && a.port() != 0
            })
            .take(16)
            .collect();
        routes.insert(
            id,
            Route {
                device_name: m["device_name"].as_str().map(str::trim)
                    .filter(|name| !name.is_empty()).map(str::to_owned),
                online: m["online"].as_bool().unwrap_or(true),
                cert: cert.to_vec(),
                permissions: m["permissions"].clone(),
                addresses,
            },
        );
    }
    routes
}
#[derive(Default)]
pub(crate) struct Server {
    pub routes: Mutex<HashMap<String, Route>>,
    state: Mutex<State>,
    transaction: tokio::sync::Mutex<()>,
}
#[derive(Default)]
struct State {
    cfg: GroupServer,
    connected: bool,
    error: Option<String>,
    members: Vec<Value>,
}
impl Server {
    pub fn load(
        c: &crate::config::Config,
        platform: &dyn tunakvm_platform::traits::Desktop,
    ) -> Self {
        let mut state = State::default();
        let path = c.identity_dir.join("group-server.sealed");
        match std::fs::read(path) {
            Ok(data) => match platform
                .unprotect_secret(&data)
                .and_then(|bytes| Ok(serde_json::from_slice(&bytes)?))
            {
                Ok(cfg) => state.cfg = cfg,
                Err(_) => state.error = Some("cannot unlock group server session".into()),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                state.cfg = c.group_server.clone().unwrap_or_default()
            }
            Err(_) => state.error = Some("cannot read group server session".into()),
        }
        Self {
            state: Mutex::new(state),
            ..Default::default()
        }
    }
    fn config(&self) -> GroupServer {
        self.state.lock().unwrap().cfg.clone()
    }
    pub fn status(&self) -> Value {
        let s = self.state.lock().unwrap();
        let c = &s.cfg;
        json!({"configured":!c.address.is_empty(),"connected":s.connected,"server_addr":c.address,"server_fingerprint":c.fingerprint,"group_id":c.group_id,"group_name":c.group_name,"device_id":c.device_id,"online_count":s.members.iter().filter(|m|m["online"]==true).count(),"last_error":s.error,"members":s.members})
    }
}
impl App {
    // Existing pairings retain their local grants. A central approval alone
    // must not confer remote input, USB or file access.
    pub(crate) fn server_allows(&self, id: &str, grant: &str) -> bool {
        if !self.sharing.allows(id,grant) { return false; }
        if self
            .config
            .trusted_peers
            .iter()
            .any(|p| p.fingerprint == id)
        {
            return true;
        }
        let routes = self.server.routes.lock().unwrap();
        if grant != "local_only"
            && routes
                .get(id)
                .is_some_and(|route| route.permissions[grant] == true)
        {
            return true;
        }
        drop(routes);
        self.group
            .lock()
            .unwrap()
            .roster()
            .is_some_and(|r| r.members.iter().any(|m| m.device_id == id && !m.revoked))
    }
    fn save_server(&self, c: &GroupServer) -> Result<()> {
        let bytes = self.platform.protect_secret(&serde_json::to_vec(c)?)?;
        let dir = &self.config.identity_dir;
        let tmp = dir.join(format!(
            "{}.tmp",
            tunakvm_protocol::group::generate_group_id()?
        ));
        let mut opts = std::fs::OpenOptions::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.write(true).create_new(true).open(&tmp)?;
        let result = (|| -> Result<()> {
            f.write_all(&bytes)?;
            f.sync_all()?;
            drop(f);
            std::fs::rename(&tmp, dir.join("group-server.sealed"))?;
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(tmp);
        }
        result
    }
    fn lan_addrs(&self) -> Vec<String> {
        let addr = self.config.listen;
        if !addr.ip().is_unspecified() {
            return vec![addr.to_string()];
        }
        tunakvm_protocol::discovery::enumerate_lan_interfaces()
            .into_iter()
            .map(|i| format!("{}:{}", i.local_ip, addr.port()))
            .collect()
    }
    fn update_server(self: &Arc<Self>, cfg: GroupServer, reply: Value) -> Result<()> {
        let members = reply["members"].as_array().cloned().unwrap_or_default();
        let next = routes(&members, &self.node_id);
        let tightened: Vec<_> = self
            .server
            .routes
            .lock()
            .unwrap()
            .iter()
            .filter_map(|(id, old)| {
                let new = next.get(id)?;
                old.permissions
                    .as_object()?
                    .iter()
                    .any(|(k, v)| v == true && new.permissions[k] != true)
                    .then(|| id.clone())
            })
            .collect();
        let old = std::mem::replace(&mut *self.server.routes.lock().unwrap(), next);
        *self.server.state.lock().unwrap() = State {
            connected: cfg.enabled,
            cfg,
            members,
            error: None,
        };
        if old != *self.server.routes.lock().unwrap() {
            if let Err(e) = self.refresh_group_peers() {
                *self.server.routes.lock().unwrap() = old;
                return Err(e);
            }
            self.close_untrusted(old.keys());
            // End existing streams before applying narrower grants on reconnect.
            for id in tightened {
                if !self.server_allows(&id, "local_only") {
                    if let Ok(conn) = self.peer_connection(&id) {
                        conn.close(3u32.into(), b"group permissions reduced");
                    }
                }
            }
        }
        Ok(())
    }
    pub(crate) async fn server_change(self: &Arc<Self>, method: &str, p: Value) -> Result<Value> {
        let _guard = self.server.transaction.lock().await;
        let mut cfg = self.server.config();
        if method == "group.server.disconnect" {
            cfg.enabled = false;
            self.save_server(&cfg)?;
            self.update_server(cfg, Value::Null)?;
            return Ok(self.server.status());
        }
        let field = |k: &str| {
            p[k].as_str()
                .filter(|v| !v.is_empty())
                .with_context(|| format!("{k} required"))
        };
        let addr = field("server_addr")?;
        let pin = p["fingerprint"]
            .as_str()
            .unwrap_or(if cfg.address == addr {
                &cfg.fingerprint
            } else {
                ""
            })
            .to_ascii_lowercase();
        if !pin.eq_ignore_ascii_case(&cfg.fingerprint) {
            cfg.session_token.clear();
        }
        cfg.address = addr.into();
        cfg.fingerprint = pin;
        cfg.device_name = field("device_name")?.into();
        let cert = std::fs::read(self.config.identity_dir.join("device.der"))?;
        let key_path = self.config.identity_dir.join("group-server-key.sealed");
        let public = match std::fs::read(&key_path) {
            Ok(bytes) => {
                tunakvm_protocol::group::admin_public_key(&self.platform.unprotect_secret(&bytes)?)?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let (key, public) = tunakvm_protocol::group::generate_admin_signing_key()?;
                let mut opts = std::fs::OpenOptions::new();
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    opts.mode(0o600);
                }
                opts.write(true)
                    .create_new(true)
                    .open(key_path)?
                    .write_all(&self.platform.protect_secret(&key)?)?;
                hex::encode(public)
            }
            Err(e) => return Err(e.into()),
        };
        cfg.device_id = fingerprint(&hex::decode(&public)?);
        let params = json!({"device_id":cfg.device_id,"device_name":cfg.device_name,"platform":std::env::consts::OS,"pubkey_hex":public,"lan_addrs":self.lan_addrs(),"cert_der_b64":encode(&cert),"join_key":field("join_key")?,"group_name":p["group_name"],"session_token":cfg.session_token});
        let reply = request(&cfg, "group.join", params).await?;
        cfg.session_token = reply["session_token"]
            .as_str()
            .context("missing session")?
            .into();
        cfg.group_id = reply["group_id"]
            .as_str()
            .context("missing group id")?
            .into();
        cfg.group_name = reply["group_name"]
            .as_str()
            .context("missing group name")?
            .into();
        cfg.enabled = true;
        self.save_server(&cfg)?;
        self.update_server(cfg, reply)?;
        Ok(self.server.status())
    }
    pub(crate) async fn server_loop(self: Arc<Self>) {
        let mut stop = self.shutdown.subscribe();
        let mut tick = tokio::time::interval(Duration::from_secs(5));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {_=stop.changed()=>break,_=tick.tick()=>{}}
            let _guard = self.server.transaction.lock().await;
            let cfg = self.server.config();
            if !cfg.enabled || cfg.session_token.is_empty() {
                continue;
            }
            let params = json!({"session_token":cfg.session_token,"lan_addrs":self.lan_addrs()});
            if let Err(e) = request(&cfg, "group.heartbeat", params)
                .await
                .and_then(|v| self.update_server(cfg, v))
            {
                // An offline coordinator is not a revocation notice.
                let mut state = self.server.state.lock().unwrap();
                state.connected = false;
                state.error = Some(e.to_string());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_approved_remote_certificates_provide_routes() -> Result<()> {
        let (cert, _) = tunakvm_protocol::transport::generate_identity()?;
        let id = fingerprint(&cert);
        let mut member = json!({"device_id":"central-id","device_name":"Studio","online":true,"status":"pending","cert_der_b64":encode(&cert),
            "lan_addrs":["192.168.1.103:24872","127.0.0.1:24872","bad"]});
        assert!(routes(&[member.clone()], "local").is_empty());
        member["status"] = json!("approved");
        assert!(routes(&[member.clone()], &id).is_empty());
        let map = routes(&[member.clone()], "local");
        assert_eq!(map[&id].cert, cert);
        assert_eq!(map[&id].device_name.as_deref(), Some("Studio"));
        assert!(map[&id].online);
        assert_eq!(
            map[&id].addresses,
            vec!["192.168.1.103:24872".parse::<SocketAddr>()?]
        );
        member["cert_der_b64"] = json!("invalid");
        assert!(routes(&[member], "local").is_empty());
        Ok(())
    }
}
