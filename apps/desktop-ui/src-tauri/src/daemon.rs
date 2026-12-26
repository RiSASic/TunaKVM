//! 无黑框（CREATE_NO_WINDOW）守护进程生命周期管理、%APPDATA%\TunaKVM 用户数据目录隔离、
//! 常用电脑/权限配置持久化与有界日志环形缓冲（最多 200 条）。

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

#[cfg(windows)]
pub fn service_managed() -> Result<bool> {
    use windows_service::{service::ServiceAccess, service_manager::{ServiceManager,ServiceManagerAccess}};
    let scm = ServiceManager::local_computer(None::<&str>,ServiceManagerAccess::CONNECT)?;
    match scm.open_service("TunaKVM",ServiceAccess::QUERY_STATUS) {
        Ok(_) => Ok(true),
        Err(windows_service::Error::Winapi(e)) if e.raw_os_error()==Some(1060) => Ok(false),
        Err(e) => Err(e.into()),
    }
}

const MAX_LOG_LINES: usize = 200;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogEntry {
    pub ts: String,
    pub level: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonRuntimeState {
    pub managed_pid: Option<u32>,
    pub active_pid: Option<u32>,
    pub listen_port: u16,
    pub is_elevated: bool,
    pub exe_path: String,
    pub config_path: String,
    pub data_dir: String,
    pub pipe_reachable: bool,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FavoritePeer {
    pub id: String,
    pub address: String,
    pub alias: String,
    #[serde(default = "default_edge_right")]
    pub edge: String,
}

fn default_edge_right() -> String {
    "right".into()
}

pub struct DaemonManager {
    child: Mutex<Option<Child>>,
    exe_path: Mutex<String>,
    config_path: Mutex<String>,
    data_dir: Mutex<String>,
    last_error: Mutex<Option<String>>,
    logs: Arc<Mutex<VecDeque<LogEntry>>>,
}

impl DaemonManager {
    pub fn new() -> Self {
        let (exe, cfg, data_dir) = discover_default_paths();
        Self {
            child: Mutex::new(None),
            exe_path: Mutex::new(exe),
            config_path: Mutex::new(cfg),
            data_dir: Mutex::new(data_dir),
            last_error: Mutex::new(None),
            logs: Arc::new(Mutex::new(VecDeque::with_capacity(MAX_LOG_LINES))),
        }
    }

    pub fn push_log(&self, level: &str, message: String) {
        push_log_to(&self.logs, level, message);
    }

    pub fn recent_logs(&self) -> Vec<LogEntry> {
        self.logs.lock().unwrap().iter().cloned().collect()
    }

    pub fn state(&self, pipe_reachable: bool) -> DaemonRuntimeState {
        let mut guard = self.child.lock().unwrap();
        let pid = match guard.as_mut() {
            Some(c) => match c.try_wait() {
                Ok(None) => Some(c.id()),
                Ok(Some(exit_status)) => {
                    *guard = None;
                    if !pipe_reachable {
                        let hint = self.last_stderr_hint();
                        let msg = match exit_status.code() {
                            Some(code) => format!("后台服务意外退出 (退出码 {code}){hint}"),
                            None => format!("后台服务意外终止{hint}"),
                        };
                        let mut err_g = self.last_error.lock().unwrap();
                        if err_g.is_none() {
                            *err_g = Some(msg);
                        }
                    }
                    None
                }
                Err(_) => {
                    *guard = None;
                    None
                }
            },
            None => None,
        };
        drop(guard);

        if pipe_reachable {
            *self.last_error.lock().unwrap() = None;
        }
        let active_pid = pid.or_else(|| {
            if pipe_reachable {
                find_running_daemon_pid()
            } else {
                None
            }
        });

        DaemonRuntimeState {
            managed_pid: pid,
            active_pid,
            listen_port: 24872,
            is_elevated: crate::system::is_elevated(),
            exe_path: self.exe_path.lock().unwrap().clone(),
            config_path: self.config_path.lock().unwrap().clone(),
            data_dir: self.data_dir.lock().unwrap().clone(),
            pipe_reachable,
            last_error: self.last_error.lock().unwrap().clone(),
        }
    }

    fn last_stderr_hint(&self) -> String {
        let logs = self.logs.lock().unwrap();
        logs.iter()
            .rev()
            .find(|l| l.level == "error" || l.level == "warn")
            .map(|l| format!("：{}", l.message))
            .unwrap_or_default()
    }

    /// 启动后台服务并等待 Named Pipe 就绪（最多 3.5 秒），若提前崩溃则捕获真实错误原因
    pub async fn start_and_verify(
        &self,
        exe_override: Option<String>,
        cfg_override: Option<String>,
    ) -> Result<u32> {
        #[cfg(windows)]
        if service_managed()? {
            anyhow::ensure!(exe_override.as_deref().is_none_or(str::is_empty) && cfg_override.as_deref().is_none_or(str::is_empty),
                "服务模式使用登录账户的默认配置");
            for _ in 0..40 {
                if crate::ipc::probe_daemon().await {
                    return find_running_daemon_pid().context("无法确认当前会话的 Worker");
                }
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            }
            let msg = "TunaKVM 服务未就绪，请检查服务状态、物理控制台会话及服务日志";
            *self.last_error.lock().unwrap() = Some(msg.into());
            bail!(msg);
        }
        let pid = self.start(exe_override, cfg_override)?;
        for _ in 0..24 {
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            if crate::ipc::probe_daemon().await {
                *self.last_error.lock().unwrap() = None;
                return Ok(pid);
            }
            let exited = {
                let mut guard = self.child.lock().unwrap();
                match guard.as_mut() {
                    Some(c) => match c.try_wait() {
                        Ok(Some(st)) => {
                            *guard = None;
                            Some(st.code())
                        }
                        _ => None,
                    },
                    None => Some(None),
                }
            };
            if let Some(code) = exited {
                let hint = self.last_stderr_hint();
                let msg = match code {
                    Some(c) => format!("后台服务启动后立即退出 (退出码 {c}){hint}"),
                    None => format!("后台服务启动失败{hint}"),
                };
                *self.last_error.lock().unwrap() = Some(msg.clone());
                self.push_log("error", msg.clone());
                bail!(msg);
            }
        }
        let msg = format!(
            "后台服务进程已拉起 (PID {pid})，但控制管道未在 3.5 秒内响应，请检查 24872 端口或安全软件拦截"
        );
        *self.last_error.lock().unwrap() = Some(msg.clone());
        self.push_log("error", msg.clone());
        bail!(msg);
    }

    pub fn start(&self, exe_override: Option<String>, cfg_override: Option<String>) -> Result<u32> {
        #[cfg(windows)]
        anyhow::ensure!(!service_managed()?, "由系统服务管理 Worker");
        if let Some(e) = exe_override.filter(|s| !s.trim().is_empty()) {
            *self.exe_path.lock().unwrap() = e;
        }
        if let Some(c) = cfg_override.filter(|s| !s.trim().is_empty()) {
            *self.config_path.lock().unwrap() = c;
        }
        let exe = self.exe_path.lock().unwrap().clone();
        let cfg = self.config_path.lock().unwrap().clone();

        let exe_p = PathBuf::from(&exe);
        if !exe_p.exists() {
            let msg = format!("未找到后台核心服务程序: {exe}");
            *self.last_error.lock().unwrap() = Some(msg.clone());
            bail!(msg);
        }

        // 确保配置文件已在可写用户目录初始化
        let cfg_p = PathBuf::from(&cfg);
        if !cfg_p.exists() {
            ensure_default_config(&cfg_p, exe_p.parent())?;
        }

        let mut guard = self.child.lock().unwrap();
        if let Some(existing) = guard.as_mut() {
            if existing.try_wait()?.is_none() {
                return Ok(existing.id());
            }
        }

        let mut cmd = Command::new(&exe_p);
        if !cfg.is_empty() {
            cmd.arg("--config").arg(&cfg);
        }
        // 工作目录指向安装目录，确保 Windows 正确加载同目录下的 opus.dll 与 tunakvm-helper.exe
        if let Some(dir) = exe_p.parent() {
            cmd.current_dir(dir);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd
            .spawn()
            .with_context(|| format!("启动后台服务失败: {exe}"))?;
        let pid = child.id();

        if let Some(stdout) = child.stdout.take() {
            spawn_log_reader(stdout, self.logs.clone(), "info");
        }
        if let Some(stderr) = child.stderr.take() {
            spawn_log_reader(stderr, self.logs.clone(), "warn");
        }

        *guard = Some(child);
        *self.last_error.lock().unwrap() = None;
        self.push_log(
            "info",
            format!("已静默启动 tunakvm-daemon (PID {pid})，配置: {cfg}"),
        );
        Ok(pid)
    }

    pub async fn stop(&self) -> Result<()> {
        use std::time::Duration;
        let rpc_timeout = if cfg!(target_os = "macos") {
            Duration::from_millis(600)
        } else {
            Duration::from_millis(45)
        };
        let wait_limit = if cfg!(target_os = "macos") {
            Duration::from_millis(1500)
        } else {
            Duration::from_millis(245)
        };
        let deadline = tokio::time::Instant::now() + wait_limit;
        let result = tokio::time::timeout(
            rpc_timeout,
            crate::ipc::call_rpc("daemon.shutdown", json!({})),
        )
        .await;
        // A disappearing pipe can race the final reply. Never kill by process name.
        loop {
            let unmanaged = {
                let mut slot = self.child.lock().unwrap();
                if let Some(child) = slot.as_mut() {
                    if child.try_wait()?.is_some() {
                        *slot = None;
                        return Ok(());
                    }
                    if tokio::time::Instant::now() >= deadline {
                        child.kill()?;
                        let _ = child.wait();
                        *slot = None;
                        return Ok(());
                    }
                    false
                } else {
                    true
                }
            };
            if unmanaged {
                if !crate::ipc::probe_daemon().await {
                    return Ok(());
                }
                if tokio::time::Instant::now() >= deadline {
                    if matches!(result, Ok(Ok(_))) {
                        return Ok(());
                    }
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(if cfg!(target_os = "macos") { 20 } else { 4 })).await;
        }
        if matches!(
            tokio::time::timeout(Duration::from_millis(100), crate::ipc::probe_daemon()).await,
            Ok(false)
        ) {
            return Ok(());
        }
        bail!("未托管的服务未确认退出")
    }
}

fn find_running_daemon_pid() -> Option<u32> {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        type Handle = *mut c_void;
        const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
        const INVALID_HANDLE_VALUE: Handle = (-1isize) as Handle;

        #[repr(C)]
        struct ProcessEntry32W {
            dw_size: u32,
            cnt_usage: u32,
            th32_process_id: u32,
            th32_default_heap_id: usize,
            th32_module_id: u32,
            cnt_threads: u32,
            th32_parent_process_id: u32,
            pc_pri_class_base: i32,
            dw_flags: u32,
            sz_exe_file: [u16; 260],
        }

        #[link(name = "kernel32")]
        extern "system" {
            fn ProcessIdToSessionId(pid:u32, session:*mut u32)->i32;
            fn CreateToolhelp32Snapshot(dw_flags: u32, th32_process_id: u32) -> Handle;
            fn Process32FirstW(h_snapshot: Handle, lppe: *mut ProcessEntry32W) -> i32;
            fn Process32NextW(h_snapshot: Handle, lppe: *mut ProcessEntry32W) -> i32;
            fn CloseHandle(h_object: Handle) -> i32;
        }

        unsafe {
            let mut own = 0;
            if ProcessIdToSessionId(std::process::id(), &mut own)==0 { return None; }
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap.is_null() || snap == INVALID_HANDLE_VALUE {
                return None;
            }
            let mut entry: ProcessEntry32W = std::mem::zeroed();
            entry.dw_size = std::mem::size_of::<ProcessEntry32W>() as u32;
            let mut found = None;
            if Process32FirstW(snap, &mut entry) != 0 {
                loop {
                    let end = entry
                        .sz_exe_file
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.sz_exe_file.len());
                    let name = String::from_utf16_lossy(&entry.sz_exe_file[..end]);
                    let mut session = 0;
                    if name.eq_ignore_ascii_case("tunakvm-daemon.exe")
                        && ProcessIdToSessionId(entry.th32_process_id, &mut session)!=0 && session==own {
                        found = Some(entry.th32_process_id);
                        break;
                    }
                    if Process32NextW(snap, &mut entry) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
            found
        }
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("pgrep")
            .args(["-x", "tunakvm-daemon"])
            .output()
            .ok()
            .and_then(|out| {
                if !out.status.success() {
                    return None;
                }
                String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .find_map(|line| line.trim().parse::<u32>().ok())
            })
    }
}

fn spawn_log_reader<R: std::io::Read + Send + 'static>(
    reader: R,
    logs: Arc<Mutex<VecDeque<LogEntry>>>,
    default_level: &'static str,
) {
    use std::io::{BufRead, BufReader};
    std::thread::spawn(move || {
        let buf = BufReader::new(reader);
        for line in buf.lines().map_while(Result::ok) {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let level = detect_log_level(trimmed).unwrap_or(default_level);
            push_log_to(&logs, level, trimmed.to_string());
        }
    });
}

fn detect_log_level(line: &str) -> Option<&'static str> {
    if line.contains("\"ERROR\"") || line.contains(" ERROR ") || line.contains("level\":\"ERROR") {
        Some("error")
    } else if line.contains("\"WARN\"")
        || line.contains(" WARN ")
        || line.contains("level\":\"WARN")
    {
        Some("warn")
    } else if line.contains("\"DEBUG\"") || line.contains(" DEBUG ") {
        Some("debug")
    } else if line.contains("\"INFO\"") || line.contains(" INFO ") {
        Some("info")
    } else {
        None
    }
}

fn push_log_to(logs: &Arc<Mutex<VecDeque<LogEntry>>>, level: &str, message: String) {
    let ts = unix_hms();
    let mut q = logs.lock().unwrap();
    if q.len() >= MAX_LOG_LINES {
        q.pop_front();
    }
    q.push_back(LogEntry {
        ts,
        level: level.to_string(),
        message,
    });
}

fn unix_hms() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let h = (secs / 3600) % 24;
    let m = (secs / 60) % 60;
    let s = secs % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

/// 获取用户可写数据目录：`%APPDATA%\TunaKVM`（适配 Program Files 只读安装目录）
pub fn user_data_dir() -> PathBuf {
    #[cfg(windows)]
    if let Ok(dir) = profile::data_dir() { return dir; }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        return PathBuf::from(appdata).join("TunaKVM");
    }
    if let Some(home) = std::env::var_os("HOME") {
        if cfg!(target_os = "macos") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("TunaKVM");
        }
        return PathBuf::from(home).join(".config").join("TunaKVM");
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("TunaKVMData")
}

fn discover_default_paths() -> (String, String, String) {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."));

    // 优先使用同安装目录下的 tunakvm-daemon（Windows 带 .exe 后缀，macOS/Linux 无后缀）
    #[cfg(windows)]
    let daemon_name = "tunakvm-daemon.exe";
    #[cfg(not(windows))]
    let daemon_name = "tunakvm-daemon";

    let exe_candidates = [
        exe_dir.join(daemon_name),
        exe_dir.join("resources").join(daemon_name),
        exe_dir.join("..").join("Resources").join(daemon_name),
        exe_dir.join("..").join(daemon_name),
        PathBuf::from(daemon_name),
    ];
    let exe = exe_candidates
        .iter()
        .find(|p| p.exists())
        .cloned()
        .unwrap_or_else(|| exe_dir.join(daemon_name));

    // 所有配置、常用电脑、密钥与证书统一存放在用户应用数据目录
    let data_dir = user_data_dir();
    let cfg = data_dir.join("config.toml");
    let _ = ensure_default_config(&cfg, Some(&exe_dir));

    (
        exe.to_string_lossy().into_owned(),
        cfg.to_string_lossy().into_owned(),
        data_dir.to_string_lossy().into_owned(),
    )
}

/// 首次启动以纯净零预设状态自动初始化用户数据目录下的 config.toml
pub fn ensure_default_config(path: &Path, exe_dir: Option<&Path>) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
        let _ = std::fs::create_dir_all(parent.join(".identity"));
        let _ = std::fs::create_dir_all(parent.join("peers"));
    }
    if path.try_exists()? {
        let existing = std::fs::read_to_string(path)?;
        let table: toml::Table = toml::from_str(&existing).context("配置损坏，已保留原文件")?;
        anyhow::ensure!(table.get("listen").and_then(|v| v.as_str()).is_some(),
            "配置缺少 listen，已保留原文件");
        return Ok(());
    }

    let ip = crate::system::detect_lan_ipv4().unwrap_or_else(|| "0.0.0.0".into());

    // 优先读取安装包释放到同目录的 default_node.toml 模板，并校验 TOML 合法性
    let template_raw = exe_dir
        .and_then(|d| {
            [
                d.join("default_node.toml"),
                d.join("resources").join("default_node.toml"),
                #[cfg(target_os = "macos")]
                d.join("../Resources/resources/default_node.toml"),
            ]
            .into_iter()
            .find(|p| p.exists())
        })
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|raw| raw.replace("0.0.0.0:24872", &format!("{ip}:24872")))
        .filter(|candidate| {
            toml::from_str::<toml::Table>(candidate)
                .ok()
                .and_then(|t| t.get("listen").and_then(|v| v.as_str()).map(|_| ()))
                .is_some()
        });

    let content = match template_raw {
        Some(valid) => valid,
        None => format!(
            r#"listen = "{ip}:24872"
identity_dir = ".identity"
mode = "coop"
edge = "right"
edge_dwell_ms = 150
edge_max_speed = 100
trusted_peers = []

[peer_edges]

[clipboard]
enabled = true
cache_fallback = false

[scenes.coop]
rollback = true
input = "local"
"#
        ),
    };

    create_private(path, content.as_bytes())?;
    Ok(())
}

