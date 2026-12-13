//! Standalone Screen Annotation overlay protocol (separate from Pen Display / Tablet).

use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationTool {
    Freehand,
    Highlighter,
    Laser,
    Line,
    Arrow,
    Rectangle,
    Circle,
    Text,
    Eraser,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationInputMode {
    /// Input is captured by the transparent annotation overlay.
    AnnotateFirst,
    /// Overlay becomes click-through so underlying desktop apps receive mouse/keyboard.
    InteractFirst,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AnnotationPoint {
    pub x: f64,
    pub y: f64,
    #[serde(default = "default_pressure")]
    pub pressure: f64,
}

fn default_pressure() -> f64 {
    0.5
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum AnnotationFrame {
    StrokeBegin {
        stroke_id: String,
        tool: AnnotationTool,
        color_argb: u32,
        width_px: f32,
        opacity: f32,
        point: AnnotationPoint,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    StrokeMove {
        stroke_id: String,
        points: Vec<AnnotationPoint>,
    },
    StrokeEnd {
        stroke_id: String,
    },
    Undo,
    Redo,
    Clear,
    SetVisible {
        visible: bool,
    },
    SetMode {
        mode: AnnotationInputMode,
    },
    SaveSnapshot,
}

impl AnnotationFrame {
    pub fn validate(&self) -> Result<()> {
        match self {
            Self::StrokeBegin {
                stroke_id,
                width_px,
                opacity,
                point,
                ..
            } => {
                ensure!(!stroke_id.is_empty() && stroke_id.len() <= 64, "invalid stroke_id");
                ensure!(width_px.is_finite() && *width_px > 0.0 && *width_px <= 128.0, "invalid width");
                ensure!(opacity.is_finite() && (0.0..=1.0).contains(opacity), "invalid opacity");
                validate_point(point)?;
            }
            Self::StrokeMove { stroke_id, points } => {
                ensure!(!stroke_id.is_empty() && points.len() <= 256, "invalid stroke move");
                for p in points {
                    validate_point(p)?;
                }
            }
            Self::StrokeEnd { stroke_id } => {
                ensure!(!stroke_id.is_empty(), "empty stroke_id");
            }
            Self::Undo
            | Self::Redo
            | Self::Clear
            | Self::SetVisible { .. }
            | Self::SetMode { .. }
            | Self::SaveSnapshot => {}
        }
        Ok(())
    }
}

fn validate_point(p: &AnnotationPoint) -> Result<()> {
    ensure!(
        p.x.is_finite()
            && (0.0..=1.0).contains(&p.x)
            && p.y.is_finite()
            && (0.0..=1.0).contains(&p.y)
            && p.pressure.is_finite()
            && (0.0..=1.0).contains(&p.pressure),
        "annotation point out of normalized range"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annotation_frame_roundtrip_and_bounds() {
        let f = AnnotationFrame::StrokeBegin {
            stroke_id: "s-1".into(),
            tool: AnnotationTool::Arrow,
            color_argb: 0xFFFF_3B30,
            width_px: 4.5,
            opacity: 0.9,
            point: AnnotationPoint { x: 0.25, y: 0.75, pressure: 0.8 },
            text: None,
        };
        f.validate().unwrap();
        let json = serde_json::to_string(&f).unwrap();
        let parsed: AnnotationFrame = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, f);
    }
}
