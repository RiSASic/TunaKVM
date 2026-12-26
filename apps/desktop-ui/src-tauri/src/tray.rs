//! Zero-RAM Idle Tray + 原生无边框窗口：
//! - 主窗口无系统边框（decorations=false），默认 940×640，最小 880×600。
//! - 关闭窗口即彻底销毁 WebView2 实例，仅保留纯 Rust 系统托盘驻留后台（零界面内存）。
//! - 托盘菜单严格对齐新版双模式（coop / takeover）与独立音频收发（send / receive）。

use crate::daemon::DaemonManager;
use crate::ipc;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

pub const MAIN_WINDOW_LABEL: &str = "main";
pub const TRAY_ID: &str = "tunakvm-tray";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraySnapshot {
    pub online: bool,
    pub focus_label: String,
    pub peer_id: Option<String>,
    pub peer_label: String,
    pub work_mode: String,
    pub send_audio: bool,
    pub receive_audio: bool,
    pub mute_local_on_send: bool,
}

impl Default for TraySnapshot {
    fn default() -> Self {
        Self {
            online: false,
            focus_label: "本机".into(),
            peer_id: None,
            peer_label: "对端电脑".into(),
            work_mode: "coop".into(),
            send_audio: false,
            receive_audio: false,
            mute_local_on_send: false,
        }
    }
}

pub struct TrayState {
    pub allow_exit: AtomicBool,
    pub snapshot: Mutex<TraySnapshot>,
}

impl TrayState {
    pub fn new() -> Self {
        Self {
            allow_exit: AtomicBool::new(false),
            snapshot: Mutex::new(TraySnapshot::default()),
        }
    }
}

/// 清理 Windows 下 tao 事件循环在 (0,0) 创建的可见 14x14 `Tao Thread Event Target` 辅助窗口，
/// 彻底消除桌面左上角残留的异常小窗口，同时保留该 HWND 接收 PostMessage/SendMessage 的能力。
#[cfg(windows)]
pub fn sanitize_windows_event_target_window() {
    use std::ffi::c_void;

    type Hwnd = *mut c_void;
    const SW_HIDE: i32 = 0;
    const GWL_STYLE: i32 = -16;
    const WS_VISIBLE: i32 = 0x1000_0000_u32 as i32;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_FRAMECHANGED: u32 = 0x0020;

    #[link(name = "user32")]
    extern "system" {
        fn EnumWindows(
            lp_enum_func: extern "system" fn(Hwnd, isize) -> i32,
            l_param: isize,
        ) -> i32;
        fn GetWindowThreadProcessId(h_wnd: Hwnd, lpdw_process_id: *mut u32) -> u32;
        fn GetClassNameW(h_wnd: Hwnd, lp_class_name: *mut u16, n_max_count: i32) -> i32;
        fn IsWindowVisible(h_wnd: Hwnd) -> i32;
        fn ShowWindow(h_wnd: Hwnd, n_cmd_show: i32) -> i32;
        fn GetWindowLongW(h_wnd: Hwnd, n_index: i32) -> i32;
        fn SetWindowLongW(h_wnd: Hwnd, n_index: i32, dw_new_long: i32) -> i32;
        fn SetWindowPos(
            h_wnd: Hwnd,
            h_wnd_insert_after: Hwnd,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            u_flags: u32,
        ) -> i32;
    }

    extern "system" fn enum_proc(hwnd: Hwnd, l_param: isize) -> i32 {
        let current_pid = l_param as u32;
        let mut pid: u32 = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid != current_pid {
                return 1;
            }
            let mut buf = [0u16; 128];
            let len = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if len <= 0 {
                return 1;
            }
            let cls = String::from_utf16_lossy(&buf[..len as usize]);
            if cls == "Tao Thread Event Target" && IsWindowVisible(hwnd) != 0 {
                ShowWindow(hwnd, SW_HIDE);
                let style = GetWindowLongW(hwnd, GWL_STYLE);
                if (style & WS_VISIBLE) != 0 {
                    SetWindowLongW(hwnd, GWL_STYLE, style & !WS_VISIBLE);
                    SetWindowPos(
                        hwnd,
                        std::ptr::null_mut(),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                    );
                }
            }
        }
        1
    }

    let pid = std::process::id();
    unsafe {
        EnumWindows(enum_proc, pid as isize);
    }
}

#[cfg(not(windows))]
pub fn sanitize_windows_event_target_window() {}

