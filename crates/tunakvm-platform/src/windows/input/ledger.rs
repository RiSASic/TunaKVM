//! Page-backed injection ledger shared only with the desktop helper. The helper
//! keeps its mapping open until the daemon handle signals, including hard kills.
use super::*;
use windows::Win32::System::Memory::*;

#[repr(C)]
pub(crate) struct Ledger {
    pub clipped: AtomicBool,
    keys: [AtomicU32; 512],
    buttons: AtomicU32,
}
impl Ledger {
    // Exactly one view per process, held for the lifetime of the desktop agent.
    pub fn map(pid: u32, create: bool) -> Result<&'static Self> {
        let name = HSTRING::from(format!("Local\\TunaKVM.input.{pid}"));
        let size = std::mem::size_of::<Self>();
        unsafe {
            let handle = if create {
                CreateFileMappingW(
                    INVALID_HANDLE_VALUE,
                    None,
                    PAGE_READWRITE,
                    0,
                    size as u32,
                    &name,
                )?
            } else {
                OpenFileMappingW(FILE_MAP_ALL_ACCESS.0, false, &name)?
            };
            let view = MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, size);
            let _ = CloseHandle(handle);
            anyhow::ensure!(!view.Value.is_null(), "map input ledger");
            // New pagefile mappings are zero filled. All members are atomics;
            // the view is page aligned and never unmapped while in use.
            Ok(&*view.Value.cast::<Self>())
        }
    }
    pub fn record(&self, p: &Packet) {
        match *p {
            Packet::Key {
                vk,
                scan,
                extended,
                down,
            } if vk < 256 => {
                self.keys[vk as usize + 256 * extended as usize]
                    .store(if down { 1 + scan as u32 } else { 0 }, Ordering::Release);
            }
            Packet::Button { button, down } if button < 5 => {
                if down {
                    self.buttons.fetch_or(1 << button, Ordering::Release);
                } else {
                    self.buttons.fetch_and(!(1 << button), Ordering::Release);
                }
            }
            _ => {}
        }
    }
    pub fn recover(&self) -> Result<()> {
        let cursor=if self.clipped.load(Ordering::Acquire) {
            unsafe{ClipCursor(None)}.map(|_|self.clipped.store(false,Ordering::Release))
        } else {Ok(())};
        let mut inputs = Vec::new();
        for (index, key) in self.keys.iter().enumerate() {
            let value = key.load(Ordering::Acquire);
            if value != 0 {
                inputs.push(unsafe {
                    packet_input(&Packet::Key {
                        vk: (index % 256) as u16,
                        scan: (value - 1) as u16,
                        extended: index >= 256,
                        down: false,
                    })?
                });
            }
        }
        for button in 0..5 {
            if self.buttons.load(Ordering::Acquire) & (1 << button) != 0 {
                inputs.push(unsafe {
                    packet_input(&Packet::Button {
                        button,
                        down: false,
                    })?
                });
            }
        }
        if !inputs.is_empty() {
            anyhow::ensure!(
                unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) }
                    == inputs.len() as u32,
                "incomplete key recovery"
            );
        }
        for key in &self.keys {key.store(0,Ordering::Release)}
        self.buttons.store(0,Ordering::Release);
        cursor?;
        Ok(())
    }
}
