//! Windows 全局单实例互斥锁（Global\TunaKVM_SingleInstance_Mutex）与命名事件唤醒机制：
//! - 严禁启动第二个托盘进程；再次双击图标时仅唤醒并聚焦已运行的 TunaKVM 主窗口（即使此前关闭窗口处于零内存托盘态）。

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use tauri::AppHandle;

    type Handle = *mut c_void;
    const ERROR_ALREADY_EXISTS: u32 = 183;
    const EVENT_MODIFY_STATE: u32 = 0x0002;
    const INFINITE: u32 = 0xFFFF_FFFF;
    const WAIT_OBJECT_0: u32 = 0;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateMutexW(
            lp_mutex_attributes: *const c_void,
            b_initial_owner: i32,
            lp_name: *const u16,
        ) -> Handle;
        fn GetLastError() -> u32;
        fn CreateEventW(
            lp_event_attributes: *const c_void,
            b_manual_reset: i32,
            b_initial_state: i32,
            lp_name: *const u16,
        ) -> Handle;
        fn OpenEventW(dw_desired_access: u32, b_inherit_handle: i32, lp_name: *const u16)
            -> Handle;
        fn SetEvent(h_event: Handle) -> i32;
        fn WaitForSingleObject(h_handle: Handle, dw_milliseconds: u32) -> u32;
        fn CloseHandle(h_object: Handle) -> i32;
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub struct SingleInstanceGuard {
        mutex_handle: usize,
        wake_event: usize,
    }

    impl SingleInstanceGuard {
        pub fn acquire() -> Option<Self> {
            unsafe {
                let global_mutex = to_wide(r"Global\TunaKVM_SingleInstance_Mutex");
                let mut h = CreateMutexW(std::ptr::null(), 0, global_mutex.as_ptr());
                let mut err = GetLastError();

                if h.is_null() {
                    let local_mutex = to_wide(r"Local\TunaKVM_SingleInstance_Mutex");
                    h = CreateMutexW(std::ptr::null(), 0, local_mutex.as_ptr());
                    err = GetLastError();
                }

                if h.is_null() || err == ERROR_ALREADY_EXISTS {
                    if !h.is_null() {
                        CloseHandle(h);
                    }
                    signal_existing_instance();
                    return None;
                }

                let global_event = to_wide(r"Global\TunaKVM_SingleInstance_WakeEvent");
                let mut ev = CreateEventW(std::ptr::null(), 0, 0, global_event.as_ptr());
                if ev.is_null() {
                    let local_event = to_wide(r"Local\TunaKVM_SingleInstance_WakeEvent");
                    ev = CreateEventW(std::ptr::null(), 0, 0, local_event.as_ptr());
                }

                Some(Self {
                    mutex_handle: h as usize,
                    wake_event: ev as usize,
                })
            }
        }

        pub fn start_wake_listener(&self, app: AppHandle) {
            let ev_raw = self.wake_event;
            if ev_raw == 0 {
                return;
            }
            std::thread::spawn(move || loop {
                let res = unsafe { WaitForSingleObject(ev_raw as Handle, INFINITE) };
                if res != WAIT_OBJECT_0 {
                    break;
                }
                let app_for_main = app.clone();
                let _ = app.run_on_main_thread(move || {
                    let _ = crate::tray::open_or_focus_main_window(&app_for_main);
                });
            });
        }
    }

    impl Drop for SingleInstanceGuard {
        fn drop(&mut self) {
            unsafe {
                if self.wake_event != 0 {
                    CloseHandle(self.wake_event as Handle);
                }
                if self.mutex_handle != 0 {
                    CloseHandle(self.mutex_handle as Handle);
                }
            }
        }
    }

    fn signal_existing_instance() {
        unsafe {
            for name in [
                r"Global\TunaKVM_SingleInstance_WakeEvent",
                r"Local\TunaKVM_SingleInstance_WakeEvent",
            ] {
                let wide = to_wide(name);
                let ev = OpenEventW(EVENT_MODIFY_STATE, 0, wide.as_ptr());
                if !ev.is_null() {
                    SetEvent(ev);
                    CloseHandle(ev);
                    return;
                }
            }
        }
    }
}

#[cfg(unix)]
mod non_win {
    use std::fs::{File, OpenOptions};
    use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
    use std::os::unix::net::UnixDatagram;
    use std::path::PathBuf;
    use tauri::AppHandle;

    pub struct SingleInstanceGuard {
        _lock: File,
        socket: UnixDatagram,
        path: PathBuf,
    }

    impl SingleInstanceGuard {
        pub fn acquire() -> Option<Self> {
            match Self::try_acquire() {
                Ok(instance) => instance,
                Err(error) => {
                    eprintln!("TunaKVM single instance failed: {error}");
                    None
                }
            }
        }

        fn try_acquire() -> anyhow::Result<Option<Self>> {
            extern "C" {
                fn getuid() -> u32;
            }
            let uid = unsafe { getuid() };
            let dir = std::env::temp_dir().join(format!("tunakvm-ui-{uid}"));
            let mut builder = std::fs::DirBuilder::new();
            use std::os::unix::fs::DirBuilderExt;
            if let Err(e) = builder.mode(0o700).create(&dir) {
                if e.kind() != std::io::ErrorKind::AlreadyExists {
                    return Err(e.into());
                }
            }
            let meta = dir.symlink_metadata()?;
            anyhow::ensure!(
                meta.is_dir() && meta.uid() == uid && meta.mode() & 0o077 == 0,
                "unsafe UI runtime directory"
            );
            let path = dir.join("wake.sock");
            let lock = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .mode(0o600)
                .open(dir.join("instance.lock"))?;
            match lock.try_lock() {
                Ok(()) => {}
                Err(std::fs::TryLockError::WouldBlock) => {
                    let wake = UnixDatagram::unbound()?;
                    wake.set_nonblocking(true)?;
                    for _ in 0..10 {
                        if wake.send_to(b"open", &path).is_ok() {
                            return Ok(None);
                        }
                        std::thread::sleep(std::time::Duration::from_millis(30));
                    }
                    anyhow::bail!("existing UI did not accept wake event");
                }
                Err(e) => return Err(e.into()),
            }
            if let Ok(old) = path.symlink_metadata() {
                anyhow::ensure!(
                    old.uid() == uid && old.file_type().is_socket(),
                    "unexpected wake path"
                );
                std::fs::remove_file(&path)?;
            }
            let socket = UnixDatagram::bind(&path)?;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
            Ok(Some(Self {
                _lock: lock,
                socket,
                path,
            }))
        }

        pub fn start_wake_listener(&self, app: AppHandle) {
            let Ok(socket) = self.socket.try_clone() else {
                return;
            };
            std::thread::spawn(move || {
                let mut buf = [0u8; 8];
                while let Ok(n) = socket.recv(&mut buf) {
                    if &buf[..n] != b"open" {
                        continue;
                    }
                    let handle = app.clone();
                    let _ = app.run_on_main_thread(move || {
                        let _ = crate::tray::open_or_focus_main_window(&handle);
                    });
                }
            });
        }
    }

    impl Drop for SingleInstanceGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[cfg(windows)]
pub use win::SingleInstanceGuard;

#[cfg(not(windows))]
pub use non_win::SingleInstanceGuard;
