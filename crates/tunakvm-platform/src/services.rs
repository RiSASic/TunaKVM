//! Native service boundaries shared by Windows and future Linux implementations.
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::Arc};
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEntry {
    pub id: u32,
    pub path: String,
    pub size: u64,
    pub modified: u64,
    pub attributes: u32,
    pub directory: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FormatEntry {
    #[serde(default)]
    pub hash: String,
    pub id: u32,
    pub name: String,
    pub size: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipboardOffer {
    pub generation: String,
    pub files: Vec<FileEntry>,
    pub formats: Vec<FormatEntry>,
}
#[derive(Debug, Clone)]
pub struct ClipboardSnapshot {
    pub roots: Vec<PathBuf>,
    pub formats: Vec<(String, Vec<u8>)>,
}
/// Invoked only by a native COM/clipboard worker, never by a runtime worker.
pub trait ReadAt: Send + Sync {
    fn current(&self) -> bool {
        true
    }
    fn read_at(&self, id: u32, offset: u64, length: u32) -> Result<Vec<u8>>;
}
pub trait ClipboardService: Send + Sync {
    fn publish(&self, offer: ClipboardOffer, reader: Arc<dyn ReadAt>) -> Result<()>;
    fn stop(&self) -> Result<()>;
    fn clear_cache(&self) -> Result<()>;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    pub flow: String,
    pub default: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PeerAudio {
    pub gain: f32,
    pub mute: bool,
    pub output: Option<String>,
}
impl Default for PeerAudio {
    fn default() -> Self {
        Self {
            gain: 1.,
            mute: false,
            output: None,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AudioSettings {
    pub send_enabled: bool,
    pub receive_enabled: bool,
    pub mute_local_on_send: bool,
    pub route: String,
    pub capture: bool,
    pub microphone: bool,
    pub input: Option<String>,
    pub output: Option<String>,
    pub mute_local: bool,
    pub codec: String,
    pub peers: std::collections::BTreeMap<String, PeerAudio>,
}
impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            send_enabled: false,
            receive_enabled: false,
            mute_local_on_send: false,
            route: "local".into(),
            capture: false,
            microphone: false,
            input: None,
            output: None,
            mute_local: false,
            codec: "pcm".into(),
            peers: Default::default(),
        }
    }
}
#[derive(Debug, Clone)]
pub struct AudioFrame {
    pub epoch:u64,
    pub stream: u32,
    pub seq: u64,
    pub timestamp_us: u64,
    pub samples: Vec<f32>,
}
pub trait AudioService: Send + Sync {
    fn reset_peer(&self,_peer:&str){}
    fn wake(&self){}
    fn devices(&self) -> Result<Vec<AudioDevice>>;
    fn configure(&self, settings: AudioSettings) -> Result<()>;
    fn receive(&self, peer: String, frame: AudioFrame) -> Result<()>;
    fn status(&self) -> Result<serde_json::Value>;
    fn stop(&self) -> Result<()>;
}
pub trait AudioCodec: Send {
    fn encode(&mut self, samples: &[f32]) -> Result<Vec<u8>>;
    fn decode(&mut self, bytes: &[u8]) -> Result<Vec<f32>>;
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsbDeviceCategory {
    Hub,
    Wireless,
    BasicInput,
    Internal,
    Storage,
    GameController,
    DebugSerial,
    #[default]
    External,
}
impl UsbDeviceCategory {
    pub fn shareable(self) -> bool {
        matches!(
            self,
            Self::Storage | Self::GameController | Self::DebugSerial | Self::External
        )
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsbDevice {
    #[serde(default)]
    pub category: UsbDeviceCategory,
    #[serde(default)]
    pub user_connectable: Option<bool>,
    pub fingerprint: String,
    pub vid: u16,
    pub pid: u16,
    pub serial: Option<String>,
    pub port_path: String,
    pub instance_id: String,
    pub description: String,
    pub classes: Vec<String>,
    pub storage: bool,
    pub protected_reason: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum UsbOperation {
    Shutdown,
    ProbeIsolation,
    Readiness,
    State,
    BeginImport {
        fingerprint: String,
    },
    CommitExport {
        fingerprint: String,
    },
    Bind {
        fingerprint: String,
    },
    Unbind {
        fingerprint: String,
    },
    Attach {
        port: u16,
        bus_id: String,
        device: UsbDevice,
    },
    Detach {
        port: u32,
        instance_id: String,
    },
}
pub trait UsbService: Send + Sync {
    fn devices(&self) -> Result<Vec<UsbDevice>>;
    fn execute(&self, operation: UsbOperation) -> Result<serde_json::Value>;
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DisplayPolicy {
    pub ddc_supported: bool,
    pub ddc_write_only: bool,
}
impl Default for DisplayPolicy {
    fn default() -> Self {
        Self {
            ddc_supported: true,
            ddc_write_only: false,
        }
    }
}
pub trait DisplayService: Send + Sync {
    fn execute(&self, method: &str, params: serde_json::Value) -> Result<serde_json::Value>;
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SceneHotkey {
    #[serde(default)]
    pub name: String,
    pub modifiers: u32,
    pub key: u32,
}

/// Win32 normalizes trailing dots/spaces; validate before either OLE or cache writes.
pub fn validate_virtual_path(path: &str) -> Result<()> {
    if path.is_empty() || path.encode_utf16().count() >= 260 || path.starts_with(['/', '\\']) {
        anyhow::bail!("invalid or overlong virtual path")
    }
    for segment in path.split(['/', '\\']) {
        let stem = segment.split('.').next().unwrap_or("").to_ascii_uppercase();
        if segment.is_empty()
            || segment == "."
            || segment == ".."
            || segment.ends_with(['.', ' '])
            || segment
                .chars()
                .any(|c| c < ' ' || [':', '<', '>', '"', '|', '?', '*'].contains(&c))
            || ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
            || (stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.as_bytes()[3].is_ascii_digit())
        {
            anyhow::bail!("unsafe virtual path segment")
        }
    }
    Ok(())
}
#[cfg(test)]
mod path_tests {
    use super::*;
    #[test]
    fn rejects_win32_normalization_traversal_and_devices() {
        for p in [
            "folder/.. /secret",
            "folder/CON.txt",
            "a/NUL",
            "a/trailing.",
            "a/file:stream",
            "a/\0name",
            "../x",
        ] {
            assert!(validate_virtual_path(p).is_err(), "{p}");
        }
        assert!(validate_virtual_path("目录/正常文件.txt").is_ok());
    }
}

pub fn clipboard_format_hash(bytes: &[u8]) -> String {
    let end = bytes
        .iter()
        .rposition(|b| *b != 0)
        .map(|i| i + 1)
        .unwrap_or(0);
    blake3::hash(&bytes[..end]).to_hex().to_string()
}

/// Portable descriptor attributes; OS-specific metadata inspection stays in platform implementations.
pub fn file_attributes(metadata: &std::fs::Metadata) -> Result<u32> {
    #[cfg(windows)]
    {
        crate::windows::file_metadata::attributes(metadata)
    }
    #[cfg(not(windows))]
    {
        if metadata.file_type().is_symlink() {
            anyhow::bail!("symlinks are not exported")
        };
        Ok((if metadata.is_dir() { 0x10 } else { 0x80 })
            | if metadata.permissions().readonly() {
                1
            } else {
                0
            })
    }
}

/// Normalize UTF-16LE HGLOBAL padding and append exactly one terminator.
pub fn normalize_unicode(bytes: &mut Vec<u8>) {
    let end = bytes
        .chunks_exact(2)
        .position(|pair| pair == [0, 0])
        .unwrap_or(bytes.len() / 2);
    bytes.truncate(2 * end);
    bytes.extend_from_slice(&[0, 0]);
}
#[test]
fn unicode_snapshot_ignores_allocator_padding() {
    for text in ["", "中文🎵\r\n", "A"] {
        let mut expected: Vec<_> = text
            .encode_utf16()
            .chain(Some(0))
            .flat_map(u16::to_le_bytes)
            .collect();
        let mut padded = expected.clone();
        padded.extend([65, 0, 2]);
        normalize_unicode(&mut padded);
        assert_eq!(padded, expected);
        expected.truncate(expected.len() - 2);
        normalize_unicode(&mut expected);
        assert_eq!(expected, padded);
    }
}
