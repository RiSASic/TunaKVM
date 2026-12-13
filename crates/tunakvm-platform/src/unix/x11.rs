use crate::traits::*;
use anyhow::{ensure, Context, Result};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
unsafe extern "C" {
    fn tk_dpi(p: *mut std::ffi::c_void) -> u32;
    fn tk_wheel(p: *mut std::ffi::c_void, vertical: *mut i32, horizontal: *mut i32);
    fn tk_open() -> *mut std::ffi::c_void;
    fn tk_close(p: *mut std::ffi::c_void);
    fn tk_poll(
        p: *mut std::ffi::c_void,
        keys: *mut u8,
        x: *mut i32,
        y: *mut i32,
        mask: *mut u32,
    ) -> i32;
    fn tk_code(p: *mut std::ffi::c_void, sym: u64) -> u32;
    fn tk_sym(p: *mut std::ffi::c_void, code: u32) -> u64;
    fn tk_place(p: *mut std::ffi::c_void, x: i32, y: i32) -> i32;
    fn tk_grab(p: *mut std::ffi::c_void, active: i32) -> i32;
    fn tk_key(p: *mut std::ffi::c_void, code: u32, down: i32) -> i32;
    fn tk_button(p: *mut std::ffi::c_void, button: u32, down: i32) -> i32;
    fn tk_unicode(p: *mut std::ffi::c_void, point: u32) -> i32;
    fn tk_release(p: *mut std::ffi::c_void);
    fn tk_injected(p: *mut std::ffi::c_void, keys: *mut u32, buttons: *mut u32);
}
struct Handle(*mut std::ffi::c_void);
unsafe impl Send for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            tk_close(self.0);
        }
    }
}
pub struct Native {
    pen: Mutex<super::pen::Pen>,
    handle: Mutex<Handle>,
    forward: AtomicBool,
    emergency: AtomicBool,
    stopped: AtomicBool,
    events: AtomicU64,
    captured: AtomicU64,
    bounds: Mutex<[i32; 4]>,
    edges: Mutex<Vec<String>>,
}
impl Native {
    pub fn start(
        tx: tokio::sync::mpsc::Sender<DesktopEvent>,
        edge: String,
        dwell: u64,
    ) -> Result<Arc<Self>> {
        let p = unsafe { tk_open() };
        ensure!(
            !p.is_null(),
            "X11/XTest unavailable; a real X11 session is required"
        );
        let native = Arc::new(Self {
            pen: Mutex::default(),
            handle: Mutex::new(Handle(p)),
            forward: false.into(),
            emergency: false.into(),
            stopped: false.into(),
            events: 0.into(),
            captured: 0.into(),
            bounds: Mutex::new([0, 0, 1, 1]),
            edges: Mutex::new(vec![edge]),
        });
        let _ = native.topology()?;
        let this = native.clone();
        std::thread::Builder::new()
            .name("tunakvm-x11-events".into())
            .spawn(move || {
                let mut previous = [0u8; 32];
                let (mut px, mut py, mut last_mask) = (0, 0, 0u32);
                let mut at = None;
                let mut last_edge = Instant::now() - Duration::from_secs(2);
                while !this.stopped.load(Ordering::Acquire) {
                    let (mut keys, mut x, mut y, mut mask) = ([0u8; 32], 0, 0, 0u32);
                    let p = this.handle.lock().unwrap();
                    unsafe {
                        tk_poll(p.0, keys.as_mut_ptr(), &mut x, &mut y, &mut mask);
                    }
                    let pressed = |sym: u64| {
                        let code = unsafe { tk_code(p.0, sym) } as usize;
                        code > 0 && (keys[code / 8] & (1 << (code % 8))) != 0
                    };
                    if pressed(0xffe3) && pressed(0xffe9) && pressed(0xffc9) {
                        drop(p);
                        let _ = this.emergency();
                        let _ = tx.blocking_send(DesktopEvent::Emergency);
                        break;
                    }
                    if this.forward.load(Ordering::Acquire) {
                        for code in 8..256 {
                            let down = keys[code / 8] & (1 << (code % 8)) != 0;
                            let old = previous[code / 8] & (1 << (code % 8)) != 0;
                            if down != old {
                                let sym = unsafe { tk_sym(p.0, code as u32) };
                                if let Some(vk) = sym_vk(sym) {
                                    let _ = tx.try_send(DesktopEvent::Input(Packet::Key {
                                        vk,
                                        scan: 0,
                                        extended: false,
                                        down,
                                    }));
                                }
                            }
                        }
                        if x != px || y != py {
                            let _ = tx.try_send(DesktopEvent::Input(Packet::Motion {
                                dx: x - px,
                                dy: y - py,
                            }));
                        }
                        for (button, bit) in [(0, 8), (1, 10), (2, 9)] {
                            if (mask ^ last_mask) & (1 << bit) != 0 {
                                let _ = tx.try_send(DesktopEvent::Input(Packet::Button {
                                    button,
                                    down: mask & (1 << bit) != 0,
                                }));
                            }
                        }
                    }
                    let (mut vertical, mut horizontal) = (0, 0);
                    unsafe {
                        tk_wheel(p.0, &mut vertical, &mut horizontal);
                    }
                    if this.forward.load(Ordering::Acquire) && (vertical != 0 || horizontal != 0) {
                        let _ = tx.try_send(DesktopEvent::Input(Packet::Wheel {
                            vertical,
                            horizontal,
                        }));
                    }
                    this.captured.store(
                        if this.forward.load(Ordering::Acquire) {
                            keys.iter().map(|b| b.count_ones() as u64).sum()
                        } else {
                            0
                        },
                        Ordering::Release,
                    );
                    drop(p);
                    if !this.forward.load(Ordering::Acquire) {
                        {
                            let [left, top, right, bottom] = *this.bounds.lock().unwrap();
                            let side = if x <= left + 1 {
                                Some(("left", (y - top) as f64 / (bottom - top).max(1) as f64))
                            } else if x >= right - 2 {
                                Some(("right", (y - top) as f64 / (bottom - top).max(1) as f64))
                            } else if y <= top + 1 {
                                Some(("top", (x - left) as f64 / (right - left).max(1) as f64))
                            } else if y >= bottom - 2 {
                                Some(("bottom", (x - left) as f64 / (right - left).max(1) as f64))
                            } else {
                                None
                            };
                            if let Some((side, fraction)) = side
                                .filter(|(s, _)| this.edges.lock().unwrap().iter().any(|e| e == s))
                            {
                                let now = Instant::now();
                                let start = at.get_or_insert(now);
                                if start.elapsed() >= Duration::from_millis(dwell)
                                    && last_edge.elapsed() > Duration::from_secs(1)
                                {
                                    let _ = tx.try_send(DesktopEvent::Edge {
                                        side: side.into(),
                                        fraction,
                                    });
                                    last_edge = now;
                                }
                            } else {
                                at = None;
                            }
                        }
                    }
                    previous = keys;
                    if this.forward.load(Ordering::Acquire) {
                        let [left, top, right, bottom] = *this.bounds.lock().unwrap();
                        let (cx, cy) = ((left + right) / 2, (top + bottom) / 2);
                        let _ = this.place_cursor(cx, cy);
                        px = cx;
                        py = cy;
                    } else {
                        px = x;
                        py = y;
                    }
                    last_mask = mask;
                    std::thread::sleep(Duration::from_millis(10));
                }
            })?;
        Ok(native)
    }
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        let _ = self.release();
    }
}
fn vk_sym(v: u16) -> u64 {
    match v {
        0x41..=0x5a => (v + 32) as u64,
        0x30..=0x39 => v as u64,
        0x70..=0x87 => 0xffbe + (v - 0x70) as u64,
        0x0d => 0xff0d,
        0x1b => 0xff1b,
        0x08 => 0xff08,
        0x09 => 0xff09,
        0x20 => 0x20,
        0x21 => 0xff55,
        0x22 => 0xff56,
        0x23 => 0xff57,
        0x24 => 0xff50,
        0x2d => 0xff63,
        0x2e => 0xffff,
        0x14 => 0xffe5,
        0x90 => 0xff7f,
        0x91 => 0xff14,
        0x60..=0x69 => 0xffb0 + (v - 0x60) as u64,
        0x6a => 0xffaa,
        0x6b => 0xffab,
        0x6d => 0xffad,
        0x6e => 0xffae,
        0x6f => 0xffaf,
        0x5d => 0xff67,
        0xba => 0x3b,
        0xbb => 0x3d,
        0xbc => 0x2c,
        0xbd => 0x2d,
        0xbe => 0x2e,
        0xbf => 0x2f,
        0xc0 => 0x60,
        0xdb => 0x5b,
        0xdc => 0x5c,
        0xdd => 0x5d,
        0xde => 0x27,
        0x25 => 0xff51,
        0x26 => 0xff52,
        0x27 => 0xff53,
        0x28 => 0xff54,
        0x11 | 0xa2 => 0xffe3,
        0xa3 => 0xffe4,
        0x10 | 0xa0 => 0xffe1,
        0xa1 => 0xffe2,
        0x12 | 0xa4 => 0xffe9,
        0xa5 => 0xffea,
        0x5b => 0xffeb,
        0x5c => 0xffec,
        _ => v as u64,
    }
}
fn sym_vk(sym: u64) -> Option<u16> {
    (1..=255).find(|v| vk_sym(*v) == sym)
}
impl Desktop for Native {
    fn topology(&self) -> Result<Vec<Monitor>> {
        let output = std::process::Command::new("xrandr")
            .arg("--query")
            .output()?;
        ensure!(output.status.success(), "xrandr failed");
        let dpi = unsafe { tk_dpi(self.handle.lock().unwrap().0) };
        ensure!(
            (48..=768).contains(&dpi),
            "X11 DPI unavailable or outside supported range"
        );
        let text = String::from_utf8(output.stdout)?;
        let lines: Vec<_> = text.lines().collect();
        let mut monitors = Vec::new();
        for (line_index, line) in lines.iter().enumerate() {
            if !line.contains(" connected") {
                continue;
            }
            let tokens: Vec<_> = line.split_whitespace().collect();
            for token in &tokens {
                let Some((w, rest)) = token.split_once('x') else {
                    continue;
                };
                let Some(index) = rest.find(['+', '-']) else {
                    continue;
                };
                let Ok(width) = w.parse::<u32>() else {
                    continue;
                };
                let Ok(height) = rest[..index].parse::<u32>() else {
                    continue;
                };
                let coords = &rest[index..];
                let Some(split) = coords[1..].find(['+', '-']).map(|n| n + 1) else {
                    continue;
                };
                let (x, y) = (
                    coords[..split].parse::<i32>()?,
                    coords[split..].parse::<i32>()?,
                );
                let refresh = lines[line_index + 1..]
                    .iter()
                    .take_while(|l| l.starts_with(char::is_whitespace))
                    .flat_map(|l| l.split_whitespace())
                    .find(|v| v.contains('*'))
                    .and_then(|v| v.trim_end_matches(['*', '+']).parse::<f64>().ok())
                    .context("active XRandR refresh rate missing")?;
                monitors.push(Monitor {
                    name: tokens[0].into(),
                    rect: [x, y, x + width as i32, y + height as i32],
                    physical: [width, height],
                    dpi: [dpi, dpi],
                    primary: tokens.contains(&"primary"),
                    refresh_hz: refresh.round() as u32,
                });
                break;
            }
        }
        ensure!(!monitors.is_empty(), "no active X11 display");
        if !monitors.iter().any(|m| m.primary) {
            monitors[0].primary = true;
        }
        *self.bounds.lock().unwrap() = [
            monitors.iter().map(|m| m.rect[0]).min().unwrap(),
            monitors.iter().map(|m| m.rect[1]).min().unwrap(),
            monitors.iter().map(|m| m.rect[2]).max().unwrap(),
            monitors.iter().map(|m| m.rect[3]).max().unwrap(),
        ];
        Ok(monitors)
    }
    fn set_edges(&self, e: Vec<String>) -> Result<()> {
        *self.edges.lock().unwrap() = e;
        Ok(())
    }
    fn place_cursor(&self, x: i32, y: i32) -> Result<()> {
        ensure!(
            unsafe { tk_place(self.handle.lock().unwrap().0, x, y) } != 0,
            "XTest motion failed"
        );
        Ok(())
    }
    fn set_forwarding(&self, on: bool) -> Result<()> {
        ensure!(
            !on || !self.emergency.load(Ordering::Acquire),
            "emergency latch"
        );
        ensure!(
            unsafe { tk_grab(self.handle.lock().unwrap().0, on as i32) } != 0,
            "X11 input grab denied"
        );
        self.forward.store(on, Ordering::Release);
        Ok(())
    }
    fn inject(&self, p: &Packet) -> Result<()> {
        ensure!(!self.emergency.load(Ordering::Acquire), "emergency latch");
        let handle = self.handle.lock().unwrap();
        let code = match *p {
            Packet::Key { vk, down, .. } => unsafe {
                tk_key(handle.0, tk_code(handle.0, vk_sym(vk)), down as i32)
            },
            Packet::Button { button, down } => unsafe {
                tk_button(
                    handle.0,
                    match button {
                        0 => 1,
                        1 => 3,
                        2 => 2,
                        3 => 8,
                        4 => 9,
                        _ => button as u32 + 1,
                    },
                    down as i32,
                )
            },
            Packet::Motion { dx, dy } => {
                let (mut keys, mut x, mut y, mut mask) = ([0; 32], 0, 0, 0);
                unsafe {
                    tk_poll(handle.0, keys.as_mut_ptr(), &mut x, &mut y, &mut mask);
                    tk_place(handle.0, x + dx, y + dy)
                }
            }
            Packet::Wheel {
                vertical,
                horizontal,
            } => {
                for (amount, positive, negative) in [(vertical, 4, 5), (horizontal, 6, 7)] {
                    for _ in 0..(amount.abs() / 120).max((amount != 0) as i32) {
                        unsafe {
                            tk_button(handle.0, if amount > 0 { positive } else { negative }, 1);
                            tk_button(handle.0, if amount > 0 { positive } else { negative }, 0);
                        }
                    }
                }
                1
            }
        };
        ensure!(code != 0, "XTest injection failed");
        self.events.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
    fn inject_unified(&self, f: &tunakvm_protocol::input::InputFrame) -> Result<()> {
        f.validate()?;
        match f {
            tunakvm_protocol::input::InputFrame::InputKey { usage, down, .. } => {
                let vk = crate::input_codes::hid_vk(*usage).context("unsupported HID usage")?;
                self.inject(&Packet::Key {
                    vk,
                    scan: 0,
                    extended: crate::input_codes::extended(vk, *usage),
                    down: *down,
                })
            }
            tunakvm_protocol::input::InputFrame::InputPointer {
                dx,
                dy,
                absolute,
                buttons,
                wheel,
            } => {
                if let Some([x, y]) = absolute {
                    let [left, top, right, bottom] = *self.bounds.lock().unwrap();
                    self.place_cursor(
                        left + ((right - left - 1) as f64 * x).round() as i32,
                        top + ((bottom - top - 1) as f64 * y).round() as i32,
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
                if wheel.iter().any(|v| *v != 0.) {
                    self.inject(&Packet::Wheel {
                        vertical: wheel[1].round() as i32,
                        horizontal: wheel[0].round() as i32,
                    })?;
                }
                Ok(())
            }
            tunakvm_protocol::input::InputFrame::InputText { commit_text, .. } => {
                let p = self.handle.lock().unwrap();
                for c in commit_text.chars() {
                    unsafe {
                        tk_unicode(p.0, c as u32);
                    }
                }
                Ok(())
            }
            tunakvm_protocol::input::InputFrame::InputPen { .. } => {
                self.pen.lock().unwrap().send(f).context("Linux uinput pen")
            }
            tunakvm_protocol::input::InputFrame::InputReleaseAll => self.release(),
            _ => anyhow::bail!("use normalized packet adapter for this input kind"),
        }
    }
    fn system_permissions(&self) -> Option<serde_json::Value> {
        use std::io::ErrorKind;
        let access = match std::fs::OpenOptions::new().write(true).open("/dev/uinput") {
            Ok(_) => "writable",
            Err(e) if e.kind() == ErrorKind::PermissionDenied => "denied",
            Err(e) if e.kind() == ErrorKind::NotFound => "missing",
            Err(_) => "unavailable",
        };
        Some(serde_json::json!({"uinput":access}))
    }
    fn release(&self) -> Result<()> {
        *self.pen.lock().unwrap() = Default::default();
        self.captured.store(0, Ordering::Release);
        self.forward.store(false, Ordering::Release);
        unsafe {
            tk_release(self.handle.lock().unwrap().0);
        }
        Ok(())
    }
    fn emergency(&self) -> Result<()> {
        self.emergency.store(true, Ordering::Release);
        self.release()
    }
    fn test_emergency_hotkey(&self) -> Result<()> {
        for v in [0xa2, 0xa4, 0x7b] {
            self.inject(&Packet::Key {
                vk: v,
                scan: 0,
                extended: false,
                down: true,
            })?;
        }
        std::thread::sleep(Duration::from_millis(35));
        if self.emergency.load(Ordering::Acquire) {
            return Ok(());
        }
        for v in [0x7b, 0xa4, 0xa2] {
            self.inject(&Packet::Key {
                vk: v,
                scan: 0,
                extended: false,
                down: false,
            })?;
        }
        Ok(())
    }
    fn status(&self) -> DesktopStatus {
        let p = self.handle.lock().unwrap();
        let mut count = 0;
        let mut buttons = 0;
        unsafe {
            tk_injected(p.0, &mut count, &mut buttons);
        };
        DesktopStatus {
            captured_keys: self.captured.load(Ordering::Acquire) as u32,
            injected_keys: count,
            injected_buttons: buttons as u8,
            injected_events: self.events.load(Ordering::Relaxed),
            uipi_blocked: false,
            emergency_latched: self.emergency.load(Ordering::Acquire),
        }
    }
    fn memory_bytes(&self) -> Result<u64> {
        let text = std::fs::read_to_string("/proc/self/status")?;
        Ok(text
            .lines()
            .find(|l| l.starts_with("VmRSS:"))
            .and_then(|l| l.split_whitespace().nth(1))
            .context("RSS missing")?
            .parse::<u64>()?
            * 1024)
    }
    fn protect_secret(&self, b: &[u8]) -> Result<Vec<u8>> {
        Ok(b.to_vec())
    }
    fn unprotect_secret(&self, b: &[u8]) -> Result<Vec<u8>> {
        Ok(b.to_vec())
    }
}
