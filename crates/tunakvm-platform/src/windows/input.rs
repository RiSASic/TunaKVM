//! Independent desktop message loop. Safety never waits for networking.
use crate::{
    key_state::{KeyBitmap, KeyStroke},
    traits::*,
};
use anyhow::{bail, Context, Result};
use std::{
    cell::{Cell, RefCell},
    sync::{
        atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
    thread,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;
use windows::{
    core::*,
    Win32::{
        Devices::Display::*,
        Foundation::*,
        Graphics::Gdi::*,
        Security::{Cryptography::*, *},
        System::{LibraryLoader::*, ProcessStatus::*, RemoteDesktop::*, Threading::*},
        UI::{
            HiDpi::*,
            Input::{Ime::*, KeyboardAndMouse::*, *},
            WindowsAndMessaging::*,
        },
    },
};
const MARKER: usize = 0x4c4b564d;
static SHARED: OnceLock<Arc<Native>> = OnceLock::new();
pub(crate) mod ledger;
mod injector;
use injector::DesktopInjector;
mod safety;
use safety::*;
thread_local! {
    static IME_DISABLED:Cell<bool>=const{Cell::new(false)};
    static GUARD:RefCell<Option<Hooks>>=const{RefCell::new(None)};
    static CONSUMED:RefCell<KeyBitmap>=RefCell::new(KeyBitmap::default());
    static PHYSICAL:RefCell<KeyBitmap>=RefCell::new(KeyBitmap::default());
}
enum NativeAction {
    Inject(Packet, Option<[i32; 4]>),
    Unified(tunakvm_protocol::input::InputFrame, Option<[i32; 4]>),
    Place(i32, i32),
    ReleaseInjected,
}
struct NativeCommand {
    action: NativeAction,
    generation: u64,
}
struct Held {
    keys: KeyBitmap,
    buttons: u8,
}
struct Hooks {
    keyboard: HHOOK,
    mouse: HHOOK,
    window: HWND,
    session: bool,
}
impl Drop for Hooks {
    fn drop(&mut self) {
        unsafe {
            if !self.keyboard.is_invalid() {
                if let Err(e) = UnhookWindowsHookEx(self.keyboard) {
                    eprintln!("Unhook keyboard: {e}");
                }
            }
            if !self.mouse.is_invalid() {
                if let Err(e) = UnhookWindowsHookEx(self.mouse) {
                    eprintln!("Unhook mouse: {e}");
                }
            }
            if self.session {
                let _ = WTSUnRegisterSessionNotification(self.window);
            }
            if !self.window.is_invalid() {
                let raw = RAWINPUTDEVICE {
                    usUsagePage: 1,
                    usUsage: 2,
                    dwFlags: RIDEV_REMOVE,
                    hwndTarget: HWND::default(),
                };
                let _ = RegisterRawInputDevices(
                    &[raw, RAWINPUTDEVICE { usUsage: 6, ..raw }],
                    std::mem::size_of::<RAWINPUTDEVICE>() as u32,
                );
                let _ = DestroyWindow(self.window);
            }
            if let Some(n) = SHARED.get() {
                n.revoke();
            }
        }
    }
}
pub struct Native {
    scene_hotkeys: Vec<crate::services::SceneHotkey>,
    forwarding: AtomicBool,
    latched: AtomicBool,
    blocked: AtomicBool,
    safety: Safety,
    ledger: ledger::Mapping,
    injector: AtomicU32,
    workers: Mutex<Vec<thread::JoinHandle<()>>>,
    held: Mutex<Held>,
    commands: std::sync::mpsc::SyncSender<NativeCommand>,
    events: mpsc::Sender<DesktopEvent>,
    thread_id: AtomicU32,
    dx: AtomicI64,
    dy: AtomicI64,
    count: AtomicU64,
    edges: Mutex<Vec<String>>,
    dwell: Duration,
    max_edge_speed: i32,
    topology: Mutex<Vec<Monitor>>,
    thread: Mutex<Option<thread::JoinHandle<()>>>,
}
impl Native {
    pub fn start(
        events: mpsc::Sender<DesktopEvent>,
        edge_side: String,
        dwell_ms: u64,
        max_edge_speed: i32,
        scene_hotkeys: Vec<crate::services::SceneHotkey>,
    ) -> Result<Arc<Self>> {
        unsafe {
            let mut session = 0;
            ProcessIdToSessionId(GetCurrentProcessId(), &mut session)?;
            if session == 0 {
                bail!("input daemon requires logged-in desktop session, not Session 0");
            }
        }
        let (commands, incoming) = std::sync::mpsc::sync_channel(128);
        let n = Arc::new(Self {
            scene_hotkeys,
            forwarding: AtomicBool::new(false),
            latched: AtomicBool::new(false),
            blocked: AtomicBool::new(false),
            safety: Safety::default(),
            ledger: ledger::Ledger::map(std::process::id(), true)?,
            injector: AtomicU32::new(0),
            workers: Mutex::new(Vec::new()),
            held: Mutex::new(Held {
                keys: KeyBitmap::default(),
                buttons: 0,
            }),
            commands,
            events,
            thread_id: AtomicU32::new(0),
            dx: AtomicI64::new(0),
            dy: AtomicI64::new(0),
            count: AtomicU64::new(0),
            edges: Mutex::new(vec![edge_side]),
            dwell: Duration::from_millis(dwell_ms),
            max_edge_speed,
            topology: Mutex::new(Vec::new()),
            thread: Mutex::new(None),
        });
        SHARED
            .set(n.clone())
            .map_err(|_| anyhow::anyhow!("input engine already initialized"))?;
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let c = n.clone();
        let handle = thread::Builder::new()
            .name("tunakvm-input".into())
            .stack_size(512 * 1024)
            .spawn(move || {
                let _guard = WorkerGuard(&c);
                let result = unsafe { c.message_loop(&tx) };
                if let Err(e) = result {
                    let _ = tx.try_send(Err(format!("{e:#}")));
                    c.latched.store(true, Ordering::SeqCst);
                    eprintln!("desktop loop: {e:#}");
                }
                c.thread_id.store(0, Ordering::SeqCst);
            })
            .context("spawn desktop safety thread")?;
        *n.thread.lock().unwrap() = Some(handle);
        rx.recv_timeout(Duration::from_secs(5))
            .context("desktop startup deadline")?
            .map_err(anyhow::Error::msg)?;
        n.start_workers(incoming)?;
        Ok(n)
    }
    fn invoke(&self, action: NativeAction) -> Result<()> {
        let generation = self.input_generation();
        anyhow::ensure!(
            !self.latched.load(Ordering::Acquire),
            "input worker unavailable"
        );
        self.commands
            .try_send(NativeCommand { action, generation })
            .map_err(|_| {self.safety.overflows.fetch_add(1,Ordering::Relaxed);anyhow::anyhow!("injection queue full or closed")})
    }
    fn emit(&self, event: DesktopEvent) {
        self.safety.high_water.fetch_max(self.events.max_capacity()-self.events.capacity(),Ordering::Relaxed);
        if self.events.try_send(event).is_err() {
            self.safety.overflows.fetch_add(1,Ordering::Relaxed);
            self.revoke();
        }
    }
    pub fn take_motion(&self) -> (i32, i32) {
        if let Some(delta)=self.safety.hook_motion() {return delta;}
        (
            self.dx
                .swap(0, Ordering::SeqCst)
                .clamp(i32::MIN as i64, i32::MAX as i64) as i32,
            self.dy
                .swap(0, Ordering::SeqCst)
                .clamp(i32::MIN as i64, i32::MAX as i64) as i32,
        )
    }
    pub fn stop(&self) {
        if self.safety.stop.swap(true, Ordering::AcqRel) {return}
        self.revoke();
        unsafe {
            let _ = PostThreadMessageW(
                self.thread_id.load(Ordering::SeqCst),
                WM_QUIT,
                WPARAM(0),
                LPARAM(0),
            );
        }
        for h in self.workers.lock().unwrap().drain(..) {
            h.thread().unpark();
            let _ = h.join();
        }
        if let Some(h) = self.thread.lock().unwrap().take() {
            let _ = h.join();
        }
    }
    unsafe fn message_loop(
        &self,
        ready: &std::sync::mpsc::SyncSender<std::result::Result<(), String>>,
    ) -> Result<()> {
        self.thread_id.store(GetCurrentThreadId(), Ordering::SeqCst);
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL)?;
        disable_thread_ime()?;
        let instance = GetModuleHandleW(None)?;
        let class = w!("TunaKVMInputSafety");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: class,
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            bail!("RegisterClassW: {}", Error::from_thread());
        }
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("TunaKVM input safety"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .context("CreateWindowExW")?;
        let mut hooks = Hooks {
            keyboard: HHOOK::default(),
            mouse: HHOOK::default(),
            window: hwnd,
            session: false,
        };
        WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION)
            .context("WTSRegisterSessionNotification")?;
        hooks.session = true;
        let raw = RAWINPUTDEVICE {
            usUsagePage: 1,
            usUsage: 2,
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        };
        RegisterRawInputDevices(
            &[raw, RAWINPUTDEVICE { usUsage: 6, ..raw }],
            std::mem::size_of::<RAWINPUTDEVICE>() as u32,
        )
        .context("RegisterRawInputDevices")?;
        *self.topology.lock().unwrap() = topology()?;
        // A hidden top-level window receives display-change broadcasts.
        anyhow::ensure!(
            SetTimer(Some(hwnd), 1, 25, None) != 0,
            "hook liveness timer"
        );
        GUARD.with(|g| *g.borrow_mut() = Some(hooks));
        ready
            .send(Ok(()))
            .map_err(|_| anyhow::anyhow!("startup receiver dropped"))?;
        let mut message = MSG::default();
        loop {
            let result = GetMessageW(&mut message, None, 0, 0);
            if result.0 == -1 {
                bail!("GetMessageW: {}", Error::from_thread());
            }
            if result.0 == 0 {
                break;
            }
            self.safety.hook_alive.store(self.safety.now(),Ordering::Release);
            if message.message == WM_APP + 8 {
                if let Some(k) = self.scene_hotkeys.get(message.wParam.0) {
                    self.emit(DesktopEvent::Scene(k.name.clone()));
                }
                continue;
            }
            if message.message == WM_APP + 7 {
                self.refresh_hooks()?;
                continue;
            }
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        GUARD.with(|g| g.borrow_mut().take());
        Ok(())
    }
}
impl Desktop for Native {
    fn prepare_capture(&self) {
        self.safety.requested.store(true, Ordering::Release);
        self.refresh_async();
    }
    fn capture_ready(&self) -> bool {
        self.safety.installed.load(Ordering::Acquire)
            && self.safety.requested.load(Ordering::Acquire)
            && self.safety.captured.load(Ordering::Acquire)==0
            && neutral()
    }
    fn release_injected(&self) -> Result<()> {
        self.invoke(NativeAction::ReleaseInjected)
    }
    fn input_generation(&self) -> u64 {
        self.safety.generation.load(Ordering::Acquire)
    }
    fn input_routes(&self, available: bool) {
        self.safety.routes.store(available, Ordering::Release);
        self.refresh_async();
    }
    fn secure_desktop_active(&self) -> bool {
        self.safety.locked.load(Ordering::Acquire) || !desktop_active()
    }
    fn sharing_ready(&self) -> bool {
        self.input_ready() && !self.blocked.load(Ordering::Acquire)
    }
    fn input_ready(&self) -> bool {
        !self.latched.load(Ordering::Acquire)
            && !self.safety.locked.load(Ordering::Acquire)
            && !self.safety.cleanup_pending.load(Ordering::Acquire)
            && self.safety.healthy()
            && desktop_active()
    }
    fn arm_input(&self, generation: u64, deadline: Instant, receiving: bool) -> Result<()> {
        anyhow::ensure!(
            self.input_generation() == generation && self.input_ready(),
            "native input unavailable"
        );
        if receiving {
            self.ensure_available()?;
        }
        self.safety.arm(deadline, receiving)?;
        if self.input_generation() != generation {
            self.revoke();
            bail!("lease was revoked");
        }
        Ok(())
    }
    fn set_edges(&self, edges: Vec<String>) -> Result<()> {
        if edges
            .iter()
            .any(|e| !["left", "right", "top", "bottom"].contains(&e.as_str()))
        {
            bail!("invalid edge");
        }
        *self.edges.lock().unwrap() = edges;
        Ok(())
    }
    fn topology(&self) -> Result<Vec<Monitor>> {
        let monitors = self.topology.lock().unwrap().clone();
        if monitors.is_empty() {
            bail!("desktop topology is not initialized");
        }
        Ok(monitors)
    }
    fn place_cursor(&self, x: i32, y: i32) -> Result<()> {
        if unsafe { GetCurrentThreadId() } != self.injector.load(Ordering::SeqCst) {
            return self.invoke(NativeAction::Place(x, y));
        }
        unsafe {
            let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let width = GetSystemMetrics(SM_CXVIRTUALSCREEN);
            let height = GetSystemMetrics(SM_CYVIRTUALSCREEN);
            if width < 2 || height < 2 {
                bail!("invalid virtual desktop dimensions");
            }
            let dx = ((x - left) as i64 * 65535 / (width - 1) as i64).clamp(0, 65535) as i32;
            let dy = ((y - top) as i64 * 65535 / (height - 1) as i64).clamp(0, 65535) as i32;
            let input = INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx,
                        dy,
                        dwFlags: MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_MOVE | MOUSEEVENTF_VIRTUALDESK,
                        dwExtraInfo: MARKER,
                        ..Default::default()
                    },
                },
            };
            if self.send_batch(&[input], false) != 1 {
                self.blocked.store(true, Ordering::SeqCst);
                bail!("absolute cursor placement SendInput failed");
            }
            Ok(())
        }
    }
    fn set_forwarding(&self, active: bool) -> Result<()> {
        if !active {
            self.revoke();
            return Ok(());
        }
        let generation = self.input_generation();
        anyhow::ensure!(
            self.safety.valid()
                && self.safety.installed.load(Ordering::Acquire)
                && !self.safety.receiving.load(Ordering::Acquire),
            "no active controller lease"
        );
        // Commit capture only once the hook thread has verified neutral input.
        anyhow::ensure!(self.capture_ready() && capture_allowed(), "desktop busy");
        let mut point=POINT::default();
        unsafe { GetCursorPos(&mut point)?; }
        self.safety.begin_motion(point);
        self.forwarding.store(true, Ordering::Release);
        if generation != self.input_generation() || !self.safety.valid() {
            self.forwarding.store(false, Ordering::Release);
            bail!("focus cancelled");
        }
        Ok(())
    }
    fn inject_mapped(
        &self,
        frame: &tunakvm_protocol::input::InputFrame,
        bounds: Option<[i32; 4]>,
    ) -> Result<()> {
        if unsafe { GetCurrentThreadId() } != self.injector.load(Ordering::Acquire) {
            return self.invoke(NativeAction::Unified(frame.clone(), bounds));
        }
        if matches!(frame, tunakvm_protocol::input::InputFrame::InputPen { .. }) {
            self.ensure_available()?;
            frame.validate()?;
            let mut pen = PEN.lock().unwrap();
            anyhow::ensure!(!self.latched.load(Ordering::SeqCst), "emergency latch");
            pen.send(frame, bounds)?;
            self.count.fetch_add(1, Ordering::Relaxed);
            return Ok(());
        }
        self.inject_unified(frame)
    }
    fn inject_unified(&self, frame: &tunakvm_protocol::input::InputFrame) -> Result<()> {
        if unsafe { GetCurrentThreadId() } != self.injector.load(Ordering::Acquire) {
            return self.invoke(NativeAction::Unified(frame.clone(), None));
        }
        use tunakvm_protocol::input::InputFrame;
        frame.validate()?;
        match frame {
            InputFrame::InputText { commit_text, .. } => {
                let events: Vec<INPUT> = commit_text
                    .encode_utf16()
                    .flat_map(|unit| {
                        [KEYBD_EVENT_FLAGS(0), KEYEVENTF_KEYUP]
                            .into_iter()
                            .map(move |release| INPUT {
                                r#type: INPUT_KEYBOARD,
                                Anonymous: INPUT_0 {
                                    ki: KEYBDINPUT {
                                        wScan: unit,
                                        dwExtraInfo: MARKER,
                                        dwFlags: KEYEVENTF_UNICODE | release,
                                        ..Default::default()
                                    },
                                },
                            })
                    })
                    .collect();
                if !events.is_empty()
                    && self.send_batch(&events, false)
                        != events.len() as u32
                {
                    anyhow::bail!("Unicode input blocked or incomplete");
                }
                Ok(())
            },
            InputFrame::InputPointer {
                dx,
                dy,
                absolute,
                buttons,
                wheel,
            } => {
                if let Some([x, y]) = absolute {
                    let monitors = self.topology()?;
                    let left = monitors
                        .iter()
                        .map(|m| m.rect[0])
                        .min()
                        .context("desktop empty")?;
                    let top = monitors.iter().map(|m| m.rect[1]).min().unwrap();
                    let right = monitors.iter().map(|m| m.rect[2]).max().unwrap();
                    let bottom = monitors.iter().map(|m| m.rect[3]).max().unwrap();
                    self.place_cursor(
                        left + ((right - left - 1) as f64 * x) as i32,
                        top + ((bottom - top - 1) as f64 * y) as i32,
                    )?;
                } else {
                    self.inject(&Packet::Motion {
                        dx: dx.round() as i32,
                        dy: dy.round() as i32,
                    })?;
                }
                let current = self.status().injected_buttons;
                for bit in 0..5 {
                    if (current ^ buttons) & (1 << bit) != 0 {
                        self.inject(&Packet::Button {
                            button: bit,
                            down: buttons & (1 << bit) != 0,
                        })?;
                    }
                }
                // Unified wheel values are fractions of a detent. Win32 accepts
                // sub-detent deltas but requires separate packets for each axis.
                let [x, y] = wheel.map(|v| (v * 120.0).round() as i32);
                for (vertical, horizontal) in [(y, 0), (0, x)] {
                    if vertical != 0 || horizontal != 0 {
                        self.inject(&Packet::Wheel {
                            vertical,
                            horizontal,
                        })?;
                    }
                }
                Ok(())
            }
            InputFrame::InputKey {
                usage,
                down,
                modifiers,
                ..
            } => {
                let vk = crate::input_codes::hid_vk(*usage)
                    .context("HID usage not mapped by Windows adapter")?;
                let key = Packet::Key {
                    vk,
                    scan: 0,
                    extended: crate::input_codes::extended(vk, *usage),
                    down: *down,
                };
                let mut keys = Vec::with_capacity(5);
                for (mask, modifier) in [(0x11, 0xA2), (0x22, 0xA0), (0x44, 0xA4), (0x88, 0x5B)] {
                    if *modifiers & mask != 0 && modifier != vk {
                        keys.push(Packet::Key {
                            vk: modifier,
                            scan: 0,
                            extended: modifier == 0x5B,
                            down: *down,
                        });
                    }
                }
                keys.push(key);
                if !down {
                    keys.reverse();
                }
                for packet in keys {
                    if let Err(error) = self.inject(&packet) {
                        let _ = self.release();
                        return Err(error);
                    }
                }
                Ok(())
            }
            InputFrame::InputReleaseAll => self.release(),
            _ => anyhow::bail!("touch/pen injection unavailable; capability is false"),
        }
    }
    fn inject_in_display(&self, p: &Packet, bounds: [i32; 4]) -> Result<()> {
        if unsafe { GetCurrentThreadId() } != self.injector.load(Ordering::Acquire) {
            return self.invoke(NativeAction::Inject(p.clone(), Some(bounds)));
        }
        if let Packet::Motion { dx, dy } = p {
            let mut at = POINT::default();
            unsafe {
                GetCursorPos(&mut at)?;
            }
            let x = at.x.saturating_add(*dx).clamp(bounds[0], bounds[2] - 1);
            let y = at.y.saturating_add(*dy).clamp(bounds[1], bounds[3] - 1);
            if (*dx,*dy)==(0,0) {return Ok(())}
            if (x,y)==(at.x.saturating_add(*dx),at.y.saturating_add(*dy)) {
                self.inject(p)?;
                unsafe {GetCursorPos(&mut at)?;}
                if at.x>=bounds[0] && at.x<bounds[2] && at.y>=bounds[1] && at.y<bounds[3] {return Ok(())}
            }
            self.place_cursor(x, y)
        } else {
            self.inject(p)
        }
    }
    fn inject(&self, p: &Packet) -> Result<()> {
        if unsafe { GetCurrentThreadId() } != self.injector.load(Ordering::SeqCst) {
            return self.invoke(NativeAction::Inject(p.clone(), None));
        }
        if self.latched.load(Ordering::SeqCst) {
            bail!("input disabled by emergency latch");
        }
        let mut held = self.held.lock().unwrap();
        let normalized;
        let p = if let Packet::Key{vk,scan,extended,down}=*p {
            let key = resolve_key(KeyStroke{vk,scan,extended});
            let original=held.keys.original(key);
            if !down && original.is_none() {return Ok(())}
            let k=original.unwrap_or(key);
            normalized=Packet::Key{vk:k.vk,scan:k.scan,extended:k.extended,down};
            &normalized
        } else { p };
        unsafe {
            let input = packet_input(p)?;
            let n = self.send_batch(&[input], false);
            if n != 1 {
                self.blocked.store(true, Ordering::SeqCst);
                bail!("SendInput failed (possibly UIPI): {}", Error::from_thread());
            }
            self.ledger.record(p);
            self.blocked.store(false, Ordering::SeqCst);
            self.count.fetch_add(1, Ordering::Relaxed);
            match p {
                Packet::Key {
                    vk,
                    scan,
                    extended,
                    down,
                } => {
                    held.keys.update(
                        KeyStroke {
                            vk: *vk,
                            scan: *scan,
                            extended: *extended,
                        },
                        *down,
                    );
                }
                Packet::Button { button, down } => {
                    if *down {
                        held.buttons |= 1 << button;
                    } else {
                        held.buttons &= !(1 << button);
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
    fn release(&self) -> Result<()> {
        if unsafe { GetCurrentThreadId() } != self.injector.load(Ordering::SeqCst) {
            // Revoke clears every queued command. The worker cleans its own ledger
            // before processing the next generation, even if its FIFO was full.
            self.revoke();
            return Ok(());
        }
        PEN.lock().unwrap().reset();
        let mut held = self.held.lock().unwrap();
        let mut errors = Vec::new();
        for k in held.keys.pressed() {
            let p = Packet::Key {
                vk: k.vk,
                scan: k.scan,
                extended: k.extended,
                down: false,
            };
            unsafe {
                let input = packet_input(&p)?;
                if self.send_batch(&[input], true) == 1 {
                    self.ledger.record(&p);
                    held.keys.update(k, false);
                } else {
                    errors.push(format!("key {} release failed", k.vk));
                }
            }
        }
        for b in 0..5 {
            if held.buttons & (1 << b) != 0 {
                unsafe {
                    let input = packet_input(&Packet::Button {
                        button: b,
                        down: false,
                    })?;
                    if self.send_batch(&[input], true) == 1 {
                        self.ledger.record(&Packet::Button {
                            button: b,
                            down: false,
                        });
                        held.buttons &= !(1 << b);
                    } else {
                        errors.push(format!("button {b} release failed"));
                    }
                }
            }
        }
        if !errors.is_empty() {
            self.blocked.store(true, Ordering::SeqCst);
            bail!("{}", errors.join("; "));
        }
        Ok(())
    }
    fn test_emergency_hotkey(&self) -> Result<()> {
        bail!("physical Ctrl+Alt+F12 required; synthetic input is bypassed")
    }
    fn emergency(&self) -> Result<()> {
        self.escape();
        Ok(())
    }
    fn status(&self) -> DesktopStatus {
        let h = self.held.lock().unwrap();
        DesktopStatus {
            captured_keys: self.safety.captured.load(Ordering::Relaxed),
            injected_keys: h.keys.count(),
            injected_buttons: h.buttons,
            injected_events: self.count.load(Ordering::Relaxed),
            uipi_blocked: self.blocked.load(Ordering::Relaxed),
            emergency_latched: self.latched.load(Ordering::SeqCst),
        }
    }
    fn memory_bytes(&self) -> Result<u64> {
        unsafe {
            let mut m = PROCESS_MEMORY_COUNTERS::default();
            GetProcessMemoryInfo(
                GetCurrentProcess(),
                &mut m,
                std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            )?;
            Ok(m.WorkingSetSize as u64)
        }
    }
    fn protect_secret(&self, b: &[u8]) -> Result<Vec<u8>> {
        crypt(b, true)
    }
    fn unprotect_secret(&self, b: &[u8]) -> Result<Vec<u8>> {
        crypt(b, false)
    }
}
impl Drop for Native {
    fn drop(&mut self) {
        let _ = self.release();
    }
}
pub fn crypt(b: &[u8], protect: bool) -> Result<Vec<u8>> {
    unsafe {
        let input = CRYPT_INTEGER_BLOB {
            cbData: b.len() as u32,
            pbData: b.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB::default();
        if protect {
            CryptProtectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )?;
        } else {
            CryptUnprotectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )?;
        }
        let result = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(output.pbData.cast())));
        Ok(result)
    }
}
fn resolve_key(key:KeyStroke)->KeyStroke {
    let mut key=key.canonical();
    if key.scan==0 {
        let code=unsafe {MapVirtualKeyW(key.vk as u32,MAPVK_VK_TO_VSC_EX)};
        key.scan=(code&255) as u16;
        key.extended |= code >> 8 == 0xe0 || matches!(key.vk,0x21..=0x28 | 0x2d | 0x2e | 0x6f | 0x5d);
    }
    key
}
unsafe fn packet_input(p: &Packet) -> Result<INPUT> {
    let mut input = INPUT::default();
    match p {
        Packet::Key {
            vk,
            scan,
            extended,
            down,
        } => {
            if *vk > 255 {
                bail!("invalid VK");
            }
            let key=resolve_key(KeyStroke{vk:*vk,scan:*scan,extended:*extended});
            let scan=key.scan;
            let mut flags = KEYBD_EVENT_FLAGS(0);
            if !down {
                flags |= KEYEVENTF_KEYUP;
            }
            if key.extended {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            if scan != 0 {
                flags |= KEYEVENTF_SCANCODE;
            }
            input.r#type = INPUT_KEYBOARD;
            input.Anonymous.ki = KEYBDINPUT {
                wVk: if scan == 0 {
                    VIRTUAL_KEY(key.vk)
                } else {
                    VIRTUAL_KEY(0)
                },
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: MARKER,
            };
        }
        Packet::Motion { dx, dy } => {
            input.r#type = INPUT_MOUSE;
            input.Anonymous.mi = MOUSEINPUT {
                dx: *dx,
                dy: *dy,
                dwFlags: MOUSEEVENTF_MOVE,
                dwExtraInfo: MARKER,
                ..Default::default()
            };
        }
        Packet::Wheel {
            vertical,
            horizontal,
        } => {
            if *vertical != 0 && *horizontal != 0 {
                bail!("wheel axes require independent packets");
            }
            input.r#type = INPUT_MOUSE;
            input.Anonymous.mi = MOUSEINPUT {
                mouseData: if *vertical != 0 {
                    *vertical as u32
                } else {
                    *horizontal as u32
                },
                dwFlags: if *vertical != 0 {
                    MOUSEEVENTF_WHEEL
                } else {
                    MOUSEEVENTF_HWHEEL
                },
                dwExtraInfo: MARKER,
                ..Default::default()
            };
        }
        Packet::Button { button, down } => {
            let (a, b, data) = match button {
                0 => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, 0),
                1 => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0),
                2 => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, 0),
                3 => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 1),
                4 => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 2),
                _ => bail!("invalid mouse button"),
            };
            input.r#type = INPUT_MOUSE;
            input.Anonymous.mi = MOUSEINPUT {
                mouseData: data,
                dwFlags: if *down { a } else { b },
                dwExtraInfo: MARKER,
                ..Default::default()
            };
        }
    }
    Ok(input)
}
unsafe extern "system" fn wndproc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if let Some(n) = SHARED.get() {
        match msg {
            WM_TIMER => {
                n.safety.hook_alive.store(n.safety.now(), Ordering::Release);
                return LRESULT(0);
            }
            WM_WTSSESSION_CHANGE => {
                if w.0 as u32 == WTS_SESSION_UNLOCK
                    || w.0 as u32 == WTS_CONSOLE_CONNECT
                    || w.0 as u32 == WTS_SESSION_LOCK
                    || w.0 as u32 == WTS_CONSOLE_DISCONNECT
                    || w.0 as u32 == WTS_REMOTE_CONNECT
                    || w.0 as u32 == WTS_REMOTE_DISCONNECT
                    || w.0 as u32 == WTS_SESSION_LOGOFF
                {
                    n.safety.locked.store(
                        !matches!(
                            w.0 as u32,
                            WTS_SESSION_UNLOCK | WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT
                        ),
                        Ordering::Release,
                    );
                    n.revoke();
                    let locked = n.safety.locked.load(Ordering::Acquire);
                    tracing::info!(event="input_session_changed", secure_desktop_active=locked);
                    if locked { n.emit(DesktopEvent::SessionLocked); }
                }
                return LRESULT(0);
            }
            WM_INPUT => {
                let mut size = std::mem::size_of::<RAWINPUT>() as u32;
                let mut raw = RAWINPUT::default();
                let got = GetRawInputData(
                    HRAWINPUT(l.0 as *mut _),
                    RID_INPUT,
                    Some((&mut raw as *mut RAWINPUT).cast()),
                    &mut size,
                    std::mem::size_of::<RAWINPUTHEADER>() as u32,
                );
                if got == u32::MAX {
                    eprintln!("GetRawInputData: {}", Error::from_thread());
                } else if raw.header.hDevice.is_invalid() {
                    // Software input without a hardware device cannot produce a crossing.
                } else if raw.header.dwType == RIM_TYPEKEYBOARD.0
                    && !n.safety.installed.load(Ordering::Acquire)
                {
                    raw_keyboard(n, raw.data.keyboard);
                } else if raw.header.dwType == RIM_TYPEMOUSE.0 {
                    let m = raw.data.mouse;
                    if m.usFlags.0 & MOUSE_MOVE_ABSOLUTE.0 == 0
                        && m.ulExtraInformation != MARKER as u32
                    {
                        if n.forwarding.load(Ordering::Acquire) && n.safety.valid() {
                            if (m.lLastX!=0 || m.lLastY!=0) && n.safety.raw_motion() {
                            n.dx.fetch_add(m.lLastX as i64, Ordering::Relaxed);
                            n.dy.fetch_add(m.lLastY as i64, Ordering::Relaxed); }
                        } else if (m.lLastX != 0 || m.lLastY != 0)
                            && n.safety.routes.load(Ordering::Acquire)
                            && !n.safety.requested.load(Ordering::Acquire)
                            && !n.latched.load(Ordering::Acquire)
                            && m.ulExtraInformation != MARKER as u32
                        {
                            // Only physical relative motion can reclaim a tablet lease.
                            let generation = n.input_generation();
                            if n.safety.receiving.load(Ordering::Acquire) {
                                if !n.safety.motion_reported.swap(true, Ordering::AcqRel) {
                                    n.emit(DesktopEvent::LocalMouseMotion(generation));
                                }
                            } else {
                                let mut pt = POINT::default();
                                if GetCursorPos(&mut pt).is_ok() {
                                    n.safety.observe(pt, m.lLastX, m.lLastY);
                                }
                            }
                        }
                    }
                }
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED => {
                n.safety.dirty.store(true, Ordering::Release);
            }
            _ => {}
        }
    }
    DefWindowProcW(h, msg, w, l)
}
pub fn dpi_init() -> Result<()> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
            .context("Per-monitor DPI V2 initialization")
    }
}
pub fn cached_topology() -> Result<Vec<Monitor>> {
    SHARED.get().context("input unavailable")?.topology()
}
pub fn topology() -> Result<Vec<Monitor>> {
    unsafe {
        let mut path_count = 0;
        let mut mode_count = 0;
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
            .ok()
            .context("GetDisplayConfigBufferSizes")?;
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            None,
        )
        .ok()
        .context("QueryDisplayConfig")?;
        let mut result = Vec::<Monitor>::new();
        unsafe extern "system" fn callback(h: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> BOOL {
            let out = &mut *(l.0 as *mut Vec<Monitor>);
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
            if !GetMonitorInfoW(h, (&mut info as *mut MONITORINFOEXW).cast()).as_bool() {
                return BOOL(0);
            }
            let r = info.monitorInfo.rcMonitor;
            // Per-monitor-V2 window DPI avoids loading Shcore and its COM dependencies.
            if disable_thread_ime().is_err() {
                return BOOL(0);
            }
            let probe = match CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                r.left + 1,
                r.top + 1,
                1,
                1,
                None,
                None,
                None,
                None,
            ) {
                Ok(w) => w,
                Err(_) => return BOOL(0),
            };
            let x = GetDpiForWindow(probe);
            let y = x;
            if DestroyWindow(probe).is_err() || x == 0 {
                return BOOL(0);
            }
            let end = info
                .szDevice
                .iter()
                .position(|x| *x == 0)
                .unwrap_or(info.szDevice.len());
            out.push(Monitor {
                name: String::from_utf16_lossy(&info.szDevice[..end]),
                rect: [r.left, r.top, r.right, r.bottom],
                physical: [(r.right - r.left) as u32, (r.bottom - r.top) as u32],
                dpi: [x, y],
                primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
                refresh_hz: {
                    let mut mode = DEVMODEW {
                        dmSize: std::mem::size_of::<DEVMODEW>() as u16,
                        ..Default::default()
                    };
                    if EnumDisplaySettingsW(
                        PCWSTR(info.szDevice.as_ptr()),
                        ENUM_CURRENT_SETTINGS,
                        &mut mode,
                    )
                    .as_bool()
                    {
                        mode.dmDisplayFrequency.max(24)
                    } else {
                        60
                    }
                },
            });
            BOOL(1)
        }
        EnumDisplayMonitors(
            None,
            None,
            Some(callback),
            LPARAM(&mut result as *mut _ as isize),
        )
        .ok()
        .context("EnumDisplayMonitors/DPI")?;
        for path in paths.iter().take(path_count as usize) {
            let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            source.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                adapterId: path.sourceInfo.adapterId,
                id: path.sourceInfo.id,
            };
            if DisplayConfigGetDeviceInfo(&mut source.header) == 0 {
                let end = source
                    .viewGdiDeviceName
                    .iter()
                    .position(|c| *c == 0)
                    .unwrap_or(source.viewGdiDeviceName.len());
                let name = String::from_utf16_lossy(&source.viewGdiDeviceName[..end]);
                let rate = path.targetInfo.refreshRate;
                if rate.Denominator != 0 {
                    if let Some(m) = result.iter_mut().find(|m| m.name == name) {
                        m.refresh_hz = ((rate.Numerator as u64 + rate.Denominator as u64 / 2)
                            / rate.Denominator as u64)
                            as u32;
                    }
                }
            }
        }
        if result.is_empty() {
            bail!("no active desktop monitors");
        }
        Ok(result)
    }
}

