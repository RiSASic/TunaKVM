//! Three independent loops: Win32 callbacks, ordered injection and fail-open
//! supervision. No callback takes a mutex or waits for an executor.
use super::*;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering::{AcqRel, Acquire, Relaxed, Release};
use windows::Win32::System::StationsAndDesktops::*;

#[derive(Default)]
pub(super) struct Safety {
    clock: OnceLock<Instant>,
    anchor: AtomicU64,
    source: AtomicU32,
    first_move: AtomicU64,
    backup_x: AtomicI64,
    backup_y: AtomicI64,
    deadline: AtomicU64,
    pub generation: AtomicU64,
    pub captured: AtomicU32,
    pub routes: AtomicBool,
    pub requested: AtomicBool,
    direction: AtomicU64,
    pub receiving: AtomicBool,
    pub motion_reported: AtomicBool,
    pub installed: AtomicBool,
    pub dirty: AtomicBool,
    pub locked: AtomicBool,
    pub cleanup_pending: AtomicBool,
    pub stop: AtomicBool,
    pub hook_alive: AtomicU64,
    inject_alive: AtomicU64,
    physical: AtomicU32,
    release_mask: AtomicU32,
    point: AtomicU64,
    moved: AtomicBool,
    third_party: AtomicU64,
    peak_us: AtomicU64,
    bins: [AtomicU64; 8],
    pub overflows: AtomicU64,
    pub high_water: AtomicUsize,
    debug: AtomicU64,
}
impl Safety {
    // Pick exactly one motion source for this lease. Some drivers withhold
    // WM_INPUT when a low-level hook consumes WM_MOUSEMOVE.
    pub fn begin_motion(&self,p:POINT) {
        self.anchor.store(p.x as u32 as u64 | ((p.y as u64)<<32),Release);
        self.backup_x.store(0,Release);
        self.backup_y.store(0,Release);
        self.first_move.store(0,Release);
        self.source.store(0,Release);
    }
    pub fn raw_motion(&self)->bool {
        let _=self.source.compare_exchange(0,1,AcqRel,Acquire);
        self.source.load(Acquire)==1
    }
    fn movement(&self,p:POINT) {
        if self.source.load(Acquire)==1 {return}
        let a=self.anchor.load(Acquire);
        self.backup_x.fetch_add(p.x as i64-a as i32 as i64,Relaxed);
        self.backup_y.fetch_add(p.y as i64-(a>>32) as i32 as i64,Relaxed);
        let _=self.first_move.compare_exchange(0,self.now(),AcqRel,Acquire);
    }
    pub fn hook_motion(&self)->Option<(i32,i32)> {
        let start=self.first_move.load(Acquire);
        if start!=0 && self.now().saturating_sub(start)>12000 &&
            self.source.compare_exchange(0,2,AcqRel,Acquire).is_ok() {
            tracing::info!(event="input_motion_source",reason="hook");
        }
        (self.source.load(Acquire)==2).then(||(self.backup_x.swap(0,AcqRel) as i32,self.backup_y.swap(0,AcqRel) as i32))
    }

    pub fn observe(&self, pt: POINT, dx: i32, dy: i32) {
        self.point
            .store(pt.x as u32 as u64 | ((pt.y as u64) << 32), Relaxed);
        self.direction
            .store(dx as u32 as u64 | ((dy as u64) << 32), Relaxed);
        self.moved.store(true, Release);
    }
    pub fn now(&self) -> u64 {
        1 + self.clock.get_or_init(Instant::now).elapsed().as_micros() as u64
    }
    pub fn healthy(&self) -> bool {
        let now = self.now();
        [
            self.hook_alive.load(Acquire),
            self.inject_alive.load(Acquire),
        ]
        .iter()
        .all(|t| now.saturating_sub(*t) < 400_000)
    }
    pub fn valid(&self) -> bool {
        self.now() < self.deadline.load(Acquire)
    }
    pub fn arm(&self, deadline: Instant, receiving: bool) -> Result<()> {
        let now = self.now();
        let remaining = deadline
            .saturating_duration_since(Instant::now())
            .as_micros() as u64;
        anyhow::ensure!(remaining > 0, "expired input grant");
        self.receiving.store(receiving, Release);
        self.deadline.store(now + remaining, Release);
        Ok(())
    }
}