/// 按需创建或唤出主窗口：
/// - macOS 使用原生标题栏、交通灯、原生全屏与缩放，绝不照搬 Windows 无边框悬浮窗。
/// - Windows/Linux 明确分离最小化、隐藏到托盘、关闭当前控制窗口与彻底退出语义，
///   且不在 WM_SIZE/Resized 中同步调用 set_size 引发重入。
pub fn open_or_focus_main_window(app: &AppHandle) -> tauri::Result<()> {
    sanitize_windows_event_target_window();

    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        return Ok(());
    }

    let mut builder = WebviewWindowBuilder::new(
        app,
        MAIN_WINDOW_LABEL,
        WebviewUrl::App("index.html".into()),
    )
    .title("TunaKVM")
    .disable_drag_drop_handler()
    .resizable(true)
    .center()
    .visible(true);

    #[cfg(target_os = "macos")]
    {
        builder = builder
            .decorations(true)
            .inner_size(1060.0, 700.0)
            .min_inner_size(920.0, 620.0);
    }

    #[cfg(not(target_os = "macos"))]
    {
        builder = builder
            .decorations(false)
            .inner_size(980.0, 660.0)
            .min_inner_size(880.0, 600.0)
            .shadow(true);
    }

    let window = builder.build()?;

    let win_clone = window.clone();
    window.on_window_event(move |event| {
        if let tauri::WindowEvent::CloseRequested { api, .. } = event {
            // 关闭当前控制窗口：隐藏到托盘，不销毁后台守护进程
            api.prevent_close();
            let _ = win_clone.hide();
        }
    });

    sanitize_windows_event_target_window();
    let _ = window.set_focus();
    Ok(())
}

pub fn build_tray_menu(app: &AppHandle, snap: &TraySnapshot) -> tauri::Result<Menu<tauri::Wry>> {
    let mode_text = if snap.work_mode == "takeover" {
        "单机全屏接管"
    } else {
        "双机协同"
    };
    let status_text = if snap.online {
        format!("● {mode_text} · 当前控制: {}", snap.focus_label)
    } else {
        "○ 服务未开启（点击打开主界面）".into()
    };

    let status_item = MenuItem::with_id(app, "tray_status", status_text, false, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;

    let focus_local = MenuItem::with_id(app, "focus_local", "切回本机控制", true, None::<&str>)?;
    let focus_peer = MenuItem::with_id(
        app,
        "focus_peer",
        format!("切过去控制 {}", snap.peer_label),
        snap.peer_id.is_some(),
        None::<&str>,
    )?;

    let mode_coop = MenuItem::with_id(
        app,
        "mode_coop",
        if snap.work_mode != "takeover" {
            "✓ 双机协同模式"
        } else {
            "  双机协同模式"
        },
        true,
        None::<&str>,
    )?;
    let mode_takeover = MenuItem::with_id(
        app,
        "mode_takeover",
        if snap.work_mode == "takeover" {
            format!("✓ 单机全屏接管 ({})", snap.peer_label)
        } else {
            format!("  单机全屏接管 ({})", snap.peer_label)
        },
        snap.peer_id.is_some(),
        None::<&str>,
    )?;
    let mode_sub = Submenu::with_items(app, "工作模式", true, &[&mode_coop, &mode_takeover])?;

    let audio_send = MenuItem::with_id(
        app,
        "toggle_audio_send",
        if snap.send_audio {
            "✓ 发送本机声音"
        } else {
            "  发送本机声音"
        },
        true,
        None::<&str>,
    )?;
    let audio_recv = MenuItem::with_id(
        app,
        "toggle_audio_receive",
        if snap.receive_audio {
            "✓ 接收对方声音"
        } else {
            "  接收对方声音"
        },
        true,
        None::<&str>,
    )?;
    let audio_sub = Submenu::with_items(app, "声音收发", true, &[&audio_send, &audio_recv])?;

    let sep2 = PredefinedMenuItem::separator(app)?;
    let release_item = MenuItem::with_id(
        app,
        "emergency_release",
        if snap.work_mode == "takeover" {
            "退出接管并恢复副机画面 (Ctrl+Alt+F12)"
        } else {
            "紧急收回控制 (Ctrl+Alt+F12)"
        },
        true,
        None::<&str>,
    )?;
    let sep3 = PredefinedMenuItem::separator(app)?;
    let open_item = MenuItem::with_id(app, "open_main", "打开主界面", true, None::<&str>)?;
    let quit_ui = MenuItem::with_id(app, "quit_ui", "仅退出托盘界面", true, None::<&str>)?;
    let quit_all = MenuItem::with_id(
        app,
        "quit_all",
        "完全退出并关闭服务",
        true,
        None::<&str>,
    )?;

    Menu::with_items(
        app,
        &[
            &status_item,
            &sep1,
            &focus_local,
            &focus_peer,
            &mode_sub,
            &audio_sub,
            &sep2,
            &release_item,
            &sep3,
            &open_item,
            &quit_ui,
            &quit_all,
        ],
    )
}

pub fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let snap = app.state::<Arc<TrayState>>().snapshot.lock().unwrap().clone();
    let menu = build_tray_menu(app, &snap)?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip("TunaKVM — 多电脑协同")
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let _ = open_or_focus_main_window(tray.app_handle());
            }
        })
        .on_menu_event(|app, event| {
            let id = event.id().as_ref().to_string();
            handle_menu_event(app.clone(), id);
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    builder.build(app)?;
    sanitize_windows_event_target_window();
    Ok(())
}

/// 仅当快照字段真正发生变化时才异步重建托盘菜单，彻底杜绝每 800ms 轮询在 Windows
/// `TrackPopupMenu` 模态右键菜单期间重建 HMENU 引发的跨进程 UI 死锁 (`AppHangXProcB1`)。
pub fn refresh_tray(app: &AppHandle, next: TraySnapshot) -> tauri::Result<()> {
    {
        let tray_state = app.state::<Arc<TrayState>>();
        let mut guard = tray_state.snapshot.lock().unwrap();
        if *guard == next {
            return Ok(());
        }
        *guard = next.clone();
    }

    let app_handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(tray) = app_handle.tray_by_id(TRAY_ID) {
            if let Ok(menu) = build_tray_menu(&app_handle, &next) {
                let _ = tray.set_menu(Some(menu));
            }
            let tip = if next.online {
                let mode = if next.work_mode == "takeover" {
                    "全屏接管中"
                } else {
                    "双机协同"
                };
                format!("TunaKVM · {mode} · 当前控制: {}", next.focus_label)
            } else {
                "TunaKVM · 服务未开启".into()
            };
            let _ = tray.set_tooltip(Some(tip));
        }
    });
    Ok(())
}

