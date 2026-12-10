//! Bounded moving native test content. It does not capture or suppress input.
use anyhow::{ensure, Result};
use std::sync::atomic::{AtomicU32, Ordering};
use windows::{
    core::*,
    Win32::{
        Foundation::*, Graphics::Gdi::*, System::LibraryLoader::*, UI::WindowsAndMessaging::*,
    },
};
static INPUTS: std::sync::Mutex<Vec<serde_json::Value>> = std::sync::Mutex::new(Vec::new());
static FRAME: AtomicU32 = AtomicU32::new(0);
static WIDTH: AtomicU32 = AtomicU32::new(0);
static HEIGHT: AtomicU32 = AtomicU32::new(0);
unsafe extern "system" fn window(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if matches!(
        m,
        WM_KEYDOWN
            | WM_KEYUP
            | WM_SYSKEYDOWN
            | WM_SYSKEYUP
            | WM_CHAR
            | WM_LBUTTONDOWN
            | WM_LBUTTONUP
    ) {
        let mut input = INPUTS.lock().unwrap();
        if input.len() < 1024 {
            input.push(serde_json::json!({"message":m,"vk":w.0}));
        }
    }
    match m {
        WM_TIMER => {
            FRAME.fetch_add(1, Ordering::Relaxed);
            let _ = InvalidateRect(Some(h), None, false);
            LRESULT(0)
        }
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(h, &mut paint);
            let (width, height) = (
                WIDTH.load(Ordering::Relaxed),
                HEIGHT.load(Ordering::Relaxed),
            );
            let frame = FRAME.load(Ordering::Relaxed);
            let mut pixels = vec![0u32; (width * height) as usize];
            for y in 0..height {
                for x in 0..width {
                    let mut color = (x / 48).wrapping_mul(1_664_525)
                        ^ (y / 48).wrapping_mul(1_013_904_223)
                        ^ frame.wrapping_mul(2_654_435_761);
                    color ^= color >> 13;
                    color = color.wrapping_mul(1_597_334_677);
                    pixels[(y * width + x) as usize] = color & 0x00ffffff;
                }
            }
            let bitmap = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width as i32,
                    biHeight: -(height as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            SetDIBitsToDevice(
                dc,
                0,
                0,
                width,
                height,
                0,
                0,
                0,
                height,
                pixels.as_ptr().cast(),
                &bitmap,
                DIB_RGB_COLORS,
            );
            let _ = EndPaint(h, &paint);
            LRESULT(0)
        }
        WM_CLOSE | WM_DISPLAYCHANGE => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, w, l),
    }
}
pub fn run(
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    seconds: u64,
    input_witness: bool,
    ready_report: Option<&std::path::Path>,
) -> Result<serde_json::Value> {
    ensure!(
        (1..=60).contains(&seconds)
            && width >= 320
            && height >= 200
            && u64::from(width) * u64::from(height) <= 8_388_608,
        "invalid bounded pattern test"
    );
    super::input::dpi_init()?;
    WIDTH.store(width, Ordering::Relaxed);
    HEIGHT.store(height, Ordering::Relaxed);
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = w!("TunaKVM.Native.VideoPattern");
        ensure!(
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(window),
                hInstance: instance.into(),
                lpszClassName: class,
                ..Default::default()
            }) != 0,
            "pattern class registration failed"
        );
        let h = CreateWindowExW(
            if input_witness {
                WINDOW_EX_STYLE(0)
            } else {
                WS_EX_NOACTIVATE
            },
            class,
            w!("TunaKVM bounded video pattern"),
            WS_POPUP,
            x,
            y,
            width as i32,
            height as i32,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        let previous = GetForegroundWindow();
        struct Restore(HWND);
        impl Drop for Restore {
            fn drop(&mut self) {
                unsafe {
                    if !self.0.is_invalid() {
                        let _ = SetForegroundWindow(self.0);
                    }
                }
            }
        }
        let _restore = Restore(previous);
        struct Owned(HWND);
        impl Drop for Owned {
            fn drop(&mut self) {
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
        let _window = Owned(h);
        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        let foreground = input_witness && SetForegroundWindow(h).as_bool();
        if let Some(path) = ready_report {
            std::fs::write(
                path,
                serde_json::to_vec(
                    &serde_json::json!({"pid":std::process::id(),"foreground":foreground,"bounds":[x,y,width,height]}),
                )?,
            )?;
        }
        ensure!(SetTimer(Some(h), 1, 16, None) != 0, "pattern timer failed");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
        let mut m = MSG::default();
        'run: while std::time::Instant::now() < deadline {
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                if m.message == WM_QUIT {
                    break 'run;
                }
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        Ok(
            serde_json::json!({"input_events":*INPUTS.lock().unwrap(),"foreground":foreground,"frames_drawn":FRAME.load(Ordering::Relaxed),"size":[width,height],"kind":"moving_48px_color_blocks","auto_exit_secs":seconds}),
        )
    }
}
