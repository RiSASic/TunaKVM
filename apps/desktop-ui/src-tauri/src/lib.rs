mod daemon;
mod ipc;
mod pairing;
mod single_instance;
mod system;
mod tray;

use daemon::{DaemonManager, DaemonRuntimeState, FavoritePeer, LogEntry};
use pairing::KeyPairOutcome;
use serde_json::Value;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use system::{AutostartStatus, FirewallStatus, LocalHostInfo, PairingResult, UpdateInfo};
use tauri::{AppHandle, Manager, RunEvent, State};
use tray::{TraySnapshot, TrayState};

#[tauri::command]
fn get_local_host_info() -> LocalHostInfo {
    system::get_local_host_info()
}

#[tauri::command]
fn open_macos_privacy_settings(pane: String) -> Result<(), String> {
    system::open_macos_privacy_settings(&pane).map_err(|e| format!("{e:#}"))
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
    manager.stop().map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn restart_daemon(
    manager: State<'_, Arc<DaemonManager>>,
    exe_path: Option<String>,
    config_path: Option<String>,
) -> Result<u32, String> {
    let _ = manager.stop();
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
fn read_config_summary(config_path: String) -> Result<Value, String> {
    daemon::read_config_summary(&config_path).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn update_edge_config(
    config_path: String,
    edge: String,
    dwell_ms: u64,
    max_speed: i32,
) -> Result<(), String> {
    daemon::update_edge_config(&config_path, &edge, dwell_ms, max_speed)
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn update_peer_edge_config(
    config_path: String,
    peer_id: String,
    edge: String,
) -> Result<(), String> {
    daemon::update_peer_edge_config(&config_path, &peer_id, &edge).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn get_favorites() -> Vec<FavoritePeer> {
    daemon::load_favorites()
}

#[tauri::command]
fn save_favorites(list: Vec<FavoritePeer>) -> Result<(), String> {
    daemon::save_favorites(&list).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn remove_favorite_peer(
    manager: State<'_, Arc<DaemonManager>>,
    peer_id: String,
) -> Result<(), String> {
    let cfg = manager.state(false).config_path;
    daemon::remove_trusted_peer(&cfg, &peer_id).map_err(|e| format!("{e:#}"))?;
    let _ = manager.stop();
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let _ = manager.start(None, None);
    Ok(())
}

#[tauri::command]
fn get_ui_prefs() -> Value {
    daemon::load_ui_prefs()
}

#[tauri::command]
fn save_ui_prefs(prefs: Value) -> Result<(), String> {
    daemon::save_ui_prefs(&prefs).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn get_autostart_status() -> AutostartStatus {
    system::get_autostart_status()
}

#[tauri::command]
fn set_autostart(enabled: bool, minimized: bool) -> Result<AutostartStatus, String> {
    system::set_autostart(enabled, minimized).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn check_firewall_status(exe_path: String) -> FirewallStatus {
    system::check_firewall_status(&exe_path)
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
    let _ = manager.stop();
    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    let _ = manager.start_and_verify(None, None).await;
    Ok(outcome)
}

#[tauri::command]
async fn start_pairing(
    manager: State<'_, Arc<DaemonManager>>,
    mode: String,
    address: String,
    code: Option<String>,
    alias: Option<String>,
) -> Result<PairingResult, String> {
    let state = manager.state(false);
    let cfg_path = std::path::PathBuf::from(&state.config_path);
    let cfg_dir = cfg_path
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(daemon::user_data_dir);
    let identity_dir = cfg_dir.join(".identity");
    let peers_dir = cfg_dir.join("peers");
    let _ = std::fs::create_dir_all(&peers_dir);
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let cert_out = peers_dir.join(format!("pair_{ts}.der"));
    let cert_out_str = cert_out.to_string_lossy().into_owned();
    let identity_str = identity_dir.to_string_lossy().into_owned();
    let exe = state.exe_path.clone();
    let addr_for_cli = address.clone();

    let res = tokio::task::spawn_blocking(move || {
        system::run_pairing_cli(&exe, &mode, &identity_str, &addr_for_cli, &cert_out_str, code)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("{e:#}"))?;

    // 若 6 位码配对成功且生成了证书，自动加入 trusted_peers + 常用电脑并重启服务
    if let (Some(fp), Ok(cert_bytes)) = (res.fingerprint.as_deref(), std::fs::read(&cert_out)) {
        let _ = std::fs::remove_file(&cert_out);
        let peer_addr = if address.contains(':') {
            address.clone()
        } else {
            format!("{}:24872", address.trim())
        };
        let _ = daemon::enroll_trusted_peer(
            &state.config_path,
            &peer_addr,
            fp,
            &cert_bytes,
            alias.as_deref(),
        );
        let _ = manager.stop();
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        let _ = manager.start(None, None);
    }

    Ok(res)
}

#[tauri::command]
fn sync_tray_state(app: AppHandle, snapshot: TraySnapshot) -> Result<(), String> {
    tray::refresh_tray(&app, snapshot).map_err(|e| e.to_string())
}

#[tauri::command]
fn window_minimize(app: AppHandle) {
    if let Some(w) = app.get_webview_window(tray::MAIN_WINDOW_LABEL) {
        let _ = w.minimize();
    }
}

#[tauri::command]
fn window_toggle_maximize(app: AppHandle) -> bool {
    if let Some(w) = app.get_webview_window(tray::MAIN_WINDOW_LABEL) {
        let is_max = w.is_maximized().unwrap_or(false);
        if is_max {
            let _ = w.unmaximize();
            return false;
        } else {
            let _ = w.maximize();
            return true;
        }
    }
    false
}

#[tauri::command]
fn window_close(app: AppHandle) {
    // 彻底销毁 WebView2 窗口，由 RunEvent::ExitRequested 保持纯 Rust 零内存托盘驻留
    if let Some(w) = app.get_webview_window(tray::MAIN_WINDOW_LABEL) {
        let _ = w.destroy();
    }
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
            rpc_call,
            probe_daemon,
            get_local_host_info,
            open_macos_privacy_settings,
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
            start_pairing,
            sync_tray_state,
            window_minimize,
            window_toggle_maximize,
            window_close,
        ])
        .setup(move |app| {
            tray::setup_tray(app.handle())?;
            app.state::<single_instance::SingleInstanceGuard>()
                .start_wake_listener(app.handle().clone());

            // 默认管理员提权后：启动时自动为当前安装路径写入入站/出站防火墙放行规则，并自动无黑框拉起后台服务
            let mgr = daemon_for_setup.clone();
            tauri::async_runtime::spawn(async move {
                let daemon_exe = mgr.state(false).exe_path;
                let ui_exe = std::env::current_exe()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let mgr_fw = mgr.clone();
                let fw_daemon_exe = daemon_exe.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    match system::ensure_firewall_rules_silent(&fw_daemon_exe, &ui_exe) {
                        Ok(st) if st.allowed => {
                            mgr_fw.push_log("info", format!("防火墙规则已自动就绪: {}", st.detail));
                        }
                        Ok(st) => {
                            mgr_fw.push_log("warn", format!("防火墙规则检查提示: {}", st.detail));
                        }
                        Err(e) => {
                            mgr_fw.push_log("warn", format!("自动写入防火墙规则异常: {e:#}"));
                        }
                    }
                })
                .await;

                if !ipc::probe_daemon().await {
                    let _ = mgr.start_and_verify(None, None).await;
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
            }
        }
    });
}
