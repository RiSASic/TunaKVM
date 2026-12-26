mod daemon;
mod ipc;
mod pairing;
mod readiness;
mod single_instance;
mod system;
mod tray;

use daemon::{DaemonManager, DaemonRuntimeState, FavoritePeer, LogEntry};
use pairing::KeyPairOutcome;
use serde_json::Value;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use system::{AutostartStatus, FirewallStatus, LocalHostInfo, UpdateInfo};
use tauri::{AppHandle, Manager, RunEvent, State};
use tray::{TraySnapshot, TrayState};

#[tauri::command]
async fn get_host_readiness() -> Value {
    readiness::check().await
}

#[tauri::command]
async fn get_local_host_info() -> LocalHostInfo {
    tokio::task::spawn_blocking(system::get_local_host_info)
        .await
        .unwrap_or_else(|_| LocalHostInfo {
            computer_name: "本机".into(),
            local_ip: "127.0.0.1".into(),
            is_elevated: false,
        })
}

#[tauri::command]
fn open_macos_privacy_settings(pane: String) -> Result<(), String> {
    system::open_macos_privacy_settings(&pane).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn reset_macos_privacy_permissions() -> Result<(), String> {
    system::reset_macos_privacy_permissions().map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn setup_macos_local_signing(
    app: AppHandle,
    manager: State<'_, Arc<DaemonManager>>,
) -> Result<(), String> {
    let bundle = tokio::task::spawn_blocking(system::run_macos_local_signing_setup)
        .await
        .map_err(|e| format!("配置任务异常: {e}"))?
        .map_err(|e| format!("{e:#}"))?;
    let _ = manager.stop().await;
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(r#"sleep 1; /usr/bin/open -n -a "$1""#)
            .arg("tunakvm-relaunch")
            .arg(&bundle)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        tray::request_exit(app, false);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (app, bundle);
    Ok(())
}

#[tauri::command]
async fn check_github_update() -> Result<UpdateInfo, String> {
    tokio::task::spawn_blocking(system::check_github_update)
        .await
        .map_err(|e| format!("更新检查任务异常: {e}"))?
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn open_external_url(url: String) -> Result<(), String> {
    system::open_external_url(&url).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn ensure_daemon_running(manager: State<'_, Arc<DaemonManager>>) -> Result<bool, String> {
    if ipc::probe_daemon().await {
        return Ok(true);
    }
    manager
        .start_and_verify(None, None)
        .await
        .map(|_| true)
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn open_peer_preview(app: AppHandle, peer: String) -> Result<(), String> {
    if peer.len()!=64 || !peer.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("无效的配对设备".into());
    }
    let label = format!("preview-{peer}");
    if let Some(view) = app.get_webview_window(&label) {
        let _ = view.unminimize();
        return view.set_focus().map_err(|e| e.to_string());
    }
    tauri::WebviewWindowBuilder::new(&app, label, tauri::WebviewUrl::App("index.html".into()))
        .title(format!("TunaKVM Preview · {}", &peer[..8]))
        .inner_size(800.0, 450.0)
        .resizable(true)
        .build()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn rpc_call(method: String, params: Option<Value>) -> Result<Value, String> {
    ipc::call_rpc(&method, params.unwrap_or_else(|| serde_json::json!({})))
        .await
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn probe_daemon() -> bool {
    ipc::probe_daemon().await
}

#[tauri::command]
async fn get_daemon_state(
    manager: State<'_, Arc<DaemonManager>>,
) -> Result<DaemonRuntimeState, String> {
    let reachable = ipc::probe_daemon().await;
    Ok(manager.state(reachable))
}

#[tauri::command]
async fn start_daemon(
    manager: State<'_, Arc<DaemonManager>>,
    exe_path: Option<String>,
    config_path: Option<String>,
) -> Result<u32, String> {
    manager
        .start_and_verify(exe_path, config_path)
        .await
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn stop_daemon(manager: State<'_, Arc<DaemonManager>>) -> Result<(), String> {
    #[cfg(windows)]
    if daemon::service_managed().map_err(|e| e.to_string())? {
        return Err("请在管理员终端使用 --stop-service 停止系统服务。退出托盘会保留后台连接。".into());
    }
    manager.stop().await.map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn restart_daemon(
    manager: State<'_, Arc<DaemonManager>>,
    exe_path: Option<String>,
    config_path: Option<String>,
) -> Result<u32, String> {
    manager.stop().await.map_err(|e| format!("{e:#}"))?;
    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    manager
        .start_and_verify(exe_path, config_path)
        .await
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn cancel_pairing() {
    pairing::cancel_active_pairing();
}

#[tauri::command]
fn get_recent_logs(manager: State<'_, Arc<DaemonManager>>) -> Vec<LogEntry> {
    manager.recent_logs()
}

#[tauri::command]
async fn read_config_summary(config_path: String) -> Result<Value, String> {
    tokio::task::spawn_blocking(move || daemon::read_config_summary(&config_path))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn update_edge_config(
    config_path: String,
    edge: String,
    dwell_ms: u64,
    max_speed: i32,
) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        daemon::update_edge_config(&config_path, &edge, dwell_ms, max_speed)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn update_peer_edge_config(
    config_path: String,
    peer_id: String,
    edge: String,
) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        daemon::update_peer_edge_config(&config_path, &peer_id, &edge)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn get_favorites() -> Vec<FavoritePeer> {
    tokio::task::spawn_blocking(daemon::load_favorites)
        .await
        .unwrap_or_default()
}

#[tauri::command]
async fn save_favorites(list: Vec<FavoritePeer>) -> Result<(), String> {
    tokio::task::spawn_blocking(move || daemon::save_favorites(&list))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn remove_favorite_peer(
    manager: State<'_, Arc<DaemonManager>>,
    peer_id: String,
) -> Result<(), String> {
    let cfg = manager.state(false).config_path;
    tokio::task::spawn_blocking(move || daemon::remove_trusted_peer(&cfg, &peer_id))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))?;
    manager.stop().await.map_err(|e| format!("{e:#}"))?;
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    manager.start_and_verify(None, None).await.map_err(|e| format!("配置已更新，后台未能恢复连接。{e:#}"))?;
    Ok(())
}

#[tauri::command]
async fn get_ui_prefs() -> Value {
    tokio::task::spawn_blocking(daemon::load_ui_prefs)
        .await
        .unwrap_or_else(|_| serde_json::json!({}))
}

#[tauri::command]
async fn save_ui_prefs(prefs: Value) -> Result<(), String> {
    tokio::task::spawn_blocking(move || daemon::save_ui_prefs(&prefs))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn get_autostart_status() -> AutostartStatus {
    tokio::task::spawn_blocking(system::get_autostart_status)
        .await
        .unwrap_or(AutostartStatus {
            supported: false,
            enabled: false,
            minimized: true,
            command: None,
        })
}

#[tauri::command]
async fn set_autostart(enabled: bool, minimized: bool) -> Result<AutostartStatus, String> {
    tokio::task::spawn_blocking(move || system::set_autostart(enabled, minimized))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn check_firewall_status(exe_path: String) -> FirewallStatus {
    tokio::task::spawn_blocking(move || system::check_firewall_status(&exe_path))
        .await
        .unwrap_or(FirewallStatus {
            supported: false,
            allowed: false,
            rule_name: None,
            detail: "firewall probe task failed".into(),
        })
}

#[tauri::command]
async fn allow_firewall_rule(exe_path: String) -> Result<FirewallStatus, String> {
    tokio::task::spawn_blocking(move || system::allow_firewall_rule(&exe_path))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

/// 首次通过「对方局域网 IP + 自定义连接密钥 + 备注名」建立双向互信并自动保存为常用电脑，随后重启后台服务直连
#[tauri::command]
async fn pair_with_custom_key(
    manager: State<'_, Arc<DaemonManager>>,
    target_ip: String,
    secret_key: String,
    alias: Option<String>,
) -> Result<KeyPairOutcome, String> {
    let state = manager.state(false);
    let outcome = pairing::pair_with_custom_key(
        &state.exe_path,
        &state.config_path,
        &target_ip,
        &secret_key,
        alias,
    )
    .await
    .map_err(|e| format!("{e:#}"))?;

    // 写入 trusted_peers 后自动重启后台服务，立即发起加密 QUIC 直连
    manager.stop().await.map_err(|e| format!("{e:#}"))?;
    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    manager.start_and_verify(None, None).await.map_err(|e| format!("配对已保存，后台未能恢复连接。{e:#}"))?;
    Ok(outcome)
}

#[tauri::command]
async fn sync_tray_state(app: AppHandle, snapshot: TraySnapshot) -> Result<(), String> {
    tray::refresh_tray(&app, snapshot).map_err(|e| e.to_string())
}

/// 行为 1：最小化到任务栏
#[tauri::command]
async fn window_minimize(app: AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(w) = handle.get_webview_window(tray::MAIN_WINDOW_LABEL) {
            let _ = w.minimize();
        }
    });
}

#[tauri::command]
async fn window_toggle_maximize(app: AppHandle) -> bool {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let handle = app.clone();
    if app
        .run_on_main_thread(move || {
            let next = if let Some(w) = handle.get_webview_window(tray::MAIN_WINDOW_LABEL) {
                let is_max = w.is_maximized().unwrap_or(false);
                if is_max {
                    let _ = w.unmaximize();
                    false
                } else {
                    let _ = w.maximize();
                    true
                }
            } else {
                false
            };
            let _ = tx.send(next);
        })
        .is_err()
    {
        return false;
    }
    rx.await.unwrap_or(false)
}

/// 行为 2：隐藏到系统托盘（保留后台守护进程）
#[tauri::command]
async fn window_hide_to_tray(app: AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(w) = handle.get_webview_window(tray::MAIN_WINDOW_LABEL) {
            let _ = w.hide();
        }
    });
}

/// 行为 3：关闭当前控制窗口（异步隐藏到托盘，绝不在 WebView2 同步 IPC 中销毁 HWND）
#[tauri::command]
async fn window_close(app: AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(w) = handle.get_webview_window(tray::MAIN_WINDOW_LABEL) {
            let _ = w.hide();
        }
    });
}

/// 行为 4：彻底退出 TunaKVM（可选停止后台服务并销毁托盘图标）
#[tauri::command]
async fn window_quit(app: AppHandle, stop_daemon: Option<bool>) {
    tray::request_exit(app,stop_daemon.unwrap_or(true));
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // 1. 全局单实例互斥锁：严禁启动第二个托盘进程；若已运行则立即唤醒并聚焦已有主窗口后退出
    let Some(single_guard) = single_instance::SingleInstanceGuard::acquire() else {
        return;
    };

    let minimized = std::env::args().any(|a| a == "--minimized");
    let daemon_manager = Arc::new(DaemonManager::new());
    let tray_state = Arc::new(TrayState::new());

    let daemon_for_setup = daemon_manager.clone();
    let app = tauri::Builder::default()
        .manage(single_guard)
        .manage(daemon_manager)
        .manage(tray_state.clone())
        .invoke_handler(tauri::generate_handler![
            get_host_readiness,
            open_peer_preview,
            rpc_call,
            probe_daemon,
            get_local_host_info,
            open_macos_privacy_settings,
            reset_macos_privacy_permissions,
            setup_macos_local_signing,
            check_github_update,
            open_external_url,
            ensure_daemon_running,
            get_daemon_state,
            start_daemon,
            stop_daemon,
            restart_daemon,
            cancel_pairing,
            get_recent_logs,
            read_config_summary,
            update_edge_config,
            update_peer_edge_config,
            get_favorites,
            save_favorites,
            remove_favorite_peer,
            get_ui_prefs,
            save_ui_prefs,
            get_autostart_status,
            set_autostart,
            check_firewall_status,
            allow_firewall_rule,
            pair_with_custom_key,
            sync_tray_state,
            window_minimize,
            window_toggle_maximize,
            window_hide_to_tray,
            window_close,
            window_quit,
        ])
        .setup(move |app| {
            tray::setup_tray(app.handle())?;
            app.state::<single_instance::SingleInstanceGuard>()
                .start_wake_listener(app.handle().clone());

            let mgr = daemon_for_setup.clone();
            let startup_handle = app.handle().clone();
            #[cfg(all(windows,debug_assertions))]
            let test_handle=app.handle().clone();
            tauri::async_runtime::spawn(async move {
                if !ipc::probe_daemon().await {
                    if mgr.start_and_verify(None, None).await.is_ok() {
                        #[cfg(all(windows,debug_assertions))]
                        if std::env::args().any(|a|a=="--tray-exit-smoke") {
                            tokio::time::sleep(std::time::Duration::from_millis(900)).await;
                            let ui=test_handle.clone();
                            let _=test_handle.run_on_main_thread(move||tray::exercise_quit(ui));
                        }
                    }
                } else {
                    #[cfg(target_os = "macos")]
                    {
                        // Refresh orphaned daemon/bridge after macOS "Quit & Reopen" so newly granted TCC permissions take effect.
                        let idle = ipc::call_rpc("status", serde_json::json!({}))
                            .await
                            .ok()
                            .is_some_and(|st| {
                                st["focus"] == "local" && st["mode"]["session"].is_null()
                            });
                        if idle && mgr.stop().await.is_ok() {
                            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                            let _ = mgr.start_and_verify(None, None).await;
                        }
                    }
                }
                if minimized && cfg!(any(windows, target_os = "macos")) {
                    // Give the native input worker time to send its first heartbeat.
                    tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
                    let ready = ipc::call_rpc("permissions.get", serde_json::json!({}))
                        .await.ok().is_some_and(|p| p["sharing_ready"] == true &&
                            p["input"]["uipi_blocked"] == false &&
                            (!cfg!(target_os = "macos") || p["system"]["input_ready"] == true));
                    if !ready {
                        let ui = startup_handle.clone();
                        let _ = startup_handle.run_on_main_thread(move || {
                            let _ = tray::open_or_focus_main_window(&ui);
                        });
                    }
                }
            });

            if !minimized {
                tray::open_or_focus_main_window(app.handle())?;
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building TunaKVM desktop UI");

    // 零内存托盘循环：关闭主窗口即彻底销毁 WebView2，除非用户在托盘明确选择退出
    app.run(move |app_handle, event| {
        if let RunEvent::ExitRequested { api, .. } = event {
            let state = app_handle.state::<Arc<TrayState>>();
            if !state.allow_exit.load(Ordering::SeqCst) {
                api.prevent_exit();
                #[cfg(target_os = "macos")]
                tray::request_exit(app_handle.clone(), true);
            }
        }
    });
}
