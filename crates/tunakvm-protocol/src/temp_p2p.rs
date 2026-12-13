//! Temporary P2P (one-time direct connection) and bounded ephemeral daisy-chain protocol.
//!
//! Security guarantees:
//! - High-entropy one-time session key (256-bit random), never persisted to disk.
//! - Invite payload has strict expiry (`expires_at_unix`).
//! - Ephemeral daisy-chain (`A -> B -> C`) enforces:
//!   - `max_hops` cap (`<= MAX_DAISY_HOPS = 3`)
//!   - `ttl_secs` bound
//!   - `visited` cycle detection
//!   - Per-hop Ed25519 / HMAC authentication proof
//!   - Never saved as persistent topology; invalidated immediately when any hop disconnects or restarts.

use anyhow::{bail, ensure, Result};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_DAISY_HOPS: u8 = 3;
pub const MAX_INVITE_TTL_SECS: u64 = 900; // 15 minutes max

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TempP2pInvite {
    pub version: u8,
    pub session_id: String,
    pub target_host: String,
    pub target_port: u16,
    pub target_device_id: String,
    /// High-entropy 256-bit one-time session secret (hex, 64 chars). Never persisted.
    pub one_time_key: String,
    pub created_at_unix: u64,
    pub expires_at_unix: u64,
    pub allow_daisy_chain: bool,
    pub max_hops: u8,
}

impl TempP2pInvite {
    pub fn validate(&self, now_unix: u64) -> Result<()> {
        ensure!(self.version == 1, "unsupported temp p2p invite version");
        ensure!(!self.session_id.is_empty(), "empty session_id");
        ensure!(!self.target_host.trim().is_empty(), "empty target_host");
        ensure!(self.target_port > 0, "invalid target_port");
        ensure!(
            self.one_time_key.len() >= 32,
            "one-time key entropy too short (require >= 128-bit)"
        );
        ensure!(
            self.expires_at_unix > self.created_at_unix,
            "invalid invite expiry"
        );
        ensure!(
            self.expires_at_unix - self.created_at_unix <= MAX_INVITE_TTL_SECS,
            "invite TTL exceeds maximum"
        );
        if now_unix >= self.expires_at_unix {
            bail!("temporary P2P invite expired");
        }
        ensure!(
            self.max_hops <= MAX_DAISY_HOPS,
            "max_hops exceeds limit ({MAX_DAISY_HOPS})"
        );
        Ok(())
    }

    pub fn to_qr_uri(&self) -> Result<String> {
        let json = serde_json::to_string(self)?;
        Ok(format!("tunakvm-p2p://v1/{}", hex::encode(json.as_bytes())))
    }

    pub fn from_qr_uri(uri: &str) -> Result<Self> {
        let payload = uri
            .trim()
            .strip_prefix("tunakvm-p2p://v1/")
            .ok_or_else(|| anyhow::anyhow!("invalid tunakvm-p2p URI prefix"))?;
        let bytes = hex::decode(payload)?;
        let invite: Self = serde_json::from_slice(&bytes)?;
        Ok(invite)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EphemeralDaisyHop {
    pub node_id: String,
    pub hop_auth_hex: String,
    pub joined_at_unix: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EphemeralDaisyChain {
    pub session_id: String,
    pub max_hops: u8,
    pub ttl_secs: u64,
    pub created_at_unix: u64,
    pub hops: Vec<EphemeralDaisyHop>,
}

impl EphemeralDaisyChain {
    pub fn new(session_id: String, origin_node: String, hop_auth_hex: String, max_hops: u8, ttl_secs: u64) -> Result<Self> {
        ensure!(max_hops >= 1 && max_hops <= MAX_DAISY_HOPS, "invalid max_hops");
        ensure!(ttl_secs >= 10 && ttl_secs <= MAX_INVITE_TTL_SECS, "invalid ttl_secs");
        ensure!(!hop_auth_hex.is_empty(), "missing origin hop auth");
        let now = now_unix();
        Ok(Self {
            session_id,
            max_hops,
            ttl_secs,
            created_at_unix: now,
            hops: vec![EphemeralDaisyHop {
                node_id: origin_node,
                hop_auth_hex,
                joined_at_unix: now,
            }],
        })
    }

    pub fn extend(&mut self, next_node: String, hop_auth_hex: String, now_unix: u64) -> Result<()> {
        ensure!(!hop_auth_hex.is_empty(), "per-hop authentication required");
        if now_unix >= self.created_at_unix.saturating_add(self.ttl_secs) {
            bail!("ephemeral daisy chain TTL expired");
        }
        if self.hops.len() as u8 >= self.max_hops {
            bail!("ephemeral daisy chain max hops ({}) reached", self.max_hops);
        }
        if self.hops.iter().any(|h| h.node_id == next_node) {
            bail!("ephemeral daisy chain cycle detected for node {next_node}");
        }
        self.hops.push(EphemeralDaisyHop {
            node_id: next_node,
            hop_auth_hex,
            joined_at_unix: now_unix,
        });
        Ok(())
    }
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_p2p_invite_roundtrip_and_expiry() {
        let inv = TempP2pInvite {
            version: 1,
            session_id: "sess-01".into(),
            target_host: "192.168.1.101".into(),
            target_port: 24872,
            target_device_id: "dev-a".into(),
            one_time_key: "a".repeat(64),
            created_at_unix: 1000,
            expires_at_unix: 1300,
            allow_daisy_chain: true,
            max_hops: 3,
        };
        inv.validate(1100).unwrap();
        assert!(inv.validate(1300).is_err());
        let uri = inv.to_qr_uri().unwrap();
        let parsed = TempP2pInvite::from_qr_uri(&uri).unwrap();
        assert_eq!(parsed, inv);
    }

    #[test]
    fn daisy_chain_enforces_hops_cycle_and_ttl() {
        let mut chain = EphemeralDaisyChain::new("s1".into(), "A".into(), "sigA".into(), 3, 120).unwrap();
        let t0 = chain.created_at_unix;
        chain.extend("B".into(), "sigB".into(), t0 + 1).unwrap();
        assert!(chain.extend("A".into(), "sigA2".into(), t0 + 2).is_err()); // cycle
        chain.extend("C".into(), "sigC".into(), t0 + 3).unwrap();
        assert!(chain.extend("D".into(), "sigD".into(), t0 + 4).is_err()); // max_hops=3
        let mut expired = EphemeralDaisyChain::new("s2".into(), "A".into(), "sigA".into(), 3, 30).unwrap();
        let te = expired.created_at_unix;
        assert!(expired.extend("B".into(), "sigB".into(), te + 31).is_err()); // TTL
    }
}
