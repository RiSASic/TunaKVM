//! Audio epochs are scoped to one authenticated QUIC connection and stream.
use anyhow::{ensure, Result};
pub const PCM: u8 = 0;
pub const OPUS: u8 = 1;
pub const SILENCE: u8 = 2;
#[derive(Clone, Copy, Debug)]
pub struct Header {
    pub stream: u32,
    pub epoch: u64,
    pub seq: u64,
    pub at: u64,
    pub codec: u8,
}
impl Header {
    pub fn encode(self, payload: &[u8]) -> Vec<u8> {
        let mut b = Vec::with_capacity(33 + payload.len());
        b.extend(b"LKA2");
        b.extend(self.stream.to_le_bytes());
        b.extend(self.epoch.to_le_bytes());
        b.extend(self.seq.to_le_bytes());
        b.extend(self.at.to_le_bytes());
        b.push(self.codec);
        b.extend(payload);
        b
    }
    pub fn read(b: &[u8]) -> Result<(Self, &[u8])> {
        ensure!(
            (33..=1200).contains(&b.len()) && b.starts_with(b"LKA2"),
            "audio header"
        );
        let h = Self {
            stream: u32::from_le_bytes(b[4..8].try_into()?),
            epoch: u64::from_le_bytes(b[8..16].try_into()?),
            seq: u64::from_le_bytes(b[16..24].try_into()?),
            at: u64::from_le_bytes(b[24..32].try_into()?),
            codec: b[32],
        };
        let p = &b[33..];
        ensure!(
            matches!(h.stream, 1 | 2) && h.epoch > 0 && h.seq < u64::MAX - 256,
            "audio identity"
        );
        ensure!(
            match h.codec {
                PCM => !p.is_empty() && p.len() % 4 == 0,
                OPUS => !p.is_empty(),
                SILENCE => p.is_empty() && h.stream == 1,
                _ => false,
            },
            "audio payload"
        );
        Ok((h, p))
    }
}
#[derive(Default)]
pub struct Cursor {
    last: Option<(u64, u64)>,
}
impl Cursor {
    // Stateful decoders must never consume duplicates or backwards packets.
    pub fn accept(&mut self, h: Header) -> Option<bool> {
        if self.last.is_some_and(|last| (h.epoch, h.seq) <= last) {
            return None;
        }
        let reset = self.last.is_none_or(|last| last.0 != h.epoch);
        self.last = Some((h.epoch, h.seq));
        Some(reset)
    }
}
#[test]
fn restart_is_not_a_late_packet() {
    let mut c = Cursor::default();
    let mut h = Header {
        stream: 1,
        epoch: 1,
        seq: 123456,
        at: 0,
        codec: SILENCE,
    };
    assert_eq!(c.accept(h), Some(true));
    assert_eq!(c.accept(h), None);
    h.epoch += 1;
    h.seq = 1;
    assert_eq!(c.accept(h), Some(true));
    h.epoch -= 1;
    h.seq = 999999;
    assert_eq!(c.accept(h), None);
    assert!(Header::read(&h.encode(&[])).is_ok());
    assert!(Header::read(&h.encode(&[1])).is_err());
    h.codec = PCM;
    assert!(Header::read(&h.encode(&[1; 960])).is_ok());
    assert!(Header::read(&h.encode(&[1; 961])).is_err());
}
