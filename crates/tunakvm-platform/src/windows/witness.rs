//! Test-only input witness. It never captures or suppresses user input.
use anyhow::{bail, Result};
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::{Mutex, OnceLock},
    time::Instant,
};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        System::LibraryLoader::*,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};
static EVENTS: OnceLock<Mutex<Vec<Value>>> = OnceLock::new();
unsafe extern "system" fn wnd(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if matches!(
        m,
        WM_KEYDOWN
            | WM_KEYUP
            | WM_SYSKEYDOWN
            | WM_SYSKEYUP
            | WM_MOUSEMOVE
            | WM_LBUTTONDOWN
            | WM_LBUTTONUP
            | WM_RBUTTONDOWN
            | WM_RBUTTONUP
            | WM_MOUSEWHEEL
            | WM_ACTIVATE
            | WM_ACTIVATEAPP
            | WM_SETFOCUS
            | WM_KILLFOCUS
    ) {
        if let Some(v) = EVENTS.get() {
            let mut v = v.lock().unwrap();
            if v.len() < 10000 {
                v.push(json!({"message":m,"vk":w.0,"lparam":l.0,"control_down":GetKeyState(VK_CONTROL.0 as i32)<0,"foreground":GetForegroundWindow()==h}));
            }
        }
    }
    if m == WM_TIMER {
        PostQuitMessage(0);
        return LRESULT(0);
    }
    if m == WM_CLOSE {
        PostQuitMessage(0);
        return LRESULT(0);
    }
    DefWindowProcW(h, m, w, l)
}
pub fn run(path: &Path, seconds: u32) -> Result<()> {
    if !(1..=60).contains(&seconds) {
        bail!("witness duration must be 1..60 seconds");
    }
    EVENTS
        .set(Mutex::new(Vec::new()))
        .map_err(|_| anyhow::anyhow!("witness already running"))?;
    unsafe {
        super::input::dpi_init()?;
        let instance = GetModuleHandleW(None)?;
        let class = w!("TunaKVMR1InputWitness");
        if RegisterClassW(&WNDCLASSW {
            hInstance: instance.into(),
            lpszClassName: class,
            lpfnWndProc: Some(wnd),
            ..Default::default()
        }) == 0
        {
            bail!("RegisterClassW witness failed");
        }
        let h = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("TunaKVM R1 input witness (automatic close)"),
            WS_OVERLAPPEDWINDOW,
            200,
            200,
            640,
            360,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        let _ = ShowWindow(h, SW_SHOW);
        let foreground = SetForegroundWindow(h).as_bool();
        if SetTimer(Some(h), 1, seconds * 1000, None) == 0 {
            let _ = DestroyWindow(h);
            bail!("witness timer failed");
        }
        let start = Instant::now();
        let mut m = MSG::default();
        loop {
            let r = GetMessageW(&mut m, None, 0, 0);
            if r.0 == -1 {
                let _ = DestroyWindow(h);
                bail!("witness GetMessage error");
            }
            if r.0 == 0 {
                break;
            }
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        let _ = KillTimer(Some(h), 1);
        let _ = DestroyWindow(h);
        std::fs::write(
            path,
            serde_json::to_vec_pretty(
                &json!({"foreground_initial":foreground,"elapsed_ms":start.elapsed().as_millis(),"events":*EVENTS.get().unwrap().lock().unwrap()}),
            )?,
        )?;
    }
    Ok(())
}
