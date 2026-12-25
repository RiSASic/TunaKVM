//! Bounded lossless changed-frame channel. No temporal references or decoder queues.
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VideoSpec {
    pub width: u32,
    pub height: u32,
    pub refresh_hz: u32,
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub bitrate_bps: Option<u32>,
    pub edge: String,
    #[serde(default)]
    pub display_id: Option<String>,
    #[serde(default = "default_codec")]
    pub codec: String,
    #[serde(default = "default_presentation")]
    pub presentation: String,
}
fn default_codec() -> String {
    "h264".into()
}
fn default_presentation() -> String {
    "takeover".into()
}
impl VideoSpec {
    pub fn validate(&self) -> Result<()> {
        if !["h264", "hevc", "lossless"].contains(&self.codec.as_str())
            || !["extend", "takeover"].contains(&self.presentation.as_str())
        {
            bail!("invalid codec or presentation");
        }
        if self.bitrate_bps.is_some_and(|v| !(1_000_000..=50_000_000).contains(&v)) || self.width < 320
            || self.height < 200
            || self.width > 8192
            || self.height > 8192
            || u64::from(self.width) * u64::from(self.height) > 8_388_608
            || !(24..=240).contains(&self.refresh_hz)
            || !["left", "right", "top", "bottom"].contains(&self.edge.as_str())
        {
            bail!("unsupported takeover dimensions, refresh rate, or edge");
        }
        Ok(())
    }
    pub fn bytes(&self) -> usize {
        self.width as usize * self.height as usize * 4
    }
}
pub type PresentedCallback = std::sync::Arc<dyn Fn(i64) + Send + Sync>;
pub trait VideoService: Send + Sync {
    fn set_presented_callback(&self, _callback: PresentedCallback) -> Result<()> {
        anyhow::bail!("presentation acknowledgements unavailable")
    }
    fn acknowledge_presented(&self, _pts: i64) -> Result<()> {
        anyhow::bail!("capture latency tracking unavailable")
    }

    fn display_bounds(&self, _id: &str) -> Result<[i32; 4]> {
        anyhow::bail!("display coordinates unavailable")
    }
    fn fork(&self) -> Result<std::sync::Arc<dyn VideoService>> {
        anyhow::bail!("video sessions unavailable")
    }
    fn displays(&self) -> Result<Vec<tunakvm_protocol::display::DisplayResource>> {
        anyhow::bail!("display enumeration unavailable")
    }
    fn create_display(&self, _spec: &tunakvm_protocol::display::DisplaySpec) -> Result<String> {
        anyhow::bail!("virtual displays unavailable")
    }
    fn destroy_display(&self, _id: &str) -> Result<()> {
        anyhow::bail!("virtual displays unavailable")
    }
    fn resize_display(
        &self,
        _id: &str,
        _spec: &tunakvm_protocol::display::DisplaySpec,
    ) -> Result<()> {
        anyhow::bail!("virtual display resize unavailable")
    }
    fn readiness(&self) -> Result<serde_json::Value>;
    fn capture(
        &self,
        spec: VideoSpec,
        frames: tokio::sync::watch::Sender<Option<std::sync::Arc<Vec<u8>>>>,
    ) -> Result<()>;
    fn render(&self, spec: VideoSpec) -> Result<()>;
    fn present(&self, frame: Vec<u8>) -> Result<()>;
    fn stop(&self) -> Result<()>;
    fn status(&self) -> serde_json::Value;
}
/// Run-length BGRA, falling back to raw for high-entropy images. At most input+1 bytes.
pub fn encode(raw: &[u8]) -> Vec<u8> {
    let mut out = vec![1];
    let mut pixels = raw.chunks_exact(4).peekable();
    while let Some(pixel) = pixels.next() {
        let mut count = 1u16;
        while count < u16::MAX && pixels.peek().is_some_and(|p| *p == pixel) {
            pixels.next();
            count += 1;
        }
        out.extend(count.to_le_bytes());
        out.extend(pixel);
        if out.len() > raw.len() {
            let mut out = vec![0];
            out.extend(raw);
            return out;
        }
    }
    out
}
pub fn decode(encoded: &[u8], bytes: usize) -> Result<Vec<u8>> {
    if bytes == 0 || bytes > 8_388_608 * 4 || bytes % 4 != 0 {
        bail!("invalid video size");
    }
    match encoded.first() {
        Some(0) if encoded.len() == bytes + 1 => Ok(encoded[1..].to_vec()),
        Some(1) if (encoded.len() - 1) % 6 == 0 && encoded.len() <= bytes + 1 => {
            let mut raw = Vec::with_capacity(bytes);
            for run in encoded[1..].chunks_exact(6) {
                let count = u16::from_le_bytes([run[0], run[1]]) as usize;
                if count == 0 || count * 4 > bytes - raw.len() {
                    bail!("invalid video run length");
                }
                for _ in 0..count {
                    raw.extend(&run[2..6]);
                }
            }
            if raw.len() != bytes {
                bail!("truncated video frame");
            }
            Ok(raw)
        }
        _ => bail!("invalid video frame encoding"),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_and_bounded_malformed_frames() {
        for raw in [
            vec![0u8; 1920 * 4],
            (0..8192).map(|i| (i * 17) as u8).collect(),
        ] {
            let encoded = encode(&raw);
            assert!(encoded.len() <= raw.len() + 1);
            assert_eq!(decode(&encoded, raw.len()).unwrap(), raw);
        }
        for bad in [
            vec![1, 0, 0, 1, 2, 3, 4],
            vec![1, 255, 255, 1, 2, 3, 4],
            vec![0, 1],
        ] {
            assert!(decode(&bad, 8).is_err());
        }
    }
}