fn check_integrity() -> Result<()> {
    unsafe {
        let foreground = GetForegroundWindow();
        if foreground.is_invalid() {
            return Ok(());
        }
        let mut pid = 0;
        GetWindowThreadProcessId(foreground, Some(&mut pid));
        if pid == 0 {
            return Ok(());
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
            .context("query foreground integrity")?;
        let result = (|| -> Result<()> {
            let own = integrity(GetCurrentProcess())?;
            let target = integrity(process)?;
            if target > own {
                bail!("UIPI: foreground integrity {target} exceeds daemon {own}");
            }
            Ok(())
        })();
        let _ = CloseHandle(process);
        result
    }
}
unsafe fn integrity(process: HANDLE) -> Result<u32> {
    let mut token = HANDLE::default();
    OpenProcessToken(process, TOKEN_QUERY, &mut token)?;
    let result = (|| -> Result<u32> {
        let mut n = 0;
        let mut data = [0usize; 128];
        GetTokenInformation(
            token,
            TokenIntegrityLevel,
            Some(data.as_mut_ptr().cast()),
            std::mem::size_of_val(&data) as u32,
            &mut n,
        )?;
        let sid = (*(data.as_ptr() as *const TOKEN_MANDATORY_LABEL)).Label.Sid;
        let count = *GetSidSubAuthorityCount(sid);
        Ok(*GetSidSubAuthority(sid, (count - 1) as u32))
    })();
    let _ = CloseHandle(token);
    result
}

pub fn safety_status() -> Result<serde_json::Value> {
    unsafe {
        let mut session = 0;
        ProcessIdToSessionId(GetCurrentProcessId(), &mut session)?;
        if session == 0 {
            bail!("safety-status requires the logged-in desktop session");
        }
        let mut rect = RECT::default();
        GetClipCursor(&mut rect)?;
        let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let bounds = [
            left,
            top,
            left + GetSystemMetrics(SM_CXVIRTUALSCREEN),
            top + GetSystemMetrics(SM_CYVIRTUALSCREEN),
        ];
        let clip = [rect.left, rect.top, rect.right, rect.bottom];
        let down = (1..256)
            .filter(|k| GetAsyncKeyState(*k) < 0)
            .collect::<Vec<_>>();
        Ok(
            serde_json::json!({"session_id":session,"clip":clip,"desktop":bounds,"clip_unrestricted":clip==bounds,"down_virtual_keys":down}),
        )
    }
}

fn disable_thread_ime() -> Result<()> {
    IME_DISABLED.with(|disabled| {
        if !disabled.get() {
            unsafe {
                ImmDisableIME(GetCurrentThreadId())
                    .ok()
                    .context("disable IME for non-text daemon thread")?;
            }
            disabled.set(true);
        }
        Ok(())
    })
}

// Only one pen is active. Destroying the synthetic device also ends any
// outstanding contact on focus loss or emergency release.
struct PenDevice {
    handle: usize,
    contact: bool,
}
static PEN: Mutex<PenDevice> = Mutex::new(PenDevice {
    handle: 0,
    contact: false,
});
impl PenDevice {
    fn reset(&mut self) {
        use windows::Win32::UI::Controls::*;
        if self.handle != 0 {
            unsafe {
                DestroySyntheticPointerDevice(HSYNTHETICPOINTERDEVICE(self.handle as _));
            }
            self.handle = 0;
        }
        self.contact = false;
    }
    fn send(
        &mut self,
        frame: &tunakvm_protocol::input::InputFrame,
        bounds: Option<[i32; 4]>,
    ) -> Result<()> {
        use windows::Win32::UI::{Controls::*, Input::Pointer::*};
        let tunakvm_protocol::input::InputFrame::InputPen {
            x,
            y,
            pressure,
            tilt_x,
            tilt_y,
            hover,
            tip_down,
            rotation,
            buttons,
            eraser,
            ..
        } = *frame
        else {
            bail!("expected pen")
        };
        let [l, t, r, b] = bounds.unwrap_or_else(|| unsafe {
            [
                0,
                0,
                GetSystemMetrics(SM_CXSCREEN),
                GetSystemMetrics(SM_CYSCREEN),
            ]
        });
        anyhow::ensure!(r > l && b > t, "invalid pen bounds");
        let down = tip_down.unwrap_or(!hover && pressure > 0.);
        if !down && !hover && !self.contact {
            self.reset();
            return Ok(());
        }
        if self.handle == 0 {
            self.handle = unsafe { CreateSyntheticPointerDevice(PT_PEN, 1, POINTER_FEEDBACK_NONE)? }
                .0 as usize;
        }
        let mut pen = POINTER_PEN_INFO::default();
        let pi = &mut pen.pointerInfo;
        pi.pointerType = PT_PEN;
        pi.pointerId = 1;
        pi.ptPixelLocation = POINT {
            x: l + ((r - l - 1) as f64 * x).round() as i32,
            y: t + ((b - t - 1) as f64 * y).round() as i32,
        };
        pi.pointerFlags = match (self.contact, down) {
            (true, false) => POINTER_FLAG_UP,
            (false, false) => POINTER_FLAG_UPDATE | POINTER_FLAG_INRANGE,
            (prev, true) => {
                (if prev {
                    POINTER_FLAG_UPDATE
                } else {
                    POINTER_FLAG_DOWN
                }) | POINTER_FLAG_INRANGE
                    | POINTER_FLAG_INCONTACT
            }
        };
        pen.penMask = PEN_MASK_PRESSURE | PEN_MASK_TILT_X | PEN_MASK_TILT_Y;
        pen.pressure = if down {
            (pressure * 1024.).round() as u32
        } else {
            0
        };
        if let Some(angle) = rotation {
            pen.penMask |= PEN_MASK_ROTATION;
            pen.rotation = angle.round().rem_euclid(360.) as u32;
        }
        pen.tiltX = tilt_x.round() as i32;
        pen.tiltY = tilt_y.round() as i32;
        if eraser {
            pen.penFlags |= PEN_FLAG_ERASER | PEN_FLAG_INVERTED;
        }
        if buttons & 32 != 0 {
            pen.penFlags |= PEN_FLAG_BARREL;
        }
        let info = POINTER_TYPE_INFO {
            r#type: PT_PEN,
            Anonymous: POINTER_TYPE_INFO_0 { penInfo: pen },
        };
        unsafe {
            InjectSyntheticPointerInput(HSYNTHETICPOINTERDEVICE(self.handle as _), &[info])?;
        }
        self.contact = down;
        Ok(())
    }
}

#[cfg(test)]
mod ownership_tests {
    use super::*;
    #[test]
    fn injection_uses_e0_and_symmetric_release() {
        for vk in [0xa3,0xa5,0x25,0x26,0x27,0x28,0x2d,0x2e,0x5b,0x5c] {
            for down in [false,true] {
                unsafe {
                    let k=packet_input(&Packet::Key{vk,down,scan:0,extended:false}).unwrap().Anonymous.ki;
                    assert_ne!(k.wScan,0);
                    assert!(k.dwFlags.contains(KEYEVENTF_EXTENDEDKEY | KEYEVENTF_SCANCODE));
                    assert_eq!(k.dwFlags.contains(KEYEVENTF_KEYUP),!down);
                    assert_eq!(k.dwExtraInfo,MARKER);
                }
            }
        }
    }
    #[test]
    fn relative_motion_not_absolute() {
        unsafe {
            let m=packet_input(&Packet::Motion{dx:-1,dy:2}).unwrap().Anonymous.mi;
            assert_eq!(m.dwFlags,MOUSEEVENTF_MOVE);
            assert_eq!((m.dx,m.dy),(-1,2));
        }
    }
}