pub(super) fn neutral()->bool {
    unsafe { (1..=254).all(|vk|GetAsyncKeyState(vk)>=0) }
}
pub(super) fn capture_allowed()->bool {
    unsafe {
        let mut gui=GUITHREADINFO{cbSize:std::mem::size_of::<GUITHREADINFO>() as u32,..Default::default()};
        let mut clip=RECT::default();
        if GetGUIThreadInfo(0,&mut gui).is_err() || !gui.hwndCapture.is_invalid()
            || gui.flags.0 & 0x1e !=0 || GetClipCursor(&mut clip).is_err() {return false}
        let x=GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y=GetSystemMetrics(SM_YVIRTUALSCREEN);
        if clip.left>x || clip.top>y || clip.right<x+GetSystemMetrics(SM_CXVIRTUALSCREEN)
            || clip.bottom<y+GetSystemMetrics(SM_CYVIRTUALSCREEN) {return false}
        let fg=GetForegroundWindow();
        if fg.is_invalid(){return false}
        let mut rect=RECT::default();
        let mut info=MONITORINFO{cbSize:std::mem::size_of::<MONITORINFO>() as u32,..Default::default()};
        let mon=MonitorFromWindow(fg,MONITOR_DEFAULTTONEAREST);
        if GetWindowRect(fg,&mut rect).is_ok() && GetMonitorInfoW(mon,&mut info).as_bool() {
            let b=info.rcMonitor;
            if rect.left<=b.left && rect.right>=b.right && rect.top<=b.top && rect.bottom>=b.bottom
                && GetWindowLongW(fg,GWL_STYLE) as u32 & WS_CAPTION.0 == 0 && fg!=GetShellWindow() {return false}
        }
        true
    }
}
pub(super) fn desktop_active() -> bool {
    unsafe {
        let Ok(d) = GetThreadDesktop(GetCurrentThreadId()) else {
            return false;
        };
        let mut active = 0i32;
        GetUserObjectInformationW(
            HANDLE(d.0),
            UOI_IO,
            Some((&mut active as *mut i32).cast()),
            4,
            None,
        )
        .is_ok()
            && active != 0
    }
}

pub(super) struct WorkerGuard<'a>(pub &'a Native);
impl Drop for WorkerGuard<'_> {
    fn drop(&mut self) {
        self.0.latched.store(true, Release);
        self.0.revoke();
        if thread::panicking() && unsafe { GetCurrentThreadId() } == self.0.injector.load(Acquire) {
            let _ = self.0.ledger.recover();
        }
        let _ = self.0.events.try_send(DesktopEvent::Emergency);
    }
}
const MODIFIERS: [u16; 8] = [0xa0, 0xa1, 0xa2, 0xa3, 0xa4, 0xa5, 0x5b, 0x5c];

