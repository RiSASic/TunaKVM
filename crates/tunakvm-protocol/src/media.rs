//! Per-access-unit metadata; media bytes follow as raw bytes, never JSON/Base64.
use crate::capability::Codec;
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VideoUnit {
    pub display_id: String,
    pub generation: u64,
    pub codec: Codec,
    pub pts_us: u64,
    pub config: bool,
    pub keyframe: bool,
    pub bytes: u32,
}
impl VideoUnit {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.display_id.is_empty() && self.display_id.len() <= 256,
            "invalid display ID"
        );
        ensure!(
            self.generation > 0 && self.bytes > 0 && self.bytes <= 16 * 1024 * 1024,
            "invalid video access unit"
        );
        ensure!(
            self.codec != Codec::BgraLossless,
            "video/2 requires encoded H264/HEVC"
        );
        Ok(())
    }
}

/// Annex B NAL boundaries, accepting three- and four-byte start codes.
pub fn annex_b_units(bytes: &[u8], hevc: bool) -> Vec<(u8, &[u8])> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= bytes.len() {
        let prefix = if bytes.get(i..i + 4) == Some(&[0, 0, 0, 1][..]) {
            4
        } else if bytes[i..i + 3] == [0, 0, 1] {
            3
        } else {
            i += 1;
            continue;
        };
        if i + prefix < bytes.len() {
            starts.push((i, prefix));
        }
        i += prefix;
    }
    starts
        .iter()
        .enumerate()
        .map(|(index, (start, prefix))| {
            let end = starts.get(index + 1).map(|s| s.0).unwrap_or(bytes.len());
            let first = bytes[start + prefix];
            (
                if hevc {
                    (first >> 1) & 0x3f
                } else {
                    first & 0x1f
                },
                &bytes[*start..end],
            )
        })
        .collect()
}
pub fn is_random_access(bytes: &[u8], hevc: bool) -> bool {
    annex_b_units(bytes, hevc).iter().any(|(kind, _)| {
        if hevc {
            (16..=21).contains(kind)
        } else {
            *kind == 5
        }
    })
}
#[cfg(test)]
mod nal_tests {
    use super::*;
    #[test]
    fn distinguishes_configuration_idr_and_reference_frames() {
        assert_eq!(
            annex_b_units(&[0, 0, 0, 1, 0x67, 1, 0, 0, 1, 0x65, 2], false)
                .iter()
                .map(|u| u.0)
                .collect::<Vec<_>>(),
            vec![7, 5]
        );
        assert!(is_random_access(&[0, 0, 1, 0x65, 1], false));
        assert!(!is_random_access(&[0, 0, 1, 0x41, 1], false));
        assert!(is_random_access(&[0, 0, 0, 1, 19 << 1, 1], true));
        assert!(!is_random_access(&[0, 0, 1, 32 << 1, 1], true));
    }
}