fn create_private(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

fn save_text(path: impl AsRef<Path>, content: String) -> Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = path.as_ref();
    let tmp = path.with_extension(format!("{}.{}.tmp", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    create_private(&tmp, content.as_bytes())?;
    if let Err(error) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(tmp);
        return Err(error.into());
    }
    Ok(())
}

/// 读取配置文件摘要（对齐新版双模式字段：mode、edge、peer_edges、trusted_peers）
pub fn read_config_summary(path: &str) -> Result<Value> {
    let raw = std::fs::read_to_string(path).with_context(|| format!("读取配置文件失败: {path}"))?;
    let val: toml::Value = toml::from_str(&raw).context("配置文件 TOML 格式无效")?;
    Ok(json!({
        "path": path,
        "listen": val.get("listen").and_then(|v| v.as_str()).unwrap_or(""),
        "identity_dir": val.get("identity_dir").and_then(|v| v.as_str()).unwrap_or(".identity"),
        "mode": val.get("mode").and_then(|v| v.as_str()).unwrap_or("coop"),
        "edge": val.get("edge").and_then(|v| v.as_str()).unwrap_or("right"),
        "peer_edges": val.get("peer_edges").cloned().unwrap_or_else(|| toml::Value::Table(Default::default())),
        "edge_dwell_ms": val.get("edge_dwell_ms").and_then(|v| v.as_integer()).unwrap_or(150),
        "edge_max_speed": val.get("edge_max_speed").and_then(|v| v.as_integer()).unwrap_or(100),
        "trusted_peers": val.get("trusted_peers").cloned().unwrap_or(toml::Value::Array(vec![])),
        "clipboard": val.get("clipboard").cloned().unwrap_or_else(|| toml::Value::Table(Default::default())),
    }))
}

pub fn update_edge_config(path: &str, edge: &str, dwell_ms: u64, max_speed: i32) -> Result<()> {
    if !matches!(edge, "left" | "right" | "top" | "bottom") {
        bail!("edge 必须是 left、right、top 或 bottom");
    }
    if dwell_ms < 50 {
        bail!("edge_dwell_ms 必须 >= 50");
    }
    let raw = std::fs::read_to_string(path)?;
    let mut table: toml::Table = toml::from_str(&raw)?;
    table.insert("edge".into(), toml::Value::String(edge.into()));
    table.insert(
        "edge_dwell_ms".into(),
        toml::Value::Integer(dwell_ms as i64),
    );
    table.insert(
        "edge_max_speed".into(),
        toml::Value::Integer(max_speed as i64),
    );
    save_text(path, toml::to_string_pretty(&table)?)?;
    Ok(())
}

/// 持久化指定常用电脑的四向拼接方位至 config.toml 的 [peer_edges] 与 favorites.json
pub fn update_peer_edge_config(path: &str, peer_id: &str, edge: &str) -> Result<()> {
    if !matches!(edge, "left" | "right" | "top" | "bottom") {
        bail!("edge 必须是 left、right、top 或 bottom");
    }
    if Path::new(path).exists() {
        let raw = std::fs::read_to_string(path)?;
        let mut table: toml::Table = toml::from_str(&raw)?;
        table.insert("edge".into(), toml::Value::String(edge.into()));
        let peer_edges = table
            .entry("peer_edges")
            .or_insert_with(|| toml::Value::Table(toml::Table::new()))
            .as_table_mut()
            .context("peer_edges 必须是 TOML 表")?;
        peer_edges.insert(peer_id.to_string(), toml::Value::String(edge.to_string()));
        save_text(path, toml::to_string_pretty(&table)?)?;
    }

    let mut favs = load_favorites();
    for f in &mut favs {
        if f.id == peer_id {
            f.edge = edge.to_string();
        }
    }
    let _ = save_favorites(&favs);
    Ok(())
}

/// 将已互信的电脑证书写入 %APPDATA%\TunaKVM\peers\、config.toml（自动重连）与 favorites.json
pub fn enroll_trusted_peer(
    config_path: &str,
    peer_address: &str,
    fingerprint: &str,
    cert_bytes: &[u8],
    alias: Option<&str>,
) -> Result<String> {
    let cfg_p = PathBuf::from(config_path);
    let cfg_dir = cfg_p
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(user_data_dir);
    let peers_dir = cfg_dir.join("peers");
    std::fs::create_dir_all(&peers_dir)?;

    anyhow::ensure!(!cert_bytes.is_empty() && crate::pairing::cert_fingerprint(cert_bytes) == fingerprint,
        "设备证书与指纹不匹配");
    let cert_rel = format!("peers/{}.der", &fingerprint[..16]);
    let cert_abs = cfg_dir.join(&cert_rel);
    if cert_abs.try_exists()? {
        anyhow::ensure!(std::fs::read(&cert_abs)? == cert_bytes, "证书文件冲突，保留已有配对");
    } else {
        create_private(&cert_abs, cert_bytes)?;
    }

    if !cfg_p.exists() {
        ensure_default_config(&cfg_p, None)?;
    }

    let raw = std::fs::read_to_string(&cfg_p)?;
    let mut table: toml::Table = toml::from_str(&raw)?;
    let arr = table
        .entry("trusted_peers")
        .or_insert_with(|| toml::Value::Array(vec![]))
        .as_array_mut()
        .context("trusted_peers 必须是数组")?;

    // DHCP can reassign an address. Only the certificate identifies a pairing.
    arr.retain(|entry| entry.get("fingerprint").and_then(|v| v.as_str()) != Some(fingerprint));

    let mut peer_tbl = toml::Table::new();
    peer_tbl.insert("address".into(), toml::Value::String(peer_address.into()));
    peer_tbl.insert(
        "fingerprint".into(),
        toml::Value::String(fingerprint.into()),
    );
    peer_tbl.insert("certificate".into(), toml::Value::String(cert_rel));
    peer_tbl.insert("connect".into(), toml::Value::Boolean(true));
    arr.push(toml::Value::Table(peer_tbl));

    save_text(&cfg_p, toml::to_string_pretty(&table)?)?;

    // 同步写入常用电脑列表
    let mut favs = load_favorites();
    let display = alias
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            format!(
                "电脑 {}",
                peer_address.split(':').next().unwrap_or(peer_address)
            )
        });

    if let Some(existing) = favs.iter_mut().find(|f| f.id == fingerprint) {
        existing.address = peer_address.to_string();
        existing.alias = display;
    } else {
        favs.push(FavoritePeer {
            id: fingerprint.to_string(),
            address: peer_address.to_string(),
            alias: display,
            edge: "right".into(),
        });
    }
    save_favorites(&favs)?;

    Ok(cert_abs.to_string_lossy().into_owned())
}

