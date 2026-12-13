mod cli;
mod net;
mod relay;
mod store;
#[cfg(test)]
mod tests;
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use store::*;

#[derive(Serialize, Deserialize)]
struct State {
    groups: Vec<Group>,
}
#[derive(Serialize, Deserialize)]
struct Group {
    group_id: String,
    group_name: String,
    salt: String,
    join_key_hash: String,
    require_approval: bool,
    created_at: u64,
    key_version: u64,
    devices: Vec<Device>,
}
#[derive(Serialize, Deserialize)]
struct Device {
    token_hash: String,
    #[serde(flatten)]
    info: Member,
}
#[derive(Serialize, Deserialize)]
struct Member {
    device_id: String,
    device_name: String,
    platform: String,
    ed25519_pubkey_hex: String,
    cert_der_b64: Option<String>,
    status: Status,
    permissions: Permissions,
    lan_addrs: Vec<String>,
    observed_addr: Option<String>,
    last_seen_unix: u64,
    online: bool,
    active_path: String,
}
#[derive(Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Status {
    Approved,
    Pending,
    Revoked,
}
#[derive(Serialize, Deserialize, Default, Clone, Copy, PartialEq, Eq)]
struct Permissions {
    allow_input: bool,
    allow_video: bool,
    allow_audio: bool,
    allow_file: bool,
    allow_pen: bool,
    allow_annotate: bool,
}
impl Permissions {
    fn member_default() -> Self {
        Self {
            allow_input: true,
            allow_video: true,
            allow_audio: true,
            allow_file: true,
            allow_pen: true,
            allow_annotate: true,
        }
    }
    fn is_all_false(&self) -> bool {
        !self.allow_input
            && !self.allow_video
            && !self.allow_audio
            && !self.allow_file
            && !self.allow_pen
            && !self.allow_annotate
    }
}
fn field<'a>(p: &'a Value, k: &str) -> Result<&'a str> {
    p[k].as_str()
        .filter(|s| !s.is_empty())
        .with_context(|| format!("missing {k}"))
}
fn addresses(p: &Value) -> Result<Vec<String>> {
    if p["lan_addrs"].is_null() {
        return Ok(vec![]);
    }
    serde_json::from_value(p["lan_addrs"].clone()).context("invalid addresses")
}
impl Group {
    fn hash(&self, key: &str) -> String {
        blake3::hash(format!("{}{key}", self.salt).as_bytes())
            .to_hex()
            .to_string()
    }
    fn rotate(&mut self) -> Result<Value> {
        let key = format!("TKGRP-{}", random()?);
        self.salt = random()?;
        self.join_key_hash = self.hash(&key);
        self.key_version += 1;
        Ok(
            json!({"group_id":self.group_id,"group_name":self.group_name,"join_key":key,"key_version":self.key_version}),
        )
    }
    fn members(&self, admin: bool) -> Vec<&Member> {
        self.devices
            .iter()
            .map(|d| &d.info)
            .filter(|d| admin || d.status == Status::Approved)
            .collect()
    }
    fn approved(&self, id: &str) -> Result<&Member> {
        self.members(false)
            .into_iter()
            .find(|m| m.device_id == id)
            .context("device unavailable")
    }
    fn join(&mut self, p: &Value, peer: &str, time: u64, fp: &str) -> Result<Value> {
        let id = field(p, "device_id")?;
        let key = hex::decode(field(p, "pubkey_hex")?).context("invalid public key")?;
        ensure!(key.len() == 32 && digest(&key) == id, "invalid device id");
        let index = self.devices.iter().position(|d| d.info.device_id == id);
        // A shared group key cannot take over an existing identity.
        if let Some(i) = index {
            let d = &self.devices[i];
            ensure!(
                d.info.status != Status::Revoked
                    && digest(field(p, "session_token")?) == d.token_hash,
                "access denied"
            );
        }
        let token = random()?;
        let info = Member {
            device_id: id.into(),
            device_name: field(p, "device_name")?.into(),
            platform: field(p, "platform")?.into(),
            ed25519_pubkey_hex: hex::encode(key),
            cert_der_b64: p["cert_der_b64"].as_str().map(String::from),
            status: if self.require_approval {
                Status::Pending
            } else {
                Status::Approved
            },
            permissions: if self.require_approval {
                Default::default()
            } else {
                Permissions::member_default()
            },
            lan_addrs: addresses(p)?,
            observed_addr: Some(peer.into()),
            last_seen_unix: time,
            online: !self.require_approval,
            active_path: "offline".into(),
        };
        let mut d = Device {
            info,
            token_hash: digest(&token),
        };
        let i = if let Some(i) = index {
            std::mem::swap(&mut d.info.status, &mut self.devices[i].info.status);
            std::mem::swap(
                &mut d.info.permissions,
                &mut self.devices[i].info.permissions,
            );
            d.info.online = d.info.status == Status::Approved;
            self.devices[i] = d;
            i
        } else {
            self.devices.push(d);
            self.devices.len() - 1
        };
        let status = &self.devices[i].info.status;
        let members = if *status == Status::Approved {
            self.members(false)
        } else {
            vec![]
        };
        Ok(json!({
            "status": status,
            "group_id": self.group_id,
            "group_name": self.group_name,
            "server_fingerprint": fp,
            "session_token": token,
            "members": members
        }))
    }
}
impl Server {
    fn rpc(&self, method: &str, p: &Value, peer: &str) -> Result<Value> {
        let admin = p["admin_token"].as_str() == Some(&self.admin);
        let write = method == "group.join"
            || method == "group.heartbeat"
            || method.starts_with("admin.") && method != "admin.group.list";
        self.transaction(write, |state| self.dispatch(state, method, p, peer, admin))
    }
    fn dispatch(
        &self,
        state: &mut State,
        method: &str,
        p: &Value,
        peer: &str,
        admin: bool,
    ) -> Result<Value> {
        let time = now();
        let groups = &mut state.groups;
        for d in groups.iter_mut().flat_map(|g| &mut g.devices) {
            let m = &mut d.info;
            m.online = m.status == Status::Approved && time.saturating_sub(m.last_seen_unix) < 15;
            if !m.online {
                m.active_path = "offline".into();
            }
        }
        if method == "group.join" {
            let key = field(p, "join_key")?;
            let g = groups
                .iter_mut()
                .find(|g| {
                    g.hash(key) == g.join_key_hash
                        && p["group_name"].as_str().is_none_or(|n| n == g.group_name)
                })
                .context("access denied")?;
            return g.join(p, peer, time, &self.fingerprint);
        }
        if method == "server.health" {
            if !admin {
                session(groups, p)?;
            }
            let online = groups
                .iter()
                .flat_map(|g| &g.devices)
                .filter(|d| d.info.online)
                .count();
            return Ok(json!({
                "ok": true,
                "version": env!("CARGO_PKG_VERSION"),
                "server_fingerprint": self.fingerprint,
                "uptime_secs": self.started.elapsed().as_secs(),
                "group_count": groups.len(),
                "online_devices": online
            }));
        }
        if method.starts_with("admin.") || admin && method == "group.members" {
            ensure!(admin, "access denied");
            match method {
                "admin.group.create" => {
                    let mut g = Group {
                        group_id: random()?,
                        group_name: field(p, "group_name")?.into(),
                        salt: String::new(),
                        join_key_hash: String::new(),
                        require_approval: p["require_approval"]
                            .as_bool()
                            .context("expected require_approval")?,
                        created_at: time,
                        key_version: 0,
                        devices: vec![],
                    };
                    let result = g.rotate()?;
                    groups.push(g);
                    return Ok(result);
                }
                "admin.group.list" => {
                    return Ok(json!(groups
                        .iter()
                        .map(|g| json!({
                            "group_id": g.group_id,
                            "group_name": g.group_name,
                            "require_approval": g.require_approval,
                            "created_at": g.created_at,
                            "key_version": g.key_version
                        }))
                        .collect::<Vec<_>>()))
                }
                "group.members" if p["group_id"].is_null() => {
                    return Ok(
                        json!({"groups":groups.iter().map(|g|json!({"group_id":g.group_id,"members":g.members(true)})).collect::<Vec<_>>()}),
                    )
                }
                _ => {}
            }
            let id = field(p, "group_id")?;
            let g = groups
                .iter_mut()
                .find(|g| g.group_id == id)
                .context("unknown group")?;
            match method {
                "admin.group.rotate_key" => return g.rotate(),
                "group.members" => return Ok(json!({"members":g.members(true)})),
                _ => {}
            }
            let id = field(p, "device_id")?;
            let i = g
                .devices
                .iter()
                .position(|d| d.info.device_id == id)
                .context("unknown device")?;
            let m = &mut g.devices[i].info;
            match method {
                "admin.member.approve" if m.status == Status::Pending => {
                    m.status = Status::Approved;
                    if m.permissions.is_all_false() {
                        m.permissions = Permissions::member_default();
                    }
                    m.online = time.saturating_sub(m.last_seen_unix) < 15;
                }
                "admin.member.reject" if m.status == Status::Pending => {
                    g.devices.remove(i);
                }
                "admin.member.revoke" => {
                    m.status = Status::Revoked;
                    m.online = false;
                    m.active_path = "offline".into();
                }
                "admin.member.set_permissions" => {
                    m.permissions = serde_json::from_value(p["permissions"].clone())
                        .context("invalid permissions")?
                }
                _ => bail!("invalid admin operation"),
            }
            return Ok(json!({"ok":true}));
        }
        let (g, i) = session(groups, p)?;
        ensure!(
            p["group_id"].is_null() || p["group_id"] == g.group_id,
            "access denied"
        );
        let m = &mut g.devices[i].info;
        match method {
            "group.heartbeat" => {
                if let Some(path) = p["active_path"].as_str() {
                    ensure!(
                        matches!(path, "lan" | "p2p" | "relay" | "offline"),
                        "invalid path"
                    );
                    m.active_path = path.into();
                }
                m.lan_addrs = addresses(p)?;
                m.last_seen_unix = time;
                m.online = true;
                m.observed_addr = Some(peer.into());
                Ok(json!({"ok":true,"server_time":time,"members":g.members(false)}))
            }
            "group.members" => Ok(json!({"members":g.members(false)})),
            "session.coordinate" => {
                let from = m.device_id.clone();
                let target = field(p, "target_device_id")?;
                ensure!(from != target, "same device");
                let to = g.approved(target)?;
                let (id, token) = self
                    .tickets
                    .issue(g.group_id.clone(), from, target.into())?;
                Ok(json!({
                    "target_device_id": target,
                    "target_lan_addrs": to.lan_addrs,
                    "target_observed_addr": to.observed_addr,
                    "relay_addr": self.relay_addr,
                    "relay_token": token,
                    "session_id": id,
                    "path_priority": ["lan",
                    "p2p",
                    "relay"]
                }))
            }
            _ => bail!("unknown method"),
        }
    }
}
fn session<'a>(groups: &'a mut [Group], p: &Value) -> Result<(&'a mut Group, usize)> {
    let hash = digest(field(p, "session_token")?);
    for g in groups {
        if let Some(i) = g
            .devices
            .iter()
            .position(|d| d.token_hash == hash && d.info.status == Status::Approved)
        {
            return Ok((g, i));
        }
    }
    bail!("access denied")
}
#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .init();
    cli::run().await
}
