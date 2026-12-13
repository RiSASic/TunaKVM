use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
};
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Peer {
    pub address: SocketAddr,
    pub fingerprint: String,
    pub certificate: PathBuf,
    #[serde(default)]
    pub connect: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_server: Option<GroupServer>,
    #[serde(default)]
    pub displays: std::collections::BTreeMap<String, tunakvm_platform::services::DisplayPolicy>,
    #[serde(default)]
    pub scenes: std::collections::BTreeMap<String, crate::modules::scene::Scene>,
    #[serde(default)]
    pub clipboard: ClipboardConfig,
    pub listen: SocketAddr,
    pub identity_dir: PathBuf,
    #[serde(default)]
    pub trusted_peers: Vec<Peer>,
    #[serde(default = "right")]
    pub edge: String,
    #[serde(default)]
    pub mode: CoreMode,
    #[serde(default)]
    pub takeover_target: Option<String>,
    #[serde(default)]
    pub peer_edges: std::collections::BTreeMap<String, String>,
    #[serde(default = "dwell")]
    pub edge_dwell_ms: u64,
    #[serde(default = "speed")]
    pub edge_max_speed: i32,
}
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GroupServer {
    pub address: String,
    pub fingerprint: String,
    pub group_name: String,
    pub device_name: String,
    pub session_token: String,
    pub enabled: bool,
    pub group_id: String,
    pub device_id: String,
}
impl std::fmt::Debug for GroupServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GroupServer")
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}
fn right() -> String {
    "right".into()
}
fn dwell() -> u64 {
    150
}
fn speed() -> i32 {
    100
}
impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let mut c: Self = toml::from_str(&std::fs::read_to_string(path).context("read config")?)?;
        for edge in std::iter::once(&c.edge).chain(c.peer_edges.values()) {
            if !["left", "right", "top", "bottom"].contains(&edge.as_str()) {
                bail!("edge must be left, right, top, or bottom");
            }
        }
        if c.mode == CoreMode::Takeover && c.takeover_target.is_none() {
            bail!("takeover_target required for configured takeover");
        }
        if c.edge_dwell_ms < 50 {
            bail!("edge dwell must be >=50ms");
        }
        for (name, scene) in &mut c.scenes {
            if let Some(h) = &mut scene.hotkey {
                if h.key == 0x7b || h.key == 0x7a || h.key > 255 || h.modifiers & !0x0f != 0 {
                    bail!("scene hotkey conflicts with safety keys or invalid: {name}")
                };
                h.name = name.clone();
            }
        }
        let absolute = std::path::absolute(path)?;
        let base = absolute.parent().unwrap_or(Path::new("."));
        if c.identity_dir.is_relative() {
            c.identity_dir = base.join(&c.identity_dir);
        }
        for p in &mut c.trusted_peers {
            p.fingerprint.make_ascii_lowercase();
            if p.certificate.is_relative() {
                p.certificate = base.join(&p.certificate);
            }
            let cert = std::fs::read(&p.certificate).context("read peer certificate")?;
            if tunakvm_protocol::transport::fingerprint(&cert) != p.fingerprint {
                bail!("peer certificate fingerprint mismatch");
            }
        }
        Ok(c)
    }
}
pub fn identity(
    dir: &Path,
    protect: impl Fn(&[u8]) -> Result<Vec<u8>>,
    unprotect: impl Fn(&[u8]) -> Result<Vec<u8>>,
) -> Result<(Vec<u8>, Vec<u8>)> {
    std::fs::create_dir_all(dir)?;
    let cert = dir.join("device.der");
    let key = dir.join("device.key.dpapi");
    if cert.exists() != key.exists() {
        bail!("partial device identity; do not silently regenerate");
    }
    if cert.exists() {
        return Ok((std::fs::read(cert)?, unprotect(&std::fs::read(key)?)?));
    }
    let (c, k) = tunakvm_protocol::transport::generate_identity()?;
    // create_new prevents concurrent identity initialization from overwriting a live key.
    use std::io::Write;
    let protected = protect(&k)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(&key)?.write_all(&protected)?;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&cert)?
        .write_all(&c)?;
    Ok((c, k))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ClipboardConfig {
    pub enabled: bool,
    pub cache_fallback: bool,
}
impl Default for ClipboardConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            cache_fallback: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoreMode {
    #[default]
    Coop,
    Takeover,
}
