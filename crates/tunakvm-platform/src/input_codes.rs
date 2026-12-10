//! USB HID keyboard usages to the normalized desktop virtual-key space.
pub fn hid_vk(usage: u16) -> Option<u16> {
    Some(match usage {
        4..=29 => 0x41 + usage - 4,
        30..=38 => 0x31 + usage - 30,
        39 => 0x30,
        40 | 88 => 0x0d,
        41 => 0x1b,
        42 => 8,
        43 => 9,
        44 => 0x20,
        45 => 0xbd,
        46 => 0xbb,
        47 => 0xdb,
        48 => 0xdd,
        49 => 0xdc,
        50 | 100 => 0xe2,
        51 => 0xba,
        52 => 0xde,
        53 => 0xc0,
        54 => 0xbc,
        55 => 0xbe,
        56 => 0xbf,
        57 => 0x14,
        58..=69 => 0x70 + usage - 58,
        70 => 0x2c,
        71 => 0x91,
        72 => 0x13,
        73 => 0x2d,
        74 => 0x24,
        75 => 0x21,
        76 => 0x2e,
        77 => 0x23,
        78 => 0x22,
        79 => 0x27,
        80 => 0x25,
        81 => 0x28,
        82 => 0x26,
        83 => 0x90,
        84 => 0x6f,
        85 => 0x6a,
        86 => 0x6d,
        87 => 0x6b,
        89..=97 => 0x61 + usage - 89,
        98 => 0x60,
        99 => 0x6e,
        101 => 0x5d,
        104..=115 => 0x7c + usage - 104,
        224 => 0xa2,
        225 => 0xa0,
        226 => 0xa4,
        227 => 0x5b,
        228 => 0xa3,
        229 => 0xa1,
        230 => 0xa5,
        231 => 0x5c,
        _ => return None,
    })
}
pub fn extended(vk: u16, usage: u16) -> bool {
    usage == 88 || matches!(vk,0x21..=0x2e|0x5b..=0x5d|0xa3|0xa5|0x6f|0x90)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distinguishes_navigation_keypad_and_modifiers() {
        assert_eq!(hid_vk(0xe3), Some(0x5b));
        assert_eq!(hid_vk(0x2f), Some(0xdb));
        assert!(extended(hid_vk(88).unwrap(), 88));
        assert!(!extended(hid_vk(40).unwrap(), 40));
        assert_eq!(hid_vk(0xffff), None);
    }
}
