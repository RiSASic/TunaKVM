//! Input lifetime is independent of QUIC keepalive and user activity.
use std::time::{Duration, Instant};
pub const TTL: Duration = Duration::from_millis(750);
pub const PROBE: Duration = Duration::from_millis(200);

#[derive(Debug)]
pub struct Lease {
    pub deadline: Instant,
    next: Instant,
    sent: [Option<(u64, Instant)>; 4],
    sequence: u64,
    accepted: u64,
}
impl Lease {
    pub fn new(now: Instant) -> Self {
        Self {
            deadline: now + TTL,
            next: now,
            sent: [None; 4],
            sequence: 0,
            accepted: 0,
        }
    }
    pub fn probe(&mut self, now: Instant) -> Option<u64> {
        if now >= self.deadline || now < self.next {
            return None;
        }
        self.sequence += 1;
        self.next = now + PROBE;
        self.sent[self.sequence as usize % 4] = Some((self.sequence, now));
        Some(self.sequence)
    }
    // Anchor expiry to local send time. Buffered ACKs cannot extend a dead path.
    pub fn ack(&mut self, seq: u64, now: Instant) -> bool {
        let Some((expected, at)) = self.sent[seq as usize % 4] else {
            return false;
        };
        if now >= self.deadline || seq != expected || seq <= self.accepted || now >= at + TTL {
            return false;
        }
        self.accepted = seq;
        self.deadline = at + TTL;
        true
    }
    pub fn receive(&mut self, seq: u64, now: Instant) -> bool {
        if now >= self.deadline || seq <= self.accepted {
            return false;
        }
        self.accepted = seq;
        self.deadline = now + TTL;
        true
    }
    pub fn granted(&self) -> bool {
        self.accepted != 0
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn idle_user_keeps_lease_but_delayed_acks_cannot_revive_it() {
        let start = Instant::now();
        let mut tx = Lease::new(start);
        let mut rx = Lease::new(start);
        assert!(!tx.granted());
        for n in 0..50 {
            let now = start + PROBE * n;
            let seq = tx.probe(now).unwrap();
            assert!(rx.receive(seq, now));
            assert!(!rx.receive(seq, now));
            assert!(tx.ack(seq, now));
            assert!(!tx.ack(seq, now));
        }
        let seq = tx.probe(start + PROBE * 50).unwrap();
        assert!(!tx.ack(seq + 1, start + PROBE * 50));
        assert!(!tx.ack(seq, tx.deadline));
        assert!(!rx.receive(seq, rx.deadline));
    }
}
