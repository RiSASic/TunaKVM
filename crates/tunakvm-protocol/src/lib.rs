//! Authenticated cross-platform TunaKVM wire protocol.
use serde::{Deserialize, Serialize};
pub const PROTOCOL_VERSION: u16 = 2;
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    Control,
    Realtime,
    File,
    Usb,
    Discovery,
}

#[cfg(feature = "network")]
pub mod pairing;
#[cfg(feature = "network")]
pub mod transport;

pub mod annotation;
pub mod capability;
pub mod display;
pub mod input;
pub mod lease;
pub mod media;
pub mod temp_p2p;

#[cfg(feature = "network")]
pub mod discovery;
#[cfg(feature = "network")]
pub mod group;
pub mod audio;
