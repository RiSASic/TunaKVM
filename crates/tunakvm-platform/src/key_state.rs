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
impl KeyStroke {
    pub fn canonical(mut self) -> Self {
        self.vk = match self.vk {
            0x10 => if self.scan == 0x36 {0xa1} else {0xa0},
            0x11 => if self.extended {0xa3} else {0xa2},
            0x12 => if self.extended {0xa5} else {0xa4},
            vk => vk,
        };
        self.extended = match self.vk {
            0xa0..=0xa2 | 0xa4 => false,
            0xa3 | 0xa5 | 0x5b | 0x5c => true,
            _ => self.extended,
        };
        self
    }
}
impl KeyBitmap {
    pub fn original(&self, stroke: KeyStroke) -> Option<KeyStroke> {
        let k = stroke.canonical();
        if k.vk >= 256 {return None}
        self.strokes[k.vk as usize + 256 * k.extended as usize]
    }
    pub fn update(&mut self, stroke: KeyStroke, down: bool) -> bool {
        let stroke = stroke.canonical();
        let i = usize::from(stroke.vk);
        if i >= 256 {
            return false;
        }
        let mask = 1u64 << (i % 64);
        let slot = i + if stroke.extended { 256 } else { 0 };
        if down {
            self.bits[i / 64] |= mask;
            self.strokes[slot].get_or_insert(stroke);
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
        assert!(b.down(162));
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

#[test]
fn chord_ownership_roundtrip() {
    use crate::traits::Packet;
    for side in [0,1] {
        let ctrl=0xa2+side;
        let alt=0xa4+side;
        let shift=0xa0+side;
        let win=0x5b+side;
        for keys in [vec![ctrl],vec![shift],vec![alt],vec![win],vec![ctrl,67],vec![ctrl,86],vec![ctrl,65],vec![ctrl,shift,27],vec![alt,9],vec![win,shift,83],vec![0xa2,0xa3,0xa0,0xa1,0xa4,0xa5,0x5b,0x5c]] {
            let mut b=KeyBitmap::default();
            for &vk in &keys {
                let packet = Packet::Key{vk, scan:if vk==0xa1 {54} else {0},extended:false,down:true};
                let bytes=serde_json::to_vec(&packet).unwrap();
                let Packet::Key{vk,scan,extended,down}=serde_json::from_slice(&bytes).unwrap() else {panic!()};
                b.update(KeyStroke{vk,scan,extended},down);
            }
            assert_eq!(b.pressed().len(),keys.len());
            for mut key in b.pressed().into_iter().rev() {
                key.vk=match key.vk {160|161=>16,162|163=>17,164|165=>18,x=>x};
                assert!(b.original(key).is_some());
                b.update(key,false);
            }
            assert!(b.pressed().is_empty());
        }
    }
}