impl Native {
    pub fn disabled(&self) -> bool {
        self.latched.load(Acquire)
    }
    pub fn debug_watchdog(&self, seconds: u64) {
        self.safety
            .debug
            .store(self.safety.now() + seconds * 1_000_000, Release);
        tracing::warn!(event = "debug_watchdog_armed", seconds);
    }
    pub(super) fn refresh_async(&self) {
        unsafe {
            let _ = PostThreadMessageW(
                self.thread_id.load(Acquire),
                WM_APP + 7,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
    pub(super) unsafe fn refresh_hooks(&self) -> Result<()> {
        let install = self.safety.requested.load(Acquire)
            && self.safety.routes.load(Acquire)
            && !self.latched.load(Acquire);
        if install == self.safety.installed.load(Acquire) {
            return Ok(());
        }
        GUARD.with(|cell| -> Result<()> {
            let mut guard = cell.borrow_mut();
            let hooks = guard.as_mut().context("no window")?;
            if install {
                let module = GetModuleHandleW(None)?;
                hooks.keyboard =
                    SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_hook), Some(module.into()), 0)?;
                hooks.mouse =
                    SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), Some(module.into()), 0)?;
            } else {
                UnhookWindowsHookEx(hooks.mouse)?;
                hooks.mouse = HHOOK::default();
                UnhookWindowsHookEx(hooks.keyboard)?;
                hooks.keyboard = HHOOK::default();
                CONSUMED.with(|k| *k.borrow_mut() = KeyBitmap::default());
                PHYSICAL.with(|k| *k.borrow_mut() = KeyBitmap::default());
                self.safety.physical.store(0, Release);
                self.safety.captured.store(0, Release);
            }
            self.safety.installed.store(install, Release);
            tracing::info!(event = "input_hooks", install);
            Ok(())
        })
    }
    pub(super) fn release_modifiers(&self) {
        let mask = self.safety.release_mask.swap(0, AcqRel);
        for (i, vk) in MODIFIERS.into_iter().enumerate() {
            if mask & (1 << i) != 0 {
                unsafe {
                    if let Ok(up) = packet_input(&Packet::Key {
                        vk,
                        scan: 0,
                        extended: matches!(vk, 0xa3 | 0xa5 | 0x5b | 0x5c),
                        down: false,
                    }) {
                        let _ = self.send_batch(&[up], true);
                    }
                }
            }
        }
    }
    pub(super) fn revoke(&self) {
        self.safety.generation.fetch_add(1, AcqRel);
        self.safety.deadline.store(0, Release);
        if self.safety.requested.swap(false, AcqRel) {
            self.refresh_async();
        }
        self.forwarding.store(false, Release);
        self.safety.receiving.store(false, Release);
        self.safety.motion_reported.store(false, Release);
        self.safety.moved.store(false, Release);
        self.dx.store(0, Release);
        self.dy.store(0, Release);
        if self.ledger.clipped.load(Acquire) && unsafe { ClipCursor(None) }.is_ok() {
            self.ledger.clipped.store(false, Release);
        }
    }
    pub(super) fn escape(&self) {
        self.revoke();
        self.safety.release_mask.fetch_or(self.safety.physical.load(Acquire), AcqRel);
        super::super::video::emergency_stop();
        let _ = self.events.try_send(DesktopEvent::Emergency);
    }

    pub(super) fn start_workers(
        self: &Arc<Self>,
        rx: std::sync::mpsc::Receiver<NativeCommand>,
    ) -> Result<()> {
        self.safety.now();
        let mut workers = self.workers.lock().unwrap();
        let n = self.clone();
        workers.push(
            thread::Builder::new()
                .name("tunakvm-inject".into())
                .spawn(move || {
                    let _guard = WorkerGuard(&n);
                    n.injector.store(unsafe { GetCurrentThreadId() }, Release);
                    let _ = disable_thread_ime();
                    let mut generation = n.input_generation();
                    let mut cleanup = false;
                    let mut edges = EdgeDetector::default();
                    while !n.safety.stop.load(Acquire) {
                        n.safety.inject_alive.store(n.safety.now(), Release);
                        let cmd = rx.recv_timeout(Duration::from_millis(8));
                        if n.safety.release_mask.load(Acquire) != 0 {
                            n.release_modifiers();
                        }
                        let current = n.input_generation();
                        if generation != current || cleanup {
                            generation = current;
                            let failed = n.as_ref().clear_owned().is_err();
                            n.safety.cleanup_pending.store(failed, Release);
                            if failed && !cleanup {
                                n.revoke();
                                tracing::warn!(event = "input_cleanup_retry");
                            }
                            if cleanup && !failed && !n.secure_desktop_active() && check_integrity().is_ok() {
                                n.blocked.store(false, Release);
                                tracing::info!(event="input_cleanup_recovered");
                            }
                            cleanup = failed;
                            edges = EdgeDetector::default();
                            if cleanup {
                                n.blocked.store(true, Release);
                                continue;
                            }
                        }
                        let Ok(cmd) = cmd else { continue };
                        if cmd.generation != generation {
                            continue;
                        }
                        let result = match cmd.action {
                            NativeAction::ReleaseInjected => n.as_ref().clear_owned(),
                            NativeAction::Place(x, y) => n.place_cursor(x, y),
                            _ if !n.safety.valid() || !n.safety.receiving.load(Acquire) => continue,
                            NativeAction::Unified(frame, bounds) => n.inject_mapped(&frame, bounds),
                            NativeAction::Inject(p, bounds) => {
                                let result = n.as_ref().deliver(&p,bounds);
                                if result.is_ok() && n.input_generation() == generation {
                                    if let Packet::Motion { dx, dy } = p {
                                        let mut pt = POINT::default();
                                        if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                                            edges.check(&n, pt, (dx, dy), true, generation, bounds);
                                        }
                                    }
                                }
                                result
                            }
                        };
                        if let Err(error) = result {
                            n.revoke();
                            tracing::warn!(event="inject_failed",%error);
                        }
                    }
                    n.release_modifiers();
                    let _ = n.release();
                })?,
        );
        let n = self.clone();
        workers.push(
            thread::Builder::new()
                .name("tunakvm-lease".into())
                .spawn(move || {
                    let _guard = WorkerGuard(&n);
                    let mut next_log = 0;
                    let mut next_check = 0;
                    let mut foreground=unsafe{GetForegroundWindow()};
                    let mut poll=0;
                    while !n.safety.stop.load(Acquire) {
                        let s = &n.safety;
                        let now = s.now();
                        if now>=poll && s.routes.load(Acquire) {
                            poll=now+12000;
                            let current=unsafe{GetForegroundWindow()};
                            let changed=current!=foreground;
                            foreground=current;
                            let active=s.requested.load(Acquire);
                            if changed {tracing::info!(event="input_foreground_change",active);}
                            if active && (changed || !capture_allowed()) {
                                n.revoke();
                                tracing::info!(event="input_yield",reason="foreground_or_capture");
                            }
                        }
                        let deadline = s.deadline.load(Acquire);
                        let debug = s.debug.load(Acquire);
                        if debug != 0 && now >= debug {
                            s.debug.store(0, Release);
                            n.latched.store(true, Release);
                            n.escape();
                            n.refresh_async();
                            tracing::warn!(event = "debug_watchdog_fired");
                        } else if deadline != 0 {
                            let reason = if now >= deadline {
                                Some("lease_timeout")
                            } else if !s.healthy() {
                                Some("worker_unresponsive")
                            } else if now >= next_check {
                                next_check = now + 15_000;
                                (!desktop_active()
                                    || (s.receiving.load(Acquire) && check_integrity().is_err()))
                                .then_some("desktop_unavailable")
                            } else {
                                None
                            };
                            if let Some(reason) = reason {
                                if s.deadline
                                    .compare_exchange(deadline, 0, AcqRel, Acquire)
                                    .is_ok()
                                {
                                    n.revoke();
                                    tracing::warn!(event = "native_input_revoked", reason);
                                }
                            }
                        } else if n.ledger.clipped.load(Acquire) {
                            n.revoke();
                        }
                        if now >= next_log {
                            let peak_us = s.peak_us.swap(0, AcqRel);
                            let bins = s.bins.each_ref().map(|x| x.swap(0, Relaxed));
                            let samples = bins.iter().sum::<u64>();
                            let overflows = s.overflows.swap(0, Relaxed);
                            let queued = s.high_water.swap(0, Relaxed);
                            if samples > 0 || overflows > 0 || queued > 0 {
                                let mut acc = 0;
                                let index = bins
                                    .iter()
                                    .position(|v| {
                                        acc += v;
                                        acc * 100 >= samples * 99
                                    })
                                    .unwrap_or(7);
                                let p99_upper_us = if samples == 0 {
                                    0
                                } else {
                                    [2, 5, 10, 25, 100, 500, 1000, peak_us][index]
                                };
                                tracing::info!(
                                    event = "hook_health",
                                    peak_us,
                                    p99_upper_us,
                                    samples,
                                    overflows,
                                    queued
                                );
                            }
                            if peak_us > 1000 {
                                tracing::warn!(event = "slow_hook", peak_us);
                            }
                            let count = s.third_party.swap(0, AcqRel);
                            if count > 0 {
                                tracing::info!(event = "injected_bypass", count);
                            }
                            next_log = now + 1_000_000;
                        }
                        thread::sleep(Duration::from_millis(4));
                    }
                })?,
        );
        let n = self.clone();
        workers.push(
            thread::Builder::new()
                .name("tunakvm-edges".into())
                .spawn(move || {
                    let _guard = WorkerGuard(&n);
                    let mut edges = EdgeDetector::default();
                    let mut generation = n.input_generation();
                    while !n.safety.stop.load(Acquire) {
                        if n.safety.dirty.swap(false, AcqRel) {
                            match topology() {
                                Ok(v) => *n.topology.lock().unwrap() = v,
                                Err(error) => {
                                    tracing::warn!(event="topology_refresh_failed",%error);
                                    n.revoke();
                                }
                            }
                        }
                        if generation != n.input_generation() {
                            generation = n.input_generation();
                            edges.reset();
                        }
                        if n.safety.moved.swap(false, AcqRel)
                            && !n.forwarding.load(Acquire)
                            && !n.safety.receiving.load(Acquire)
                        {
                            if !capture_allowed() || n.safety.captured.load(Acquire)!=0 {
                                edges.reset();
                                continue;
                            }
                            let xy = n.safety.point.load(Acquire);
                            let dir = n.safety.direction.load(Acquire);
                            edges.check(
                                &n,
                                POINT {
                                    x: xy as i32,
                                    y: (xy >> 32) as i32,
                                },
                                (dir as i32, (dir >> 32) as i32),
                                false,
                                generation,
                                None,
                            );
                        }
                        thread::park_timeout(Duration::from_millis(if n.safety.routes.load(Acquire) {
                            3
                        } else {
                            50
                        }));
                    }
                })?,
        );
        Ok(())
    }
}

