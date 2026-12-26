pub mod key_state;
pub mod traits;
#[cfg(windows)]
pub mod windows;

pub mod audio;
pub mod bitmap;
pub mod services;

#[cfg(unix)]
pub mod unix;
#[cfg(not(windows))]
#[path = "windows/usb.rs"]
pub mod usb;
pub mod video;

#[cfg(target_os = "macos")]
pub mod macos;

pub mod input_codes;

#[cfg(any(windows, test))]
mod input_retry;
