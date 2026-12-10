use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayMode {
    #[default]
    Coop,
    Extend,
    Takeover,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rotation {
    Landscape,
    Portrait,
    LandscapeFlipped,
    PortraitFlipped,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DisplaySpec {
    pub width: u32,
    pub height: u32,
    pub refresh_millihz: u32,
    pub dpi: u32,
    pub rotation: Rotation,
}
impl DisplaySpec {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (200..=8192).contains(&self.width) && (200..=8192).contains(&self.height),
            "invalid resolution"
        );
        ensure!(
            u64::from(self.width) * u64::from(self.height) <= 33_554_432,
            "pixel budget exceeded"
        );
        ensure!(
            (24_000..=240_000).contains(&self.refresh_millihz),
            "invalid refresh rate"
        );
        ensure!((48..=768).contains(&self.dpi), "invalid DPI");
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DisplayResource {
    pub display_id: String,
    pub virtual_display: bool,
    pub spec: DisplaySpec,
    pub sink_peer_id: Option<String>,
    pub streaming: bool,
    pub generation: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum DisplaySignal {
    DisplayEnumerate,
    DisplayCreate {
        request_id: u64,
        spec: DisplaySpec,
    },
    DisplayDestroy {
        display_id: String,
        generation: u64,
    },
    DisplayAssign {
        display_id: String,
        sink_peer_id: String,
        generation: u64,
    },
    DisplayResize {
        display_id: String,
        spec: DisplaySpec,
        generation: u64,
    },
    DisplayStreamStart {
        display_id: String,
        generation: u64,
    },
    DisplayStreamStop {
        display_id: String,
        generation: u64,
    },
    SessionReclaim {
        generation: u64,
    },
}