#[derive(Default)]
struct EdgeDetector {
    candidate: Option<(usize, Instant)>,
    last: Option<POINT>,
    leave_first: bool,
}
impl EdgeDetector {
    fn reset(&mut self) {
        *self = Self {
            leave_first: true,
            ..Self::default()
        };
    }
    fn check(
        &mut self,
        n: &Native,
        p: POINT,
        motion: (i32, i32),
        returning: bool,
        generation: u64,
        bounds: Option<[i32; 4]>,
    ) {
        let previous = self.last.replace(p);
        let topology = n.topology.lock().unwrap();
        let rect = bounds.or_else(|| {
            topology
                .iter()
                .map(|m| m.rect)
                .find(|[l, t, r, b]| p.x >= *l && p.x < *r && p.y >= *t && p.y < *b)
        });
        let Some([l, t, r, b]) = rect else {
            self.candidate = None;
            return;
        };
        let (dx, dy) = motion;
        let edges = n.edges.lock().unwrap();
        let sides = ["left", "right", "top", "bottom"];
        let touching = [p.x <= l + 2, p.x >= r - 3, p.y <= t + 2, p.y >= b - 3];
        let adjacent = [(l - 1, p.y), (r, p.y), (p.x, t - 1), (p.x, b)];
        let Some(i) = (0..4).find(|&i| {
            touching[i]
                && edges.iter().any(|e| e == sides[i])
                && (bounds.is_some()
                    || !topology.iter().any(|m| {
                        let [x, y, right, bottom] = m.rect;
                        let (a, b) = adjacent[i];
                        a >= x && a < right && b >= y && b < bottom
                    }))
        }) else {
            self.candidate = None;
            self.leave_first = false;
            return;
        };
        if self.leave_first {
            return;
        }
        if ![dx < 0, dx > 0, dy < 0, dy > 0][i] {
            self.candidate = None;
            return;
        }
        if !returning
            && n.max_edge_speed > 0
            && previous.is_some_and(|old| {
                old.x.abs_diff(p.x).max(old.y.abs_diff(p.y)) > n.max_edge_speed as u32
            })
        {
            self.candidate = None;
            return;
        }
        let now = Instant::now();
        if !matches!(self.candidate,Some((side,_)) if side==i) {
            self.candidate = Some((i, now));
        }
        if self
            .candidate
            .is_some_and(|(_, at)| now.duration_since(at) >= n.dwell)
        {
            let axis = if i < 2 { 1 } else { 0 };
            let pos = if i < 2 { p.y } else { p.x };
            let (lo, hi) = if let Some(rect) = bounds {
                (rect[axis], rect[axis + 2])
            } else {
                (
                    topology.iter().map(|m| m.rect[axis]).min().unwrap_or(0),
                    topology.iter().map(|m| m.rect[axis + 2]).max().unwrap_or(1),
                )
            };
            let fraction = (pos - lo) as f64 / (hi - lo - 1).max(1) as f64;
            self.reset();
            n.emit(DesktopEvent::NativeEdge {
                generation,
                returning,
                side: sides[i].into(),
                fraction: fraction.clamp(0., 1.),
            });
        }
    }
}