/// 从常用电脑与 config.toml 中移除指定电脑
pub fn remove_trusted_peer(config_path: &str, peer_id: &str) -> Result<()> {
    let cfg_p = PathBuf::from(config_path);
    if cfg_p.exists() {
        let raw = std::fs::read_to_string(&cfg_p)?;
        let mut table: toml::Table = toml::from_str(&raw)?;
        if let Some(arr) = table
            .get_mut("trusted_peers")
            .and_then(|v| v.as_array_mut())
        {
            arr.retain(|entry| {
                entry
                    .get("fingerprint")
                    .and_then(|v| v.as_str())
                    .is_none_or(|fp| fp != peer_id)
            });
        }
        if let Some(pe) = table.get_mut("peer_edges").and_then(|v| v.as_table_mut()) {
            pe.remove(peer_id);
        }
        save_text(&cfg_p, toml::to_string_pretty(&table)?)?;
    }

    let mut favs = load_favorites();
    favs.retain(|f| f.id != peer_id);
    save_favorites(&favs)?;
    Ok(())
}

fn favorites_path() -> PathBuf {
    user_data_dir().join("favorites.json")
}

pub fn load_favorites() -> Vec<FavoritePeer> {
    let p = favorites_path();
    let Ok(raw) = std::fs::read_to_string(p) else {
        return vec![];
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn save_favorites(list: &[FavoritePeer]) -> Result<()> {
    let p = favorites_path();
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent)?;
    }
    save_text(p, serde_json::to_string_pretty(list)?)?;
    Ok(())
}

fn ui_prefs_path() -> PathBuf {
    user_data_dir().join("ui_prefs.json")
}

pub fn load_ui_prefs() -> Value {
    let p = ui_prefs_path();
    let Ok(raw) = std::fs::read_to_string(p) else {
        return json!({});
    };
    serde_json::from_str(&raw).unwrap_or_else(|_| json!({}))
}

pub fn save_ui_prefs(prefs: &Value) -> Result<()> {
    let p = ui_prefs_path();
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent)?;
    }
    save_text(p, serde_json::to_string_pretty(prefs)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damaged_config_is_not_reinitialized() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("tuna-config-{}", std::process::id()));
        std::fs::create_dir(&dir)?;
        let path = dir.join("config.toml");
        create_private(&path, b"[unfinished")?;
        assert!(ensure_default_config(&path, None).is_err());
        assert_eq!(std::fs::read(&path)?, b"[unfinished");
        save_text(&path, "listen = '127.0.0.1:24872'".into())?;
        ensure_default_config(&path, None)?;
        assert_eq!(std::fs::read_to_string(&path)?, "listen = '127.0.0.1:24872'");
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }
}


#[cfg(windows)]
#[path = "../../../../crates/tunakvm-platform/src/windows/profile.rs"]
mod profile;
