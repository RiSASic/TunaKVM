//! Safety state is implemented before any network or capture path.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyStroke {
    pub vk: u16,
    pub scan: u16,
    pub extended: bool,
}
#[derive(Debug)]
pub struct KeyBitmap {
    bits: [u64; 4],
    strokes: [Option<KeyStroke>; 512],
}
impl KeyBitmap {
    pub fn update(&mut self, stroke: KeyStroke, down: bool) -> bool {
        let i = usize::from(stroke.vk);
        if i >= 256 {
            return false;
        }
        let mask = 1u64 << (i % 64);
        let slot = i + if stroke.extended { 256 } else { 0 };
        if down {
            self.bits[i / 64] |= mask;
            self.strokes[slot] = Some(stroke);
        } else {
            self.strokes[slot] = None;
            if self.strokes[i].is_none() && self.strokes[i + 256].is_none() {
                self.bits[i / 64] &= !mask;
            }
        }
        true
    }
    pub fn down(&self, vk: u16) -> bool {
        vk < 256 && self.bits[vk as usize / 64] & (1 << (vk % 64)) != 0
    }
    pub fn pressed(&self) -> Vec<KeyStroke> {
        self.strokes.iter().flatten().copied().collect()
    }
    pub fn count(&self) -> u32 {
        self.bits.iter().map(|x| x.count_ones()).sum()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tracks_modifiers_and_extended_keys_without_aliasing() {
        let mut b = KeyBitmap::default();
        for vk in [0, 17, 65, 91, 163, 255] {
            assert!(b.update(
                KeyStroke {
                    vk,
                    scan: vk,
                    extended: vk == 163
                },
                true
            ));
        }
        assert_eq!(b.count(), 6);
        assert!(b.down(163));
        assert!(!b.down(162));
        for k in b.pressed() {
            assert!(b.update(k, false));
        }
        assert_eq!(b.count(), 0);
        assert!(!b.update(
            KeyStroke {
                vk: 256,
                ..Default::default()
            },
            true
        ));
    }
    #[test]
    fn repeated_down_is_idempotent_and_retains_scan_code() {
        let mut b = KeyBitmap::default();
        let k = KeyStroke {
            vk: 0xA3,
            scan: 0x1d,
            extended: true,
        };
        b.update(k, true);
        b.update(k, true);
        assert_eq!(b.pressed(), vec![k]);
    }
}

impl Default for KeyBitmap {
    fn default() -> Self {
        Self {
            bits: [0; 4],
            strokes: [None; 512],
        }
    }
}

#[cfg(test)]
mod extended_collision {
    use super::*;
    #[test]
    fn main_and_numpad_enter_both_release() {
        let mut b = KeyBitmap::default();
        let main = KeyStroke {
            vk: 13,
            scan: 28,
            extended: false,
        };
        let pad = KeyStroke {
            extended: true,
            ..main
        };
        b.update(main, true);
        b.update(pad, true);
        assert_eq!(b.pressed().len(), 2);
        b.update(main, false);
        assert!(b.down(13));
        assert_eq!(b.pressed(), vec![pad]);
        b.update(pad, false);
        assert!(!b.down(13));
    }
}