struct Sample<'a>(&'a Safety, Instant);
impl Drop for Sample<'_> {
    fn drop(&mut self) {
        let us = self.1.elapsed().as_micros() as u64;
        let i = [2, 5, 10, 25, 100, 500, 1000].partition_point(|&x| x < us);
        self.0.bins[i].fetch_add(1, Relaxed);
        self.0.peak_us.fetch_max(us, Relaxed);
    }
}
// Return true only when the callback deliberately consumes a physical event.
unsafe extern "system" fn key_hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        if let Some(n) = SHARED.get() {
            let k = &*(l.0 as *const KBDLLHOOKSTRUCT);
            if key_event(n, k, w.0 as u32) {
                return LRESULT(1);
            }
        }
    }
    CallNextHookEx(None, code, w, l)
}
fn bypass(n: &Native, marker: usize, injected: bool) -> bool {
    if marker == MARKER {
        return true;
    }
    if injected {
        n.safety.third_party.fetch_add(1, Relaxed);
        if n.safety.requested.load(Acquire) {
            n.revoke();
        }
        return true;
    }
    n.latched.load(Acquire) || !n.safety.requested.load(Acquire) || n.safety.receiving.load(Acquire)
}
fn key_event(n: &Native, k: &KBDLLHOOKSTRUCT, msg: u32) -> bool {
    let _sample = Sample(&n.safety, Instant::now());
    if bypass(
        n,
        k.dwExtraInfo,
        k.flags.0 & (LLKHF_INJECTED.0 | LLKHF_LOWER_IL_INJECTED.0) != 0,
    ) {
        return false;
    }
    physical_key(n, k, msg)
}
// With both LL hooks removed, only hardware RAWKEYBOARD can request a switch.
// Raw events are observations and never consume the local keystroke.
pub(super) fn raw_keyboard(n: &Native, k: RAWKEYBOARD) {
    if k.ExtraInformation == MARKER as u32 || n.latched.load(Acquire) {
        return;
    }
    let extended = k.Flags as u32 & RI_KEY_E0 != 0;
    let vk = match k.VKey {
        16 => {
            if k.MakeCode == 0x36 {
                0xa1
            } else {
                0xa0
            }
        }
        17 => {
            if extended {
                0xa3
            } else {
                0xa2
            }
        }
        18 => {
            if extended {
                0xa5
            } else {
                0xa4
            }
        }
        vk => vk,
    };
    let key = KBDLLHOOKSTRUCT {
        vkCode: vk as u32,
        scanCode: k.MakeCode as u32,
        flags: if extended {
            LLKHF_EXTENDED
        } else {
            Default::default()
        },
        ..Default::default()
    };
    physical_key(n, &key, k.Message);
}
fn physical_key(n: &Native, k: &KBDLLHOOKSTRUCT, msg: u32) -> bool {
    let generation = n.input_generation();
    let down = matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN);
    let vk = k.vkCode as u16;
    let stroke = KeyStroke {
        vk,
        scan: k.scanCode as u16,
        extended: k.flags.0 & LLKHF_EXTENDED.0 != 0,
    }.canonical();
    let vk=stroke.vk;
    let (ctrl, alt, shift, win, repeat) = PHYSICAL.with(|cell| {
        let mut keys = cell.borrow_mut();
        let repeat = keys.down(vk);
        keys.update(stroke, down);
        n.safety.captured.store(keys.count(), Relaxed);
        (
            keys.down(0xa2) || keys.down(0xa3) || keys.down(17),
            keys.down(0xa4) || keys.down(0xa5) || keys.down(18),
            keys.down(0xa0) || keys.down(0xa1) || keys.down(16),
            keys.down(0x5b) || keys.down(0x5c),
            repeat,
        )
    });
    if let Some(i) = MODIFIERS.iter().position(|v| *v == vk) {
        if down {
            n.safety.physical.fetch_or(1 << i, Release);
        } else {
            n.safety.physical.fetch_and(!(1 << i), Release);
        }
    }
    if down
        && ctrl
        && alt
        && vk == VK_F12.0
        && (n.safety.requested.load(Acquire) || n.safety.receiving.load(Acquire))
    {
        n.escape();
        return true;
    }
    if n.safety.receiving.load(Acquire) {
        return false;
    }
    if CONSUMED.with(|k| {
        let mut keys=k.borrow_mut();
        if keys.original(stroke).is_none() {return false}
        if !down {keys.update(stroke,false);}
        true
    }) {return true}
    if down && ctrl && alt && vk == VK_F11.0 && n.safety.routes.load(Acquire) {
        if !repeat {
            CONSUMED.with(|k| k.borrow_mut().update(stroke,true));
            n.emit(DesktopEvent::NativeToggle(generation))
        }
        return true;
    }
    if down && !repeat {
        let flags = alt as u32 | ((ctrl as u32) << 1) | ((shift as u32) << 2) | ((win as u32) << 3);
        if let Some(index) = n
            .scene_hotkeys
            .iter()
            .position(|s| s.key == vk as u32 && s.modifiers & 15 == flags)
        {
            CONSUMED.with(|k| k.borrow_mut().update(stroke,true));
            unsafe {
                let _ = PostThreadMessageW(
                    n.thread_id.load(Acquire),
                    WM_APP + 8,
                    WPARAM(index),
                    LPARAM(0),
                );
            }
            return true;
        }
    }
    if n.forwarding.load(Acquire) && n.safety.valid() {
        n.emit(DesktopEvent::Captured {
            generation,
            packet: Packet::Key {
                vk,
                scan: stroke.scan,
                extended: stroke.extended,
                down,
            },
        });
        return true;
    }
    false
}
unsafe extern "system" fn mouse_hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        if let Some(n) = SHARED.get() {
            let m = &*(l.0 as *const MSLLHOOKSTRUCT);
            if mouse_event(n, m, w) {
                return LRESULT(1);
            }
        }
    }
    CallNextHookEx(None, code, w, l)
}
fn mouse_event(n: &Native, m: &MSLLHOOKSTRUCT, w: WPARAM) -> bool {
    let _sample = Sample(&n.safety, Instant::now());
    if bypass(
        n,
        m.dwExtraInfo,
        m.flags & (LLMHF_INJECTED | LLMHF_LOWER_IL_INJECTED) != 0,
    ) {
        return false;
    }
    let generation = n.input_generation();
    if !n.forwarding.load(Acquire) || !n.safety.valid() {
        return false;
    }
    let p = match w.0 as u32 {
        WM_MOUSEMOVE => { n.safety.movement(m.pt); return true; }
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
    if let Some(packet) = p {
        n.emit(DesktopEvent::Captured { generation, packet });
        return true;
    }

    false
}
