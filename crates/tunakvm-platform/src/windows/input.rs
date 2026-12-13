//! Independent desktop message loop. Safety never waits for networking.
use crate::{
    key_state::{KeyBitmap, KeyStroke},
    traits::*,
};
use anyhow::{bail, Context, Result};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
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
thread_local! { static IME_DISABLED:Cell<bool>=const{Cell::new(false)}; static GUARD:RefCell<Option<Hooks>>=const{RefCell::new(None)}; static EDGE:RefCell<Option<(String,Instant)>>=const{RefCell::new(None)}; static LAST_HOOK_PT:Cell<Option<(i32,i32)>>=const{Cell::new(None)}; }
enum NativeAction {
    Focus(bool),
    Inject(Packet),
    Release,
    Place(i32, i32),
    Hotkey,
}
impl NativeAction {
    fn cleanup(&self) -> bool {
        matches!(self, Self::Focus(false) | Self::Release)
    }
}
struct NativeCommand {
    action: NativeAction,
    reply: std::sync::mpsc::SyncSender<std::result::Result<(), String>>,
}
struct Held {
    keys: KeyBitmap,
    buttons: u8,
}
struct Hooks {
    keyboard: HHOOK,
    mouse: HHOOK,
    window: HWND,
    emergency_hotkey: bool,
    switch_hotkey: bool,
    scene_hotkeys: Vec<i32>,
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
            if self.emergency_hotkey {
                let _ = UnregisterHotKey(Some(self.window), 1);
            }
            if self.switch_hotkey {
                let _ = UnregisterHotKey(Some(self.window), 2);
            }
            for id in &self.scene_hotkeys {
                let _ = UnregisterHotKey(Some(self.window), *id);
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
                let _ =
                    RegisterRawInputDevices(&[raw], std::mem::size_of::<RAWINPUTDEVICE>() as u32);
                let _ = DestroyWindow(self.window);
            }
            if let Err(e) = ClipCursor(None) {
                eprintln!("ClipCursor release: {e}");
            }
        }
    }
}
pub struct Native {
    scene_hotkeys: Vec<crate::services::SceneHotkey>,
    forwarding: AtomicBool,
    latched: AtomicBool,
    blocked: AtomicBool,
    captured: Mutex<KeyBitmap>,
    held: Mutex<Held>,
    commands: Mutex<VecDeque<NativeCommand>>,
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
        let n = Arc::new(Self {
            scene_hotkeys,
            forwarding: AtomicBool::new(false),
            latched: AtomicBool::new(false),
            blocked: AtomicBool::new(false),
            captured: Mutex::new(KeyBitmap::default()),
            held: Mutex::new(Held {
                keys: KeyBitmap::default(),
                buttons: 0,
            }),
            commands: Mutex::new(VecDeque::new()),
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
                let result = unsafe { c.message_loop(&tx) };
                if let Err(e) = result {
                    let _ = tx.try_send(Err(format!("{e:#}")));
                    c.latched.store(true, Ordering::SeqCst);
                    eprintln!("desktop loop: {e:#}");
                }
                let _ = c.release();
                c.forwarding.store(false, Ordering::SeqCst);
                c.latched.store(true, Ordering::SeqCst);
                c.thread_id.store(0, Ordering::SeqCst);
                for command in c.commands.lock().unwrap().drain(..) {
                    let _ = command.reply.try_send(Err("desktop thread stopped".into()));
                }
            })
            .context("spawn desktop safety thread")?;
        *n.thread.lock().unwrap() = Some(handle);
        rx.recv_timeout(Duration::from_secs(5))
            .context("desktop startup deadline")?
            .map_err(anyhow::Error::msg)?;
        Ok(n)
    }
    fn invoke(&self, action: NativeAction) -> Result<()> {
        let cleanup = action.cleanup();
        if self.latched.load(Ordering::SeqCst) {
            if cleanup {
                return Ok(());
            }
            bail!("input disabled by emergency latch");
        }
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let id = {
            let mut commands = self.commands.lock().unwrap();
            let id = self.thread_id.load(Ordering::SeqCst);
            if id == 0 {
                bail!("desktop thread stopped");
            }
            if commands.len() >= 128 {
                bail!("desktop command queue full");
            }
            commands.push_back(NativeCommand { action, reply: tx });
            id
        };
        unsafe {
            PostThreadMessageW(id, WM_APP + 7, WPARAM(0), LPARAM(0))
                .context("wake desktop command queue")?;
        }
        match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => {
                if cleanup && self.latched.load(Ordering::SeqCst) {
                    Ok(())
                } else {
                    Err(anyhow::anyhow!(e))
                }
            }
            Err(e) => {
                self.forwarding.store(false, Ordering::SeqCst);
                self.latched.store(true, Ordering::SeqCst);
                unsafe {
                    let _ = PostThreadMessageW(id, WM_APP + 1, WPARAM(0), LPARAM(0));
                }
                bail!("desktop command deadline: {e}");
            }
        }
    }
    fn run_commands(&self) {
        loop {
            let command = self.commands.lock().unwrap().pop_front();
            let Some(command) = command else {
                break;
            };
            let result = match command.action {
                NativeAction::Focus(active) => self.set_forwarding(active),
                NativeAction::Inject(p) => self.inject(&p),
                NativeAction::Release => self.release(),
                NativeAction::Place(x, y) => self.place_cursor(x, y),
                NativeAction::Hotkey => self.test_emergency_hotkey(),
            };
            let _ = command.reply.try_send(result.map_err(|e| format!("{e:#}")));
        }
    }
    fn emit(&self, event: DesktopEvent) {
        if self.events.try_send(event).is_err() {
            self.latched.store(true, Ordering::SeqCst);
            self.forwarding.store(false, Ordering::SeqCst);
            unsafe {
                if let Err(e) = ClipCursor(None) {
                    eprintln!("overflow cursor release: {e}");
                }
                let _ = PostThreadMessageW(
                    self.thread_id.load(Ordering::SeqCst),
                    WM_APP + 1,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }
    pub fn take_motion(&self) -> (i32, i32) {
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
        self.forwarding.store(false, Ordering::SeqCst);
        let _ = self.release();
        unsafe {
            let _ = PostThreadMessageW(
                self.thread_id.load(Ordering::SeqCst),
                WM_QUIT,
                WPARAM(0),
                LPARAM(0),
            );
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
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance.into()),
            None,
        )
        .context("CreateWindowExW")?;
        let mut hooks = Hooks {
            keyboard: HHOOK::default(),
            mouse: HHOOK::default(),
            window: hwnd,
            emergency_hotkey: false,
            switch_hotkey: false,
            scene_hotkeys: Vec::new(),
            session: false,
        };
        // RegisterHotKey may collide with OEM tools (e.g. Intel Graphics Command Center on Ctrl+Alt+F12).
        // The low-level WH_KEYBOARD_LL hook below always enforces Ctrl+Alt+F12 and Ctrl+Alt+F11 reliably,
        // so hotkey registration conflicts degrade to a warning instead of aborting daemon startup.
        if RegisterHotKey(
            Some(hwnd),
            1,
            MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
            VK_F12.0 as u32,
        )
        .is_ok()
        {
            hooks.emergency_hotkey = true;
        } else {
            eprintln!("warning: Ctrl+Alt+F12 already registered by another app; using WH_KEYBOARD_LL fallback");
        }
        if RegisterHotKey(
            Some(hwnd),
            2,
            MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
            VK_F11.0 as u32,
        )
        .is_ok()
        {
            hooks.switch_hotkey = true;
        } else {
            eprintln!("warning: Ctrl+Alt+F11 already registered by another app; using WH_KEYBOARD_LL fallback");
        }
        for (i, key) in self.scene_hotkeys.iter().enumerate() {
            let id = 100 + i as i32;
            if RegisterHotKey(
                Some(hwnd),
                id,
                HOT_KEY_MODIFIERS(key.modifiers) | MOD_NOREPEAT,
                key.key,
            )
            .is_ok()
            {
                hooks.scene_hotkeys.push(id);
            } else {
                eprintln!(
                    "warning: scene hotkey {} already registered; skipping",
                    key.name
                );
            }
        }
        WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION)
            .context("WTSRegisterSessionNotification")?;
        hooks.session = true;
        let raw = RAWINPUTDEVICE {
            usUsagePage: 1,
            usUsage: 2,
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        };
        RegisterRawInputDevices(&[raw], std::mem::size_of::<RAWINPUTDEVICE>() as u32)
            .context("RegisterRawInputDevices")?;
        *self.topology.lock().unwrap() = topology()?;
        hooks.keyboard =
            SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_hook), Some(instance.into()), 0)
                .context("keyboard hook")?;
        hooks.mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), Some(instance.into()), 0)
            .context("mouse hook")?;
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
            if message.message == WM_APP + 1 {
                self.escape();
                continue;
            }
            if message.message == WM_APP + 7 {
                self.run_commands();
                continue;
            }
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        GUARD.with(|g| g.borrow_mut().take());
        Ok(())
    }
    fn escape(&self) {
        // Recoverable emergency release: immediately drop forwarding, unclip cursor,
        // stop takeover video, and notify core runtime to release remote/local leases,
        // WITHOUT killing the desktop message loop or permanently latching the daemon.
        self.forwarding.store(false, Ordering::SeqCst);
        unsafe {
            if let Err(e) = ClipCursor(None) {
                eprintln!("emergency cursor release: {e}");
            }
        }
        EDGE.with(|edge| *edge.borrow_mut() = None);
        LAST_HOOK_PT.with(|pt| pt.set(None));
        super::video::emergency_stop();
        let _ = self.events.try_send(DesktopEvent::Emergency);
        *self.captured.lock().unwrap() = KeyBitmap::default();
    }
}
impl Desktop for Native {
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
        if unsafe { GetCurrentThreadId() } != self.thread_id.load(Ordering::SeqCst) {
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
            if SendInput(&[input], std::mem::size_of::<INPUT>() as i32) != 1 {
                self.blocked.store(true, Ordering::SeqCst);
                bail!("absolute cursor placement SendInput failed");
            }
            Ok(())
        }
    }
    fn set_forwarding(&self, active: bool) -> Result<()> {
        if unsafe { GetCurrentThreadId() } != self.thread_id.load(Ordering::SeqCst) {
            return self.invoke(NativeAction::Focus(active));
        }
        // Dwell belongs to one focus lease. Never carry a pending crossing
        // through ClipCursor capture or release on this hook thread.
        EDGE.with(|edge| *edge.borrow_mut() = None);
        if active && self.latched.load(Ordering::SeqCst) {
            bail!("emergency latch active; restart daemon to re-enable capture");
        }
        if active {
            let captured = self.captured.lock().unwrap().pressed();
            for k in captured {
                unsafe {
                    let input = packet_input(&Packet::Key {
                        vk: k.vk,
                        scan: k.scan,
                        extended: k.extended,
                        down: false,
                    })?;
                    if SendInput(&[input], std::mem::size_of::<INPUT>() as i32) != 1 {
                        bail!("local modifier reset before capture failed");
                    }
                }
            }
        }
        if !active {
            self.forwarding.store(false, Ordering::SeqCst);
        }
        self.dx.store(0, Ordering::SeqCst);
        self.dy.store(0, Ordering::SeqCst);
        unsafe {
            if active {
                if self.latched.load(Ordering::SeqCst) {
                    bail!("focus cancelled by emergency");
                }
                let mut p = POINT::default();
                GetCursorPos(&mut p)?;
                let rect = RECT {
                    left: p.x,
                    top: p.y,
                    right: p.x + 1,
                    bottom: p.y + 1,
                };
                ClipCursor(Some(&rect)).context("ClipCursor capture")?;
                self.forwarding.store(true, Ordering::SeqCst);
                if self.latched.load(Ordering::SeqCst) {
                    self.forwarding.store(false, Ordering::SeqCst);
                    ClipCursor(None)?;
                    bail!("focus cancelled by emergency");
                }
            } else {
                ClipCursor(None).context("ClipCursor release")?;
            }
        }
        Ok(())
    }
    fn inject_mapped(
        &self,
        frame: &tunakvm_protocol::input::InputFrame,
        bounds: Option<[i32; 4]>,
    ) -> Result<()> {
        if matches!(frame, tunakvm_protocol::input::InputFrame::InputPen { .. }) {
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
        use tunakvm_protocol::input::InputFrame;
        frame.validate()?;
        match frame {
            InputFrame::InputText { commit_text, .. } => unsafe {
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
                                        dwFlags: KEYEVENTF_UNICODE | release,
                                        ..Default::default()
                                    },
                                },
                            })
                    })
                    .collect();
                if !events.is_empty()
                    && SendInput(&events, std::mem::size_of::<INPUT>() as i32)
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
                        self.inject(&Packet::Wheel { vertical, horizontal })?;
                    }
                }
                Ok(())
            }
            InputFrame::InputKey { usage, down, modifiers, .. } => {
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
        if let Packet::Motion { dx, dy } = p {
            let mut at = POINT::default();
            unsafe {
                GetCursorPos(&mut at)?;
            }
            let x = at.x.saturating_add(*dx).clamp(bounds[0], bounds[2] - 1);
            let y = at.y.saturating_add(*dy).clamp(bounds[1], bounds[3] - 1);
            self.place_cursor(x, y)
        } else {
            self.inject(p)
        }
    }
    fn inject(&self, p: &Packet) -> Result<()> {
        if unsafe { GetCurrentThreadId() } != self.thread_id.load(Ordering::SeqCst) {
            return self.invoke(NativeAction::Inject(p.clone()));
        }
        if self.latched.load(Ordering::SeqCst) {
            bail!("input disabled by emergency latch");
        }
        if let Err(e) = check_integrity() {
            self.blocked.store(true, Ordering::SeqCst);
            return Err(e);
        }
        let mut held = self.held.lock().unwrap();
        unsafe {
            let input = packet_input(p)?;
            let n = SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
            if n != 1 {
                self.blocked.store(true, Ordering::SeqCst);
                bail!("SendInput failed (possibly UIPI): {}", Error::from_thread());
            }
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
        if unsafe { GetCurrentThreadId() } != self.thread_id.load(Ordering::SeqCst) {
            return self.invoke(NativeAction::Release);
        }
        PEN.lock().unwrap().reset();
        self.forwarding.store(false, Ordering::SeqCst);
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
                if SendInput(&[input], std::mem::size_of::<INPUT>() as i32) == 1 {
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
                    if SendInput(&[input], std::mem::size_of::<INPUT>() as i32) == 1 {
                        held.buttons &= !(1 << b);
                    } else {
                        errors.push(format!("button {b} release failed"));
                    }
                }
            }
        }
        unsafe {
            ClipCursor(None).context("ClipCursor(None)")?;
        }
        if !errors.is_empty() {
            self.blocked.store(true, Ordering::SeqCst);
            bail!("{}", errors.join("; "));
        }
        Ok(())
    }
    fn test_emergency_hotkey(&self) -> Result<()> {
        if unsafe { GetCurrentThreadId() } != self.thread_id.load(Ordering::SeqCst) {
            return self.invoke(NativeAction::Hotkey);
        }
        unsafe {
            let mut inputs = Vec::new();
            for (vk, scan, down) in [
                (17, 29, true),
                (18, 56, true),
                (123, 88, true),
                (123, 88, false),
                (18, 56, false),
                (17, 29, false),
            ] {
                inputs.push(packet_input(&Packet::Key {
                    vk,
                    scan,
                    extended: false,
                    down,
                })?);
            }
            if SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) != inputs.len() as u32 {
                for (vk, scan) in [(123, 88), (18, 56), (17, 29)] {
                    let input = packet_input(&Packet::Key {
                        vk,
                        scan,
                        extended: false,
                        down: false,
                    })?;
                    let _ = SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
                }
                bail!("synthetic emergency hotkey failed");
            }
            Ok(())
        }
    }
    fn emergency(&self) -> Result<()> {
        self.forwarding.store(false, Ordering::SeqCst);
        let id = self.thread_id.load(Ordering::SeqCst);
        if id != 0 {
            unsafe {
                PostThreadMessageW(id, WM_APP + 1, WPARAM(0), LPARAM(0))
                    .context("emergency desktop wake")?;
            }
        }
        Ok(())
    }
    fn status(&self) -> DesktopStatus {
        let h = self.held.lock().unwrap();
        DesktopStatus {
            captured_keys: self.captured.lock().unwrap().count(),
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
            let scan = if *scan == 0 {
                MapVirtualKeyW(*vk as u32, MAPVK_VK_TO_VSC_EX) as u16 & 255
            } else {
                *scan
            };
            let mut flags = KEYBD_EVENT_FLAGS(0);
            if !down {
                flags |= KEYEVENTF_KEYUP;
            }
            if *extended {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            if scan != 0 {
                flags |= KEYEVENTF_SCANCODE;
            }
            input.r#type = INPUT_KEYBOARD;
            input.Anonymous.ki = KEYBDINPUT {
                wVk: if scan == 0 {
                    VIRTUAL_KEY(*vk)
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
unsafe extern "system" fn key_hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 {
        if let Some(n) = SHARED.get() {
            let k = &*(l.0 as *const KBDLLHOOKSTRUCT);
            // Only ignore events injected by TunaKVM itself (tagged with MARKER),
            // so legitimate external/accessibility/remote-desktop input still works.
            if k.dwExtraInfo != MARKER {
                let down = w.0 as u32 == WM_KEYDOWN || w.0 as u32 == WM_SYSKEYDOWN;
                {
                    let mut keys = n.captured.lock().unwrap();
                    keys.update(
                        KeyStroke {
                            vk: k.vkCode as u16,
                            scan: k.scanCode as u16,
                            extended: k.flags.0 & LLKHF_EXTENDED.0 != 0,
                        },
                        down,
                    );
                }
                let keys = n.captured.lock().unwrap();
                let ctrl = keys.down(0xA2) || keys.down(0xA3) || keys.down(17);
                let alt = keys.down(0xA4) || keys.down(0xA5) || keys.down(18);
                drop(keys);
                if down && ctrl && alt && k.vkCode == VK_F12.0 as u32 {
                    n.escape();
                    return LRESULT(1);
                }
                if down && ctrl && alt && k.vkCode == VK_F11.0 as u32 {
                    n.emit(DesktopEvent::Toggle);
                    return LRESULT(1);
                }
                if n.forwarding.load(Ordering::SeqCst) {
                    n.emit(DesktopEvent::Input(Packet::Key {
                        vk: k.vkCode as u16,
                        scan: k.scanCode as u16,
                        extended: k.flags.0 & LLKHF_EXTENDED.0 != 0,
                        down,
                    }));
                    return LRESULT(1);
                }
            }
        }
    }
    CallNextHookEx(None, code, w, l)
}
unsafe extern "system" fn mouse_hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 {
        if let Some(n) = SHARED.get() {
            let m = &*(l.0 as *const MSLLHOOKSTRUCT);
            let remote = n.forwarding.load(Ordering::SeqCst);
            if !remote && w.0 as u32 == WM_MOUSEMOVE {
                LAST_HOOK_PT.with(|pt| pt.set(Some((m.pt.x, m.pt.y))));
                edge_check(n, m.pt);
            }
            if m.dwExtraInfo != MARKER {
                if remote {
                    if w.0 as u32 == WM_MOUSEMOVE && (m.flags & 1 != 0) {
                        // Software/remote-desktop mouse move does not generate WM_INPUT Raw Input;
                        // derive relative delta from successive hook points as fallback.
                        LAST_HOOK_PT.with(|pt| {
                            if let Some((lx, ly)) = pt.get() {
                                let dx = (m.pt.x - lx) as i64;
                                let dy = (m.pt.y - ly) as i64;
                                if dx != 0 || dy != 0 {
                                    n.dx.fetch_add(dx, Ordering::Relaxed);
                                    n.dy.fetch_add(dy, Ordering::Relaxed);
                                }
                            }
                            pt.set(Some((m.pt.x, m.pt.y)));
                        });
                    }
                    let p = match w.0 as u32 {
                        WM_LBUTTONDOWN => Some(Packet::Button {
                            button: 0,
                            down: true,
                        }),
                        WM_LBUTTONUP => Some(Packet::Button {
                            button: 0,
                            down: false,
                        }),
                        WM_RBUTTONDOWN => Some(Packet::Button {
                            button: 1,
                            down: true,
                        }),
                        WM_RBUTTONUP => Some(Packet::Button {
                            button: 1,
                            down: false,
                        }),
                        WM_MBUTTONDOWN => Some(Packet::Button {
                            button: 2,
                            down: true,
                        }),
                        WM_MBUTTONUP => Some(Packet::Button {
                            button: 2,
                            down: false,
                        }),
                        WM_XBUTTONDOWN | WM_XBUTTONUP => Some(Packet::Button {
                            button: if m.mouseData >> 16 == 1 { 3 } else { 4 },
                            down: w.0 as u32 == WM_XBUTTONDOWN,
                        }),
                        WM_MOUSEWHEEL => Some(Packet::Wheel {
                            vertical: (m.mouseData >> 16) as i16 as i32,
                            horizontal: 0,
                        }),
                        WM_MOUSEHWHEEL => Some(Packet::Wheel {
                            vertical: 0,
                            horizontal: (m.mouseData >> 16) as i16 as i32,
                        }),
                        _ => None,
                    };
                    if let Some(p) = p {
                        n.emit(DesktopEvent::Input(p));
                    }
                    if w.0 as u32 != WM_MOUSEMOVE {
                        return LRESULT(1);
                    } // Raw Input must still receive movement; ClipCursor anchors local cursor.
                }
            }
        }
    }
    CallNextHookEx(None, code, w, l)
}
unsafe fn edge_check(n: &Native, p: POINT) {
    let monitors = n.topology.lock().unwrap();
    let left = monitors.iter().map(|m| m.rect[0]).min().unwrap_or(0);
    let right = monitors.iter().map(|m| m.rect[2]).max().unwrap_or(0);
    let top = monitors.iter().map(|m| m.rect[1]).min().unwrap_or(0);
    let bottom = monitors.iter().map(|m| m.rect[3]).max().unwrap_or(1);
    let side = n
        .edges
        .lock()
        .unwrap()
        .iter()
        .find(|edge| match edge.as_str() {
            "left" => p.x <= left + 2,
            "right" => p.x >= right - 3,
            "top" => p.y <= top + 2,
            "bottom" => p.y >= bottom - 3,
            _ => false,
        })
        .cloned();
    drop(monitors);
    EDGE.with(|e| {
        let mut e = e.borrow_mut();
        let Some(side) = side else {
            *e = None;
            return;
        };
        if let Some((previous, at)) = &*e {
            if previous == &side && at.elapsed() >= n.dwell {
                let fraction = if side == "top" || side == "bottom" {
                    (p.x - left) as f64 / (right - left).max(1) as f64
                } else {
                    (p.y - top) as f64 / (bottom - top).max(1) as f64
                };
                n.emit(DesktopEvent::Edge {
                    side,
                    fraction: fraction.clamp(0., 1.),
                });
                *e = None;
            } else if previous != &side {
                *e = Some((side, Instant::now()));
            }
        } else {
            *e = Some((side, Instant::now()));
        }
    });
}
unsafe extern "system" fn wndproc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if let Some(n) = SHARED.get() {
        match msg {
            WM_HOTKEY => {
                if w.0 == 1 {
                    n.escape();
                } else if w.0 == 2 {
                    n.emit(DesktopEvent::Toggle);
                } else if let Some(key) = w.0.checked_sub(100).and_then(|i| n.scene_hotkeys.get(i))
                {
                    n.emit(DesktopEvent::Scene(key.name.clone()));
                }
                return LRESULT(0);
            }
            x if x == WM_APP + 1 => {
                n.escape();
                return LRESULT(0);
            }
            WM_WTSSESSION_CHANGE => {
                if w.0 as u32 == WTS_SESSION_UNLOCK
                    || w.0 as u32 == WTS_CONSOLE_CONNECT
                    || w.0 as u32 == WTS_SESSION_LOCK
                    || w.0 as u32 == WTS_CONSOLE_DISCONNECT
                    || w.0 as u32 == WTS_SESSION_LOGOFF
                {
                    if let Err(e) = n.release() {
                        eprintln!("session boundary key release (retained for retry): {e:#}");
                    }
                    n.emit(DesktopEvent::SessionLocked);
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
                } else if raw.header.dwType == RIM_TYPEMOUSE.0 {
                    let m = raw.data.mouse;
                    if m.usFlags.0 & MOUSE_MOVE_ABSOLUTE.0 == 0 {
                        if n.forwarding.load(Ordering::SeqCst) {
                            n.dx.fetch_add(m.lLastX as i64, Ordering::Relaxed);
                            n.dy.fetch_add(m.lLastY as i64, Ordering::Relaxed);
                        }
                    }
                }
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED => {
                if let Ok(v) = topology() {
                    *n.topology.lock().unwrap() = v;
                }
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
