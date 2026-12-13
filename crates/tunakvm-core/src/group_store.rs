//! Persistent TunaKVM Device Group manager with platform-protected admin signing key
//! and dynamic peer certificate materialization.
use crate::config::Peer;
use anyhow::{bail, ensure, Context, Result};
use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
};
use tunakvm_protocol::group::{
    accept_updated_roster, generate_admin_signing_key, generate_group_id, sign_membership,
    sign_roster, verify_roster, DevicePermissions, GroupMember, GroupRole, GroupRoster,
};

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct JoinRequest {
    pub device_id: String,
    pub alias: String,
    pub platform: String,
    pub device_certificate_hex: String,
    #[serde(default)]
    pub endpoints: Vec<String>,
}

pub struct GroupManager {
    pending: Vec<JoinRequest>,
    identity_dir: PathBuf,
    roster: Option<GroupRoster>,
}

impl GroupManager {
    pub fn load(identity_dir: &Path) -> Self {
        let roster_path = identity_dir.join("group_roster.json");
        let roster = std::fs::read_to_string(&roster_path)
            .ok()
            .and_then(|s| serde_json::from_str::<GroupRoster>(&s).ok())
            .filter(|r| verify_roster(r).is_ok());
        Self {
            pending: vec![],
            identity_dir: identity_dir.to_path_buf(),
            roster,
        }
    }

    pub fn roster(&self) -> Option<&GroupRoster> {
        self.roster.as_ref()
    }

    fn roster_path(&self) -> PathBuf {
        self.identity_dir.join("group_roster.json")
    }

    fn admin_key_path(&self) -> PathBuf {
        if let Some(r) = self.roster().filter(|r| !r.admin_rotations.is_empty()) {
            return self.rotated_key_path(&r.admin_signing_pubkey_hex);
        }
        self.identity_dir.join("group_admin.key.sealed")
    }

    fn rotated_key_path(&self, public: &str) -> PathBuf {
        self.identity_dir
            .join(format!("group_admin.{public}.key.sealed"))
    }

    fn group_peers_dir(&self) -> PathBuf {
        self.identity_dir.join("group_peers")
    }

    pub fn has_admin_key(&self) -> bool {
        self.admin_key_path().is_file()
    }

