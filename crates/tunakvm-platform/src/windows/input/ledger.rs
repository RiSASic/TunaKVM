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
// Closing the last kernel handle removes the name even if a view is still mapped.
// Keep the creator's handle through helper attachment, including slow startups.
pub(crate) struct Mapping {
    _handle: std::os::windows::io::OwnedHandle,
    view: usize,
}
impl std::ops::Deref for Mapping {
    type Target = Ledger;
    fn deref(&self) -> &Ledger {
        unsafe { &*(self.view as *const Ledger) }
    }
}
impl Drop for Mapping {
    fn drop(&mut self) {
        unsafe {
            let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                Value: self.view as *mut _,
            });
        }
    }
}
impl Ledger {
    // Exactly one view per process, held for the lifetime of the desktop agent.
    pub fn map(pid: u32, create: bool) -> Result<Mapping> {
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
                OpenFileMappingW(FILE_MAP_ALL_ACCESS.0, false, &name)
                    .context("open daemon input ledger")?
            };
            let view = MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, size);
            use std::os::windows::io::FromRawHandle;
            let owned = std::os::windows::io::OwnedHandle::from_raw_handle(handle.0);
            anyhow::ensure!(!view.Value.is_null(), "map input ledger");
            // New pagefile mappings are zero filled. All members are atomics;
            // the view is page aligned and never unmapped while in use.
            Ok(Mapping {
                _handle: owned,
                view: view.Value as usize,
            })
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
        thread::scope(|scope| {
            thread::Builder::new().name("tunakvm-recovery".into())
                .spawn_scoped(scope, || self.recover_on_thread())?
                .join().map_err(|_| anyhow::anyhow!("recovery thread failed"))?
        })
    }
    fn recover_on_thread(&self) -> Result<()> {
        let cursor = if self.clipped.load(Ordering::Acquire) {
            unsafe { ClipCursor(None) }.map(|_| self.clipped.store(false, Ordering::Release))
        } else {
            Ok(())
        };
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
                injector::send_current(&inputs)
                    == inputs.len() as u32,
                "incomplete key recovery"
            );
        }
        for key in &self.keys {
            key.store(0, Ordering::Release)
        }
        self.buttons.store(0, Ordering::Release);
        cursor?;
        Ok(())
    }
}