#[cfg(target_os = "macos")]
const EXIT_LIMIT: std::time::Duration = std::time::Duration::from_millis(2000);
#[cfg(not(target_os = "macos"))]
const EXIT_LIMIT: std::time::Duration = std::time::Duration::from_millis(280);
pub fn request_exit(app: AppHandle, all:bool){
    static EXITING:AtomicBool=AtomicBool::new(false);
    if EXITING.swap(true,Ordering::AcqRel){return}
    let start=std::time::Instant::now();
    let stamp=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis();
    std::thread::spawn(move ||{
        #[cfg(windows)]
        if let Ok(exe)=std::env::current_exe(){
            let _=std::process::Command::new(exe).args(["--observe-exit",&std::process::id().to_string(),&stamp.to_string()]).spawn();
        }
        std::thread::sleep(EXIT_LIMIT.saturating_sub(start.elapsed()));
        std::process::exit(124);
    });
    tauri::async_runtime::spawn(async move {
        #[cfg(windows)]
        let all = all && !crate::daemon::service_managed().unwrap_or(true);
        if all {
            let manager=app.state::<Arc<DaemonManager>>().inner().clone();
            let _=manager.stop().await;
        }
        app.state::<Arc<TrayState>>().allow_exit.store(true, Ordering::SeqCst);
        #[cfg(windows)]
        {
            let ui=app.clone();
            let _=app.run_on_main_thread(move||{
                ui.cleanup_before_exit();
                std::process::exit(0);
            });
        }
        #[cfg(not(windows))]
        app.exit(0);
    });
}
#[cfg(all(windows,debug_assertions))]
pub fn exercise_quit(app:AppHandle){
    handle_menu_event(app,"quit_all".into())
}
fn handle_menu_event(app: AppHandle, id: String) {
    match id.as_str() {
        "open_main" => {
            let _ = open_or_focus_main_window(&app);
        }
        "quit_ui" => request_exit(app,false),
        "quit_all" => request_exit(app,true),
        "focus_local" => {
            spawn_tray_rpc("switch", json!({ "target": "local" }));
        }
        "focus_peer" => {
            let peer = app
                .state::<Arc<TrayState>>()
                .snapshot
                .lock()
                .unwrap()
                .peer_id
                .clone();
            if let Some(target) = peer {
                spawn_tray_rpc("switch", json!({ "target": target }));
            }
        }
        "mode_coop" => {
            spawn_tray_rpc("mode.set", json!({ "mode": "coop" }));
        }
        "mode_takeover" => {
            let peer = app
                .state::<Arc<TrayState>>()
                .snapshot
                .lock()
                .unwrap()
                .peer_id
                .clone();
            if let Some(target) = peer {
                spawn_tray_rpc("mode.set", json!({ "mode": "takeover", "target": target }));
            }
        }
        "toggle_audio_send" => {
            let snap = app.state::<Arc<TrayState>>().snapshot.lock().unwrap().clone();
            spawn_tray_rpc(
                "audio.set_transceiver",
                json!({
                    "send_enabled": !snap.send_audio,
                    "receive_enabled": snap.receive_audio,
                    "mute_local_on_send": snap.mute_local_on_send,
                }),
            );
        }
        "toggle_audio_receive" => {
            let snap = app.state::<Arc<TrayState>>().snapshot.lock().unwrap().clone();
            spawn_tray_rpc(
                "audio.set_transceiver",
                json!({
                    "send_enabled": snap.send_audio,
                    "receive_enabled": !snap.receive_audio,
                    "mute_local_on_send": snap.mute_local_on_send,
                }),
            );
        }
        "emergency_release" => spawn_tray_rpc("release", json!({})),
        _ => {}
    }
}

fn spawn_tray_rpc(method: &'static str, params: serde_json::Value) {
    tauri::async_runtime::spawn(async move {
        let _ = ipc::call_rpc(method, params).await;
    });
}
