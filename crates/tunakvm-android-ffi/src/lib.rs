//! Android client ownership and framing. JNI never serializes media as text.
use anyhow::{ensure, Result};
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex, OnceLock,
    },
};
static FRAMES: OnceLock<Mutex<BTreeMap<u64, Box<[u8]>>>> = OnceLock::new();
static NEXT: AtomicU64 = AtomicU64::new(1);
pub fn retain_frame(bytes: Vec<u8>) -> Result<(u64, *mut u8, usize)> {
    ensure!(
        !bytes.is_empty() && bytes.len() <= 16 * 1024 * 1024,
        "invalid access unit length"
    );
    let mut frames = FRAMES.get_or_init(Default::default).lock().unwrap();
    ensure!(
        frames.len() < 3,
        "decoder backpressure: release outstanding frames"
    );
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    ensure!(id != 0, "frame ID exhausted");
    let mut buffer = bytes.into_boxed_slice();
    let p = buffer.as_mut_ptr();
    let len = buffer.len();
    frames.insert(id, buffer);
    Ok((id, p, len))
}
pub fn release_frame(id: u64) -> bool {
    FRAMES
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .remove(&id)
        .is_some()
}
pub fn validate_input(json: &str) -> Result<tunakvm_protocol::input::InputFrame> {
    let frame: tunakvm_protocol::input::InputFrame = serde_json::from_str(json)?;
    frame.validate()?;
    Ok(frame)
}
#[cfg(any(target_os = "android", feature = "android-jni"))]
mod android;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn direct_buffer_ownership_is_explicit_and_bounded() {
        let (a, p, n) = retain_frame(vec![1, 2, 3]).unwrap();
        assert_eq!(n, 3);
        assert!(!p.is_null());
        let (b, _, _) = retain_frame(vec![4]).unwrap();
        let (c, _, _) = retain_frame(vec![5]).unwrap();
        assert!(retain_frame(vec![6]).is_err());
        assert!(release_frame(a));
        assert!(!release_frame(a));
        assert!(release_frame(b));
        assert!(release_frame(c));
    }
}
pub mod client;
