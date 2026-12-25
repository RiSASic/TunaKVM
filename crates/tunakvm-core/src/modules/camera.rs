//! One bounded mailbox per authenticated connection. Local IPC consumes frames once.
use anyhow::{ensure, Result};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Camera {
    last: u64,
    frame: Option<(Instant, Vec<u8>)>,
}
impl Camera {
    pub fn push(&mut self, seq: u64, jpeg: Vec<u8>) -> Result<()> {
        ensure!(seq > self.last, "stale camera sequence");
        // A zero-length payload revokes the previous image in sequence order.
        if jpeg.is_empty() {
            self.last = seq;
            self.frame = Some((Instant::now(), jpeg));
            return Ok(());
        }
        ensure!(
            jpeg.len() <= 98304
                && jpeg.starts_with(&[255, 216, 255])
                && jpeg.ends_with(&[255, 217]),
            "invalid camera frame"
        );
        self.last = seq;
        self.frame = Some((Instant::now(), jpeg));
        Ok(())
    }
    pub fn take(&mut self) -> Option<Vec<u8>> {
        self.frame
            .take()
            .filter(|(at, _)| at.elapsed() < Duration::from_secs(1))
            .map(|(_, b)| b)
    }
}
#[test]
fn latest_only_and_expiry() {
    let mut c = Camera::default();
    let frame = |i| vec![255, 216, 255, i, 255, 217];
    assert!(c.push(1, vec![0; 98305]).is_err());
    c.push(1, frame(1)).unwrap();
    c.push(3, frame(3)).unwrap();
    assert!(c.push(2, frame(2)).is_err());
    assert_eq!(c.take(), Some(frame(3)));
    assert!(c.take().is_none());
    c.push(4, vec![]).unwrap();
    assert!(c.push(3, frame(3)).is_err());
    assert_eq!(c.take(), Some(vec![]));
    c.push(5, frame(5)).unwrap();
    c.frame.as_mut().unwrap().0 -= Duration::from_secs(2);
    assert!(c.take().is_none());
}
