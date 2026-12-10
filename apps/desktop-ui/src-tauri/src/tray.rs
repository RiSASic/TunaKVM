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

#[derive(Debug, Clone, Serialize, Deserialize)]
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

/// 按需创建或唤出主窗口
pub fn open_or_focus_main_window(app: &AppHandle) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        return Ok(());
    }

    let window = WebviewWindowBuilder::new(
        app,
        MAIN_WINDOW_LABEL,
        WebviewUrl::App("index.html".into()),
    )
    .title("TunaKVM")
    .decorations(false)
    .inner_size(940.0, 640.0)
    .min_inner_size(880.0, 600.0)
    .resizable(true)
    .shadow(true)
    .center()
    .visible(true)
    .build()?;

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
    Ok(())
}

pub fn refresh_tray(app: &AppHandle, next: TraySnapshot) -> tauri::Result<()> {
    {
        let tray_state = app.state::<Arc<TrayState>>();
        *tray_state.snapshot.lock().unwrap() = next.clone();
    }
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let menu = build_tray_menu(app, &next)?;
        tray.set_menu(Some(menu))?;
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
    Ok(())
}

fn handle_menu_event(app: AppHandle, id: String) {
    match id.as_str() {
        "open_main" => {
            let _ = open_or_focus_main_window(&app);
        }
        "quit_ui" => {
            app.state::<Arc<TrayState>>()
                .allow_exit
                .store(true, Ordering::SeqCst);
            app.exit(0);
        }
        "quit_all" => {
            let _ = app.state::<Arc<DaemonManager>>().stop();
            app.state::<Arc<TrayState>>()
                .allow_exit
                .store(true, Ordering::SeqCst);
            app.exit(0);
        }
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
