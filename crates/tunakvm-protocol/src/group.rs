//! Decentralized TunaKVM Device Group protocol and cryptographic membership credentials.
//!
//! Security model:
//! - Every device retains its own independent mTLS certificate and private key.
//! - The Group Admin holds an Ed25519 signing keypair (stored locally in platform secure storage)
//!   and NEVER distributes its private signing key to other members.
//! - New devices MUST first complete SPAKE2 pairing with an existing authorized group member;
//!   knowing a GroupID alone can never grant membership.
//! - Once approved, the new device receives a signed `MembershipCredential` and signed `GroupRoster`,
//!   allowing it to verify other members' certificates and establish direct peer-to-peer QUIC links
//!   without any central relay server.
use anyhow::{bail, ensure, Context, Result};
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair, UnparsedPublicKey, ED25519};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupRole {
    Admin,
    Member,
    Restricted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevicePermissions {
    #[serde(default)]
    pub can_invite: bool,
    #[serde(default = "default_true")]
    pub allow_input: bool,
    #[serde(default = "default_true")]
    pub allow_display: bool,
    #[serde(default = "default_true")]
    pub allow_clipboard: bool,
    #[serde(default = "default_true")]
    pub allow_audio: bool,
    #[serde(default = "default_true")]
    pub allow_files: bool,
}

fn default_true() -> bool {
    true
}

impl DevicePermissions {
    pub fn admin_default() -> Self {
        Self {
            can_invite: true,
            allow_input: true,
            allow_display: true,
            allow_clipboard: true,
            allow_audio: true,
            allow_files: true,
        }
    }

    pub fn member_default() -> Self {
        Self {
            can_invite: false,
            allow_input: true,
            allow_display: true,
            allow_clipboard: true,
            allow_audio: true,
            allow_files: true,
        }
    }

    pub fn restricted_default() -> Self {
        Self {
            can_invite: false,
            allow_input: false,
            allow_display: true,
            allow_clipboard: false,
            allow_audio: false,
            allow_files: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MembershipCredential {
    pub group_id: String,
    pub device_id: String,
    pub device_certificate_hex: String,
    pub role: GroupRole,
    pub permissions: DevicePermissions,
    pub issued_at_unix: u64,
    pub issuer_device_id: String,
    pub signature_hex: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupMember {
    pub device_id: String,
    pub alias: String,
    pub platform: String,
    pub device_certificate_hex: String,
    pub role: GroupRole,
    pub permissions: DevicePermissions,
    pub endpoints: Vec<String>,
    pub membership: MembershipCredential,
    #[serde(default)]
    pub revoked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupRoster {
    pub group_id: String,
    pub group_name: String,
    pub roster_version: u64,
    pub admin_device_id: String,
    pub admin_signing_pubkey_hex: String,
    pub members: Vec<GroupMember>,
    #[serde(default)]
    pub revoked_device_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub admin_rotations: Vec<AdminRotation>,
    pub roster_signature_hex: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminRotation {
    pub version: u64,
    pub public_key_hex: String,
    pub previous_admin_signature_hex: String,
}

impl AdminRotation {
    fn message(&self, group: &str) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&(
            "tunakvm-admin-rotation/v1",
            group,
            self.version,
            &self.public_key_hex,
        ))?)
    }
}

pub fn admin_public_key(key: &[u8]) -> Result<String> {
    let pair = Ed25519KeyPair::from_pkcs8(key)
        .map_err(|_| anyhow::anyhow!("invalid admin signing key"))?;
    Ok(hex::encode(pair.public_key().as_ref()))
}

pub fn authorize_rotation(
    old_key: &[u8],
    roster: &mut GroupRoster,
    new_public: &[u8],
) -> Result<()> {
    let pair = Ed25519KeyPair::from_pkcs8(old_key)
        .map_err(|_| anyhow::anyhow!("invalid admin signing key"))?;
    ensure!(
        hex::encode(pair.public_key().as_ref()) == roster.admin_signing_pubkey_hex,
        "wrong admin key"
    );
    let mut proof = AdminRotation {
        version: roster.roster_version,
        public_key_hex: hex::encode(new_public),
        previous_admin_signature_hex: String::new(),
    };
    proof.previous_admin_signature_hex =
        hex::encode(pair.sign(&proof.message(&roster.group_id)?).as_ref());
    roster.admin_rotations.push(proof);
    Ok(())
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn generate_group_id() -> Result<String> {
    use ring::rand::SecureRandom;
    let mut bytes = [0u8; 16];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| anyhow::anyhow!("failed to generate random group id"))?;
    Ok(format!("grp-{}", hex::encode(bytes)))
}

/// Generates an Ed25519 admin signing keypair: returns (pkcs8_private_bytes, raw_public_key_bytes).
pub fn generate_admin_signing_key() -> Result<(Vec<u8>, Vec<u8>)> {
    let rng = SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng)
        .map_err(|_| anyhow::anyhow!("Ed25519 key generation failed"))?;
    let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref())
        .map_err(|_| anyhow::anyhow!("Ed25519 key parse failed"))?;
    Ok((pkcs8.as_ref().to_vec(), kp.public_key().as_ref().to_vec()))
}

fn membership_signing_bytes(cred: &MembershipCredential) -> Result<Vec<u8>> {
    let canonical = serde_json::json!({
        "domain": "tunakvm-group-membership/v1",
        "group_id": cred.group_id,
        "device_id": cred.device_id,
        "device_certificate_hex": cred.device_certificate_hex,
        "role": cred.role,
        "permissions": cred.permissions,
        "issued_at_unix": cred.issued_at_unix,
        "issuer_device_id": cred.issuer_device_id,
    });
    Ok(serde_json::to_vec(&canonical)?)
}

fn roster_signing_bytes(roster: &GroupRoster) -> Result<Vec<u8>> {
    let mut canonical = serde_json::json!({
        "domain": "tunakvm-group-roster/v1",
        "group_id": roster.group_id,
        "group_name": roster.group_name,
        "roster_version": roster.roster_version,
        "admin_device_id": roster.admin_device_id,
        "admin_signing_pubkey_hex": roster.admin_signing_pubkey_hex,
        "members": roster.members,
        "revoked_device_ids": roster.revoked_device_ids,
    });
    // Keep the exact v1 signing payload until the first rotation.
    if !roster.admin_rotations.is_empty() {
        canonical["admin_rotations"] = serde_json::to_value(&roster.admin_rotations)?;
    }
    Ok(serde_json::to_vec(&canonical)?)
}

pub fn sign_membership(
    admin_pkcs8: &[u8],
    group_id: String,
    device_cert_der: &[u8],
    role: GroupRole,
    permissions: DevicePermissions,
    issuer_device_id: String,
) -> Result<MembershipCredential> {
    let kp = Ed25519KeyPair::from_pkcs8(admin_pkcs8)
        .map_err(|_| anyhow::anyhow!("invalid admin signing key"))?;
    let device_id = super::transport::fingerprint(device_cert_der);
    let mut cred = MembershipCredential {
        group_id,
        device_id,
        device_certificate_hex: hex::encode(device_cert_der),
        role,
        permissions,
        issued_at_unix: now_unix(),
        issuer_device_id,
        signature_hex: String::new(),
    };
    let msg = membership_signing_bytes(&cred)?;
    let sig = kp.sign(&msg);
    cred.signature_hex = hex::encode(sig.as_ref());
    Ok(cred)
}

pub fn verify_membership(
    cred: &MembershipCredential,
    admin_pubkey_hex: &str,
    expected_group_id: &str,
    revoked_device_ids: &[String],
) -> Result<()> {
    ensure!(
        cred.group_id == expected_group_id,
        "membership group_id mismatch"
    );
    ensure!(
        !revoked_device_ids.contains(&cred.device_id),
        "device membership has been revoked"
    );
    let cert_der = hex::decode(&cred.device_certificate_hex)
        .context("invalid hex in membership certificate")?;
    ensure!(
        super::transport::fingerprint(&cert_der) == cred.device_id,
        "membership device_id does not match certificate fingerprint"
    );
    let pubkey = hex::decode(admin_pubkey_hex).context("invalid admin pubkey hex")?;
    let sig = hex::decode(&cred.signature_hex).context("invalid membership signature hex")?;
    let msg = membership_signing_bytes(cred)?;
    UnparsedPublicKey::new(&ED25519, &pubkey)
        .verify(&msg, &sig)
        .map_err(|_| anyhow::anyhow!("membership credential signature invalid"))?;
    Ok(())
}

pub fn sign_roster(admin_pkcs8: &[u8], roster: &mut GroupRoster) -> Result<()> {
    let kp = Ed25519KeyPair::from_pkcs8(admin_pkcs8)
        .map_err(|_| anyhow::anyhow!("invalid admin signing key"))?;
    roster.admin_signing_pubkey_hex = hex::encode(kp.public_key().as_ref());
    let msg = roster_signing_bytes(roster)?;
    let sig = kp.sign(&msg);
    roster.roster_signature_hex = hex::encode(sig.as_ref());
    Ok(())
}

pub fn verify_roster(roster: &GroupRoster) -> Result<()> {
    ensure!(!roster.group_id.is_empty(), "empty group_id");
    ensure!(!roster.group_name.is_empty(), "empty group_name");
    ensure!(roster.roster_version >= 1, "invalid roster_version");
    let pubkey = hex::decode(&roster.admin_signing_pubkey_hex)
        .context("invalid admin_signing_pubkey_hex")?;
    let sig = hex::decode(&roster.roster_signature_hex).context("invalid roster_signature_hex")?;
    let msg = roster_signing_bytes(roster)?;
    UnparsedPublicKey::new(&ED25519, &pubkey)
        .verify(&msg, &sig)
        .map_err(|_| anyhow::anyhow!("group roster signature verification failed"))?;
    for member in &roster.members {
        if member.revoked || roster.revoked_device_ids.contains(&member.device_id) {
            continue;
        }
        ensure!(
            member.device_id == member.membership.device_id,
            "member device_id mismatch"
        );
        verify_membership(
            &member.membership,
            &roster.admin_signing_pubkey_hex,
            &roster.group_id,
            &roster.revoked_device_ids,
        )?;
    }
    Ok(())
}

/// Validates and merges a newer signed roster into local state.
/// Rejects rosters with a different group_id, unauthorized admin key changes, or older version.
pub fn accept_updated_roster(
    current: Option<&GroupRoster>,
    incoming: GroupRoster,
) -> Result<GroupRoster> {
    verify_roster(&incoming)?;
    if let Some(cur) = current {
        ensure!(cur.group_id == incoming.group_id, "group_id mismatch");
        let updates = incoming
            .admin_rotations
            .strip_prefix(cur.admin_rotations.as_slice())
            .context("admin rotation history mismatch")?;
        let mut key = &cur.admin_signing_pubkey_hex;
        let mut version = cur.roster_version;
        for proof in updates {
            ensure!(
                proof.version > version && proof.version <= incoming.roster_version,
                "invalid rotation version"
            );
            UnparsedPublicKey::new(&ED25519, hex::decode(key)?)
                .verify(
                    &proof.message(&cur.group_id)?,
                    &hex::decode(&proof.previous_admin_signature_hex)?,
                )
                .map_err(|_| anyhow::anyhow!("invalid admin rotation signature"))?;
            key = &proof.public_key_hex;
            version = proof.version;
        }
        ensure!(
            key == &incoming.admin_signing_pubkey_hex,
            "admin signing key mismatch"
        );
        if incoming.roster_version < cur.roster_version {
            bail!(
                "stale roster version {} < {}",
                incoming.roster_version,
                cur.roster_version
            );
        }
    }
    Ok(incoming)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::{fingerprint, generate_identity};

    #[test]
    fn group_roster_enables_peer_trust_and_revocation() -> Result<()> {
        let (admin_pkcs8, admin_pub) = generate_admin_signing_key()?;
        let (cert_a, _) = generate_identity()?;
        let (cert_b, _) = generate_identity()?;
        let (cert_c, _) = generate_identity()?;
        let id_a = fingerprint(&cert_a);
        let id_b = fingerprint(&cert_b);
        let id_c = fingerprint(&cert_c);
        let group_id = generate_group_id()?;

        let cred_a = sign_membership(
            &admin_pkcs8,
            group_id.clone(),
            &cert_a,
            GroupRole::Admin,
            DevicePermissions::admin_default(),
            id_a.clone(),
        )?;
        let cred_b = sign_membership(
            &admin_pkcs8,
            group_id.clone(),
            &cert_b,
            GroupRole::Member,
            DevicePermissions::member_default(),
            id_a.clone(),
        )?;
        let cred_c = sign_membership(
            &admin_pkcs8,
            group_id.clone(),
            &cert_c,
            GroupRole::Member,
            DevicePermissions::member_default(),
            id_a.clone(),
        )?;

        let mut roster = GroupRoster {
            group_id: group_id.clone(),
            group_name: "Home Studio".into(),
            roster_version: 1,
            admin_device_id: id_a.clone(),
            admin_signing_pubkey_hex: hex::encode(&admin_pub),
            members: vec![
                GroupMember {
                    device_id: id_a.clone(),
                    alias: "Win-A".into(),
                    platform: "windows".into(),
                    device_certificate_hex: hex::encode(&cert_a),
                    role: GroupRole::Admin,
                    permissions: DevicePermissions::admin_default(),
                    endpoints: vec!["192.168.1.101:24872".into()],
                    membership: cred_a,
                    revoked: false,
                },
                GroupMember {
                    device_id: id_b.clone(),
                    alias: "Mac-B".into(),
                    platform: "macos".into(),
                    device_certificate_hex: hex::encode(&cert_b),
                    role: GroupRole::Member,
                    permissions: DevicePermissions::member_default(),
                    endpoints: vec!["192.168.1.103:24872".into()],
                    membership: cred_b,
                    revoked: false,
                },
                GroupMember {
                    device_id: id_c.clone(),
                    alias: "Android-C".into(),
                    platform: "android".into(),
                    device_certificate_hex: hex::encode(&cert_c),
                    role: GroupRole::Member,
                    permissions: DevicePermissions::member_default(),
                    endpoints: vec!["192.168.1.104:24872".into()],
                    membership: cred_c.clone(),
                    revoked: false,
                },
            ],
            revoked_device_ids: vec![],
            admin_rotations: vec![],
            roster_signature_hex: String::new(),
        };
        sign_roster(&admin_pkcs8, &mut roster)?;
        // A valid signature by a replacement key cannot authorize itself.
        let (new_key, public) = generate_admin_signing_key()?;
        let mut forged = roster.clone();
        forged.members.clear();
        forged.roster_version += 1;
        authorize_rotation(&admin_pkcs8, &mut forged, &public)?;
        forged.admin_rotations[0].previous_admin_signature_hex = "00".repeat(64);
        sign_roster(&new_key, &mut forged)?;
        verify_roster(&forged)?;
        assert!(accept_updated_roster(Some(&roster), forged.clone()).is_err());
        forged.admin_rotations.clear();
        sign_roster(&new_key, &mut forged)?;
        assert!(accept_updated_roster(Some(&roster), forged).is_err());

        verify_roster(&roster)?;

        // Tampering with group name must invalidate signature
        let mut tampered = roster.clone();
        tampered.group_name = "Evil Group".into();
        assert!(verify_roster(&tampered).is_err());

        // Revoking member C invalidates its credential
        roster.roster_version = 2;
        roster.revoked_device_ids.push(id_c.clone());
        roster.members.retain(|m| m.device_id != id_c);
        sign_roster(&admin_pkcs8, &mut roster)?;
        verify_roster(&roster)?;
        assert!(verify_membership(
            &cred_c,
            &roster.admin_signing_pubkey_hex,
            &group_id,
            &roster.revoked_device_ids
        )
        .is_err());
        Ok(())
    }
}
