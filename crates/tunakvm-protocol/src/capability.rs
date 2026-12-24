//! Versioned capabilities are exchanged only after certificate authentication.
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Host,
    DisplaySink,
    InputSource,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Codec {
    H264,
    Hevc,
    BgraLossless,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Features {
    #[serde(default)]
    pub input_control_ack: bool,
    #[serde(default)]
    pub audio_epoch: bool,
    #[serde(default)]
    pub audio_opus: bool,
    pub virtual_display: bool,
    pub hardware_encode: bool,
    pub hardware_decode: bool,
    pub touch: bool,
    pub stylus: bool,
    pub audio_capture: bool,
    pub usb_ip: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capabilities {
    pub platform: String,
    pub roles: Vec<Role>,
    pub features: Features,
    pub codecs: Vec<Codec>,
    pub max_displays: u32,
}
impl Capabilities {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.platform.is_empty() && self.platform.len() <= 64,
            "invalid platform"
        );
        ensure!(
            !self.roles.is_empty() && self.roles.len() <= 3,
            "invalid roles"
        );
        ensure!(
            self.roles
                .iter()
                .enumerate()
                .all(|(i, r)| !self.roles[..i].contains(r)),
            "duplicate role"
        );
        ensure!(
            self.codecs.len() <= 3
                && self
                    .codecs
                    .iter()
                    .enumerate()
                    .all(|(i, c)| !self.codecs[..i].contains(c)),
            "invalid codecs"
        );
        ensure!(
            self.max_displays <= 64,
            "display limit exceeds protocol bound"
        );
        Ok(())
    }
    pub fn codec_with(&self, sink: &Self) -> Result<Codec> {
        self.validate()?;
        sink.validate()?;
        ensure!(
            self.roles.contains(&Role::Host) && sink.roles.contains(&Role::DisplaySink),
            "roles incompatible"
        );
        [Codec::Hevc, Codec::H264, Codec::BgraLossless]
            .into_iter()
            .find(|c| self.codecs.contains(c) && sink.codecs.contains(c))
            .ok_or_else(|| anyhow::anyhow!("no common video codec"))
    }
}
