//! Coordinates and pressure are normalized. Key codes are USB HID usages.
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyMapping {
    Raw,
    #[default]
    Smart,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Down,
    Move,
    Up,
    Cancel,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contact {
    pub pointer_id: u32,
    pub phase: Phase,
    pub x: f64,
    pub y: f64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum InputFrame {
    InputPointer {
        dx: f64,
        dy: f64,
        absolute: Option<[f64; 2]>,
        buttons: u8,
        wheel: [f64; 2],
    },
    InputKey {
        usage: u16,
        down: bool,
        modifiers: u8,
        mapping: KeyMapping,
    },
    InputText {
        commit_text: String,
        composing_text: String,
    },
    InputTouch {
        contacts: Vec<Contact>,
    },
    InputPen {
        x: f64,
        y: f64,
        pressure: f64,
        tilt_x: f64,
        tilt_y: f64,
        hover: bool,
        buttons: u8,
        eraser: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tip_down: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        distance: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rotation: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timestamp_us: Option<u64>,
        palm_rejection: bool,
    },
    InputReleaseAll,
}
fn unit(v: f64) -> bool {
    v.is_finite() && (0.0..=1.0).contains(&v)
}
impl InputFrame {
    pub fn validate(&self) -> Result<()> {
        match self {
            Self::InputPointer {
                dx,
                dy,
                absolute,
                wheel,
                buttons,
            } => {
                ensure!(
                    [*dx, *dy, wheel[0], wheel[1]]
                        .iter()
                        .all(|x| x.is_finite() && x.abs() <= 1_000_000.),
                    "invalid pointer delta"
                );
                ensure!(
                    absolute.is_none_or(|v| unit(v[0]) && unit(v[1])) && *buttons <= 31,
                    "invalid pointer state"
                );
            }
            Self::InputKey { usage, .. } => {
                ensure!(*usage > 0 && *usage <= 0xe7, "invalid HID usage")
            }
            Self::InputText {
                commit_text,
                composing_text,
            } => ensure!(
                commit_text.len() + composing_text.len() <= 16384
                    && !commit_text.contains('\0')
                    && !composing_text.contains('\0'),
                "invalid text"
            ),
            Self::InputTouch { contacts } => {
                ensure!(contacts.len() <= 32, "too many contacts");
                for (i, c) in contacts.iter().enumerate() {
                    ensure!(
                        unit(c.x)
                            && unit(c.y)
                            && !contacts[..i].iter().any(|p| p.pointer_id == c.pointer_id),
                        "invalid contact"
                    );
                }
            }
            Self::InputPen {
                x,
                y,
                pressure,
                tilt_x,
                tilt_y,
                distance,
                rotation,
                ..
            } => ensure!(
                unit(*x)
                    && unit(*y)
                    && unit(*pressure)
                    && distance.is_none_or(|d| d.is_finite() && d >= 0.)
                    && rotation.is_none_or(|r| r.is_finite() && r.abs() <= 360.)
                    && [tilt_x, tilt_y]
                        .iter()
                        .all(|t| t.is_finite() && t.abs() <= 90.),
                "invalid pen"
            ),
            Self::InputReleaseAll => {}
        };
        Ok(())
    }
}
/// Convert HID modifier bits between Windows and macOS smart shortcuts.
pub fn map_modifiers(bits: u8, mapping: KeyMapping, cross_macos: bool) -> u8 {
    if mapping == KeyMapping::Raw || !cross_macos {
        return bits;
    }
    // Ctrl <-> GUI; Alt/Option and Shift preserve physical sides.
    (bits & 0x66) | ((bits & 0x11) << 3) | ((bits & 0x88) >> 3)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pen_extensions_are_optional_and_bounded() {
        let mut json = serde_json::json!({"type":"INPUT_PEN","x":0.0,"y":0.0,
            "pressure":0.0,"tilt_x":0.0,"tilt_y":0.0,"hover":true,"buttons":0,
            "eraser":false,"palm_rejection":true});
        let mut frame: InputFrame = serde_json::from_value(json.clone()).unwrap();
        frame.validate().unwrap();
        assert_eq!(serde_json::to_value(&frame).unwrap(), json);
        json["tip_down"] = false.into();
        json["distance"] = 0.0.into();
        json["rotation"] = (-360.0).into();
        json["timestamp_us"] = u64::MAX.into();
        frame = serde_json::from_value(json.clone()).unwrap();
        frame.validate().unwrap();
        assert_eq!(serde_json::to_value(&frame).unwrap(), json);
        json["unknown"] = true.into();
        assert!(serde_json::from_value::<InputFrame>(json).is_err());
        for (d, r) in [
            (-0.1, 0.),
            (f64::INFINITY, 0.),
            (0., 360.1),
            (0., -361.),
            (0., f64::NAN),
        ] {
            if let InputFrame::InputPen {
                distance, rotation, ..
            } = &mut frame
            {
                *distance = Some(d);
                *rotation = Some(r);
            }
            assert!(frame.validate().is_err());
        }
    }

    #[test]
    fn rejects_nonfinite_and_duplicate_touch() {
        assert!(InputFrame::InputPen {
            x: f64::NAN,
            y: 0.,
            pressure: 0.,
            tilt_x: 0.,
            tilt_y: 0.,
            hover: true,
            buttons: 0,
            eraser: false,
            tip_down: None,
            distance: None,
            rotation: None,
            timestamp_us: None,
            palm_rejection: true
        }
        .validate()
        .is_err());
        let c = Contact {
            pointer_id: 1,
            phase: Phase::Down,
            x: 0.5,
            y: 0.5,
        };
        assert!(InputFrame::InputTouch {
            contacts: vec![c.clone(), c]
        }
        .validate()
        .is_err());
    }
    #[test]
    fn unicode_and_modifiers_roundtrip() {
        let f = InputFrame::InputText {
            commit_text: "中文日本語🦀".into(),
            composing_text: "にほん".into(),
        };
        let g: InputFrame = serde_json::from_str(&serde_json::to_string(&f).unwrap()).unwrap();
        g.validate().unwrap();
        for b in 0..=255 {
            assert_eq!(
                map_modifiers(
                    map_modifiers(b, KeyMapping::Smart, true),
                    KeyMapping::Smart,
                    true
                ),
                b
            );
        }
        assert_eq!(map_modifiers(1, KeyMapping::Smart, true), 8);
    }
}