    fn save_roster(&self) -> Result<()> {
        std::fs::create_dir_all(&self.identity_dir)?;
        if let Some(roster) = &self.roster {
            let bytes = serde_json::to_vec_pretty(roster)?;
            let tmp = self.roster_path().with_extension("json.tmp");
            use std::io::Write;
            let mut file = std::fs::File::create(&tmp)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&tmp, self.roster_path())?;
        } else {
            let _ = std::fs::remove_file(self.roster_path());
        }
        Ok(())
    }

    fn commit_roster(&mut self, next: &GroupRoster) -> Result<()> {
        let previous = self.roster.replace(next.clone());
        if let Err(err) = self.save_roster() {
            self.roster = previous;
            return Err(err);
        }
        Ok(())
    }

    fn write_sealed_admin_key(
        &self,
        platform: &dyn tunakvm_platform::traits::Desktop,
        path: &Path,
        pkcs8: &[u8],
    ) -> Result<()> {
        std::fs::create_dir_all(&self.identity_dir)?;
        let sealed = platform.protect_secret(pkcs8)?;
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        use std::io::Write;
        let mut f = opts.open(path)?;
        f.write_all(&sealed)?;
        f.sync_all()?;
        Ok(())
    }

    fn read_admin_key(&self, platform: &dyn tunakvm_platform::traits::Desktop) -> Result<Vec<u8>> {
        let sealed = std::fs::read(self.admin_key_path())
            .context("this device does not hold the group admin signing key")?;
        let key = platform.unprotect_secret(&sealed)?;
        let roster = self.roster().context("no active group")?;
        ensure!(
            tunakvm_protocol::group::admin_public_key(&key)? == roster.admin_signing_pubkey_hex,
            "wrong admin key"
        );
        Ok(key)
    }

    pub fn rotate_key(
        &mut self,
        desktop: &dyn tunakvm_platform::traits::Desktop,
        local: &str,
    ) -> Result<GroupRoster> {
        let old = self.read_admin_key(desktop)?;
        let mut next = self.roster().context("no active group")?.clone();
        ensure!(
            next.admin_device_id == local,
            "only the group admin can rotate keys"
        );
        let (key, public) = generate_admin_signing_key()?;
        next.roster_version = next
            .roster_version
            .checked_add(1)
            .context("version exhausted")?;
        tunakvm_protocol::group::authorize_rotation(&old, &mut next, &public)?;
        for m in &mut next.members {
            if !m.revoked && !next.revoked_device_ids.contains(&m.device_id) {
                m.membership = sign_membership(
                    &key,
                    next.group_id.clone(),
                    &hex::decode(&m.device_certificate_hex)?,
                    m.role,
                    m.permissions.clone(),
                    local.into(),
                )?;
            }
        }
        sign_roster(&key, &mut next)?;
        let next = accept_updated_roster(self.roster(), next)?;
        // The roster rename commits the switch to the new key file.
        let previous = self.admin_key_path();
        let path = self.rotated_key_path(&next.admin_signing_pubkey_hex);
        self.write_sealed_admin_key(desktop, &path, &key)?;
        if let Err(err) = self.commit_roster(&next) {
            let _ = std::fs::remove_file(path);
            return Err(err);
        }
        if let Err(err) = std::fs::remove_file(previous) {
            tracing::warn!(%err, "could not retire previous sealed key");
        }
        Ok(next)
    }

    pub fn pending_requests(&self) -> &[JoinRequest] {
        &self.pending
    }

    pub fn request_join(&mut self, req: JoinRequest) -> Result<()> {
        let roster = self.roster().context("no active group")?;
        ensure!(self.has_admin_key(), "submit request to the group admin");
        let cert = hex::decode(&req.device_certificate_hex)?;
        ensure!(
            !cert.is_empty() && tunakvm_protocol::transport::fingerprint(&cert) == req.device_id,
            "certificate identity mismatch"
        );
        ensure!(
            !roster
                .members
                .iter()
                .any(|m| m.device_id == req.device_id && !m.revoked),
            "already a member"
        );
        ensure!(
            !self.pending.iter().any(|p| p.device_id == req.device_id),
            "request already pending"
        );
        self.pending.push(req);
        Ok(())
    }

    pub fn approve_join(
        &mut self,
        desktop: &dyn tunakvm_platform::traits::Desktop,
        local: &str,
        id: &str,
        approve: bool,
        role: GroupRole,
        permissions: DevicePermissions,
    ) -> Result<Option<GroupRoster>> {
        ensure!(
            self.roster().is_some_and(|r| r.admin_device_id == local),
            "admin required"
        );
        let index = self
            .pending
            .iter()
            .position(|p| p.device_id == id)
            .context("no pending request")?;
        if !approve {
            self.read_admin_key(desktop)?;
            self.pending.remove(index);
            return Ok(None);
        }
        let req = self.pending[index].clone();
        self.enroll_member(
            desktop,
            local,
            req.alias,
            req.platform,
            &hex::decode(req.device_certificate_hex)?,
            req.endpoints,
            role,
            permissions,
        )
        .map(Some)
    }

    /// Creates a new TunaKVM Device Group with this device as the Group Admin.
    pub fn create_group(
        &mut self,
        platform: &dyn tunakvm_platform::traits::Desktop,
        group_name: String,
        local_alias: String,
        local_cert_der: &[u8],
        local_endpoints: Vec<String>,
    ) -> Result<GroupRoster> {
        ensure!(!group_name.trim().is_empty(), "group_name cannot be empty");
        let (pkcs8, pubkey) = generate_admin_signing_key()?;
        self.write_sealed_admin_key(
            platform,
            &self.identity_dir.join("group_admin.key.sealed"),
            &pkcs8,
        )?;
        self.pending.clear();
        let group_id = generate_group_id()?;
        let device_id = tunakvm_protocol::transport::fingerprint(local_cert_der);
        let perms = DevicePermissions::admin_default();
        let cred = sign_membership(
            &pkcs8,
            group_id.clone(),
            local_cert_der,
            GroupRole::Admin,
            perms.clone(),
            device_id.clone(),
        )?;
        let mut roster = GroupRoster {
            group_id,
            group_name: group_name.trim().to_string(),
            roster_version: 1,
            admin_device_id: device_id.clone(),
            admin_signing_pubkey_hex: hex::encode(&pubkey),
            members: vec![GroupMember {
                device_id: device_id.clone(),
                alias: if local_alias.trim().is_empty() {
                    std::env::var("COMPUTERNAME")
                        .or_else(|_| std::env::var("HOSTNAME"))
                        .unwrap_or_else(|_| "Admin".into())
                } else {
                    local_alias.trim().to_string()
                },
                platform: std::env::consts::OS.into(),
                device_certificate_hex: hex::encode(local_cert_der),
                role: GroupRole::Admin,
                permissions: perms,
                endpoints: local_endpoints,
                membership: cred,
                revoked: false,
            }],
            revoked_device_ids: Vec::new(),
            admin_rotations: vec![],
            roster_signature_hex: String::new(),
        };
        sign_roster(&pkcs8, &mut roster)?;
        verify_roster(&roster)?;
        self.roster = Some(roster.clone());
        self.save_roster()?;
        Ok(roster)
    }

    /// Approves and enrolls a SPAKE2-paired device into the group, issuing a signed credential
    /// and advancing `roster_version`. Requires this device to hold admin signing authority.
    pub fn enroll_member(
        &mut self,
        desktop: &dyn tunakvm_platform::traits::Desktop,
        issuer_device_id: &str,
        alias: String,
        platform: String,
        cert_der: &[u8],
        endpoints: Vec<String>,
        role: GroupRole,
        permissions: DevicePermissions,
    ) -> Result<GroupRoster> {
        let pkcs8 = self.read_admin_key(desktop)?;
        let mut roster = self
            .roster
            .clone()
            .context("no active device group on this device")?;
        let device_id = tunakvm_protocol::transport::fingerprint(cert_der);
        let cred = sign_membership(
            &pkcs8,
            roster.group_id.clone(),
            cert_der,
            role,
            permissions.clone(),
            issuer_device_id.to_string(),
        )?;
        roster.revoked_device_ids.retain(|id| id != &device_id);
        roster.members.retain(|m| m.device_id != device_id);
        roster.members.push(GroupMember {
            device_id: device_id.clone(),
            alias,
            platform,
            device_certificate_hex: hex::encode(cert_der),
            role,
            permissions,
            endpoints,
            membership: cred,
            revoked: false,
        });
        roster.roster_version = roster
            .roster_version
            .checked_add(1)
            .context("version exhausted")?;
        sign_roster(&pkcs8, &mut roster)?;
        verify_roster(&roster)?;
        self.commit_roster(&roster)?;
        self.pending.retain(|p| p.device_id != device_id);
        self.materialize_peer_certs()?;
        Ok(roster)
    }

    /// Removes and revokes a member from the group.
    pub fn remove_member(
        &mut self,
        desktop: &dyn tunakvm_platform::traits::Desktop,
        device_id: &str,
    ) -> Result<GroupRoster> {
        let pkcs8 = self.read_admin_key(desktop)?;
        let roster = self
            .roster
            .as_mut()
            .context("no active device group on this device")?;
        if roster.admin_device_id == device_id {
            bail!("cannot remove the group admin directly; use group.leave");
        }
        roster.members.retain(|m| m.device_id != device_id);
        if !roster.revoked_device_ids.iter().any(|x| x == device_id) {
            roster.revoked_device_ids.push(device_id.to_string());
        }
        roster.roster_version += 1;
        sign_roster(&pkcs8, roster)?;
        verify_roster(roster)?;
        let out = roster.clone();
        self.save_roster()?;
        let _ = std::fs::remove_file(self.group_peers_dir().join(format!("{device_id}.der")));
        Ok(out)
    }

    /// Updates a member's role and device-level permissions (including invite permission).
    pub fn update_permissions(
        &mut self,
        desktop: &dyn tunakvm_platform::traits::Desktop,
        issuer_device_id: &str,
        device_id: &str,
        role: GroupRole,
        permissions: DevicePermissions,
    ) -> Result<GroupRoster> {
        let pkcs8 = self.read_admin_key(desktop)?;
        let roster = self
            .roster
            .as_mut()
            .context("no active device group on this device")?;
        let member = roster
            .members
            .iter_mut()
            .find(|m| m.device_id == device_id)
            .context("member not found in group")?;
        let cert_der = hex::decode(&member.device_certificate_hex)?;
        let cred = sign_membership(
            &pkcs8,
            roster.group_id.clone(),
            &cert_der,
            role,
            permissions.clone(),
            issuer_device_id.to_string(),
        )?;
        member.role = role;
        member.permissions = permissions;
        member.membership = cred;
        roster.roster_version += 1;
        sign_roster(&pkcs8, roster)?;
        verify_roster(roster)?;
        let out = roster.clone();
        self.save_roster()?;
        Ok(out)
    }

    /// Imports a signed roster received from an authenticated group member.
    pub fn import_roster(&mut self, incoming: GroupRoster) -> Result<GroupRoster> {
        let accepted = accept_updated_roster(self.roster.as_ref(), incoming)?;
        self.commit_roster(&accepted)?;
        self.pending.retain(|p| {
            !accepted
                .members
                .iter()
                .any(|m| !m.revoked && m.device_id == p.device_id)
        });
        self.materialize_peer_certs()?;
        Ok(accepted)
    }

    /// Leaves the current device group on this device and removes materialized group peer certs.
    pub fn leave_group(&mut self) -> Result<()> {
        let key = self.admin_key_path();
        self.pending.clear();
        self.roster = None;
        self.save_roster()?;
        let _ = std::fs::remove_file(key);
        let _ = std::fs::remove_dir_all(self.group_peers_dir());
        Ok(())
    }

    /// Materializes every non-revoked member's DER certificate to `identity_dir/group_peers/<id>.der`.
    pub fn materialize_peer_certs(&self) -> Result<()> {
        let Some(roster) = &self.roster else {
            return Ok(());
        };
        let dir = self.group_peers_dir();
        std::fs::create_dir_all(&dir)?;
        for m in &roster.members {
            if m.revoked || roster.revoked_device_ids.contains(&m.device_id) {
                continue;
            }
            if let Ok(bytes) = hex::decode(&m.device_certificate_hex) {
                let path = dir.join(format!("{}.der", m.device_id));
                let _ = std::fs::write(&path, &bytes);
            }
        }
        Ok(())
    }

    /// Returns dynamic `Peer` entries for all other active group members so the runtime can
    /// establish direct peer-to-peer QUIC connections without restarting the daemon.
    pub fn peer_entries(&self, self_node_id: &str) -> Vec<Peer> {
        let Some(roster) = &self.roster else {
            return Vec::new();
        };
        let dir = self.group_peers_dir();
        let mut peers = Vec::new();
        for m in &roster.members {
            if m.device_id == self_node_id
                || m.revoked
                || roster.revoked_device_ids.contains(&m.device_id)
            {
                continue;
            }
            let addr: SocketAddr = m
                .endpoints
                .iter()
                .find_map(|ep| ep.parse::<SocketAddr>().ok())
                .unwrap_or_else(|| "127.0.0.1:24872".parse().unwrap());
            let cert_path = dir.join(format!("{}.der", m.device_id));
            peers.push(Peer {
                address: addr,
                fingerprint: m.device_id.clone(),
                certificate: cert_path,
                connect: !m.endpoints.is_empty(),
            });
        }
        peers
    }

    /// Returns DER certificate bytes for all non-revoked group members (excluding self).
    pub fn trusted_cert_bytes(&self, self_node_id: &str) -> Vec<Vec<u8>> {
        let Some(roster) = &self.roster else {
            return Vec::new();
        };
        roster
            .members
            .iter()
            .filter(|m| {
                m.device_id != self_node_id
                    && !m.revoked
                    && !roster.revoked_device_ids.contains(&m.device_id)
            })
            .filter_map(|m| hex::decode(&m.device_certificate_hex).ok())
            .collect()
    }
}
