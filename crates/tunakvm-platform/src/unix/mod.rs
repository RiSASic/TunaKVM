pub mod ipc;
pub mod video;
#[cfg(target_os = "linux")]
pub mod x11;

#[cfg(target_os = "linux")]
pub mod pulse;

#[cfg(target_os = "linux")]
pub mod clipboard;

#[cfg(target_os = "linux")]
mod pen;
