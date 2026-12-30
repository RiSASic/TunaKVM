//! OS boundary. Implementations must report unsupported capabilities as errors.
use anyhow::Result;
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceId(pub String);
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum InputEvent {
    Key {
        scan_code: u16,
        extended: bool,
        released: bool,
    },
    Motion {
        dx: i32,
        dy: i32,
    },
    Button {
        button: u8,
        released: bool,
    },
    Wheel {
        vertical: i32,
        horizontal: i32,
    },
}
/// Capture resources must release on Drop; emergency_release must be idempotent.
pub trait Input: Send {
    fn start_capture(&mut self, events: std::sync::mpsc::SyncSender<InputEvent>) -> Result<()>;
    fn inject(&mut self, event: &InputEvent) -> Result<()>;
    fn emergency_release(&mut self) -> Result<()>;
}
pub trait Clipboard {
    type Offer;
    fn publish(&mut self, offer: Self::Offer) -> Result<()>;
    fn clear_owned_offer(&mut self) -> Result<()>;
}
pub trait Audio: Send {
    fn endpoints(&self) -> Result<Vec<DeviceId>>;
    fn stop_and_restore(&mut self) -> Result<()>;
}
pub trait Usb: Send {
    fn enumerate(&self) -> Result<Vec<DeviceId>>;
    fn safely_release(&mut self, device: &DeviceId) -> Result<()>;
}
pub trait Display: Send {
    fn read_vcp(&self, monitor: &DeviceId, code: u8) -> Result<(u32, u32)>;
    fn write_vcp(&mut self, monitor: &DeviceId, code: u8, value: u32) -> Result<()>;
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Monitor {
    pub name: String,
    pub rect: [i32; 4],
    pub physical: [u32; 2],
    pub dpi: [u32; 2],
    pub primary: bool,
    #[serde(default = "default_refresh")]
    pub refresh_hz: u32,
}
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Packet {
    Key {
        vk: u16,
        scan: u16,
        extended: bool,
        down: bool,
    },
    Button {
        button: u8,
        down: bool,
    },
    Motion {
        dx: i32,
        dy: i32,
    },
    Wheel {
        vertical: i32,
        horizontal: i32,
    },
}
#[derive(Debug, Clone)]
pub enum DesktopEvent {
    Input(Packet),
    Captured { generation:u64, packet:Packet },
    NativeEdge { generation:u64, returning:bool, side:String, fraction:f64 },
    Emergency,
    Toggle,
    NativeToggle(u64),
    LocalMouseMotion(u64),
    Scene(String),
    SessionLocked,
    Edge { side: String, fraction: f64 },
}
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DesktopStatus {
    pub captured_keys: u32,
    pub injected_keys: u32,
    pub injected_buttons: u8,
    pub injected_events: u64,
    pub uipi_blocked: bool,
    pub emergency_latched: bool,
}
pub trait Desktop: Send + Sync {
    fn prepare_capture(&self) {}
    fn capture_ready(&self) -> bool {true}
    fn release_injected(&self) -> Result<()> {self.release()}
    fn input_generation(&self) -> u64 { 0 }
    fn secure_desktop_active(&self) -> bool { false }
    /// Native hosts may require a live desktop before any peer session opens.
    fn sharing_ready(&self) -> bool { true }
    fn input_ready(&self) -> bool { !self.status().emergency_latched }
    fn input_routes(&self, _available: bool) {}
    fn arm_input(&self, _generation: u64, _deadline: std::time::Instant, _receiving: bool) -> Result<()> { Ok(()) }
    fn topology(&self) -> Result<Vec<Monitor>>;
    fn set_edges(&self, edges: Vec<String>) -> Result<()>;
    fn place_cursor(&self, x: i32, y: i32) -> Result<()>;
    fn set_forwarding(&self, active: bool) -> Result<()>;
    fn inject(&self, packet: &Packet) -> Result<()>;
    fn inject_in_display(&self, packet: &Packet, _bounds: [i32; 4]) -> Result<()> {
        self.inject(packet)
    }
    fn inject_mapped(
        &self,
        frame: &tunakvm_protocol::input::InputFrame,
        _bounds: Option<[i32; 4]>,
    ) -> Result<()> {
        self.inject_unified(frame)
    }
    fn inject_unified(&self, _frame: &tunakvm_protocol::input::InputFrame) -> Result<()> {
        anyhow::bail!("unified input unsupported by this platform adapter")
    }
    fn release(&self) -> Result<()>;
    fn emergency(&self) -> Result<()>;
    fn test_emergency_hotkey(&self) -> Result<()>;
    fn system_permissions(&self) -> Option<serde_json::Value> {
        None
    }
    fn status(&self) -> DesktopStatus;
    fn memory_bytes(&self) -> Result<u64>;
    fn protect_secret(&self, bytes: &[u8]) -> Result<Vec<u8>>;
    fn unprotect_secret(&self, bytes: &[u8]) -> Result<Vec<u8>>;
}

pub trait LocalIo: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + Unpin {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + Unpin> LocalIo for T {}
pub trait LocalListener: Send {
    fn accept(
        &mut self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Box<dyn LocalIo>>> + Send + '_>>;
}

fn default_refresh() -> u32 {
    60
}
