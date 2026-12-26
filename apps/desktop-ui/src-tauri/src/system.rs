//! Windows system integration helpers:
//! - Default elevation detection (`TokenElevation`)
//! - User-session autostart via Windows Task Scheduler
//! - Explicit firewall provisioning for the bundled daemon (Private and Domain)
//! - SPAKE2 pairing bridge via co-located `tunakvm-cli.exe`

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(windows)]
const LEGACY_RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(windows)]
const LEGACY_RUN_VALUE: &str = "TunaKVMDesktopUI";
#[cfg(windows)]
const AUTOSTART_TASK_NAME: &str = "TunaKVM_Autostart";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutostartStatus {
    pub supported: bool,
    pub enabled: bool,
    pub minimized: bool,
    pub command: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FirewallStatus {
    pub supported: bool,
    pub allowed: bool,
    pub rule_name: Option<String>,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalHostInfo {
    pub computer_name: String,
    pub local_ip: String,
    pub is_elevated: bool,
}

pub fn is_elevated() -> bool {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        type Handle = *mut c_void;
        const TOKEN_QUERY: u32 = 0x0008;
        const TOKEN_ELEVATION: u32 = 20;

        #[repr(C)]
        struct TokenElevation {
            token_is_elevated: u32,
        }

        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> Handle;
            fn CloseHandle(h_object: Handle) -> i32;
        }
        #[link(name = "advapi32")]
        extern "system" {
            fn OpenProcessToken(
                process_handle: Handle,
                desired_access: u32,
                token_handle: *mut Handle,
            ) -> i32;
            fn GetTokenInformation(
                token_handle: Handle,
                token_information_class: u32,
                token_information: *mut c_void,
                token_information_length: u32,
                return_length: *mut u32,
            ) -> i32;
        }

        unsafe {
            let mut token: Handle = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return false;
            }
            let mut elevation = TokenElevation {
                token_is_elevated: 0,
            };
            let mut ret_len: u32 = 0;
            let ok = GetTokenInformation(
                token,
                TOKEN_ELEVATION,
                &mut elevation as *mut _ as *mut c_void,
                std::mem::size_of::<TokenElevation>() as u32,
                &mut ret_len,
            );
            CloseHandle(token);
            ok != 0 && elevation.token_is_elevated != 0
        }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub fn get_local_host_info() -> LocalHostInfo {
    #[cfg(target_os = "macos")]
    let computer_name = Command::new("/usr/sbin/scutil").args(["--get", "ComputerName"])
        .output().ok().filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .filter(|s| !s.is_empty()).unwrap_or_else(|| "本机 Mac".into());
    #[cfg(not(target_os = "macos"))]
    let computer_name = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "本机".into());
    let local_ip = detect_lan_ipv4().unwrap_or_else(|| "127.0.0.1".into());
    LocalHostInfo {
        computer_name,
        local_ip,
        is_elevated: is_elevated(),
    }
}

pub fn detect_lan_ipv4() -> Option<String> {
    use std::net::UdpSocket;
    for target in ["192.168.1.1:80", "10.0.0.1:80", "1.1.1.1:80", "8.8.8.8:80"] {
        if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
            if sock.connect(target).is_ok() {
                if let Ok(addr) = sock.local_addr() {
                    let ip = addr.ip();
                    if ip.is_ipv4() && !ip.is_loopback() {
                        return Some(ip.to_string());
                    }
                }
            }
        }
    }
    None
}

pub fn open_macos_privacy_settings(pane: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        let anchor = match pane {
            "screen_recording" => "Privacy_ScreenCapture",
            "accessibility" => "Privacy_Accessibility",
            "input_monitoring" => "Privacy_ListenEvent",
            "microphone" => "Privacy_Microphone",
            _ => bail!("未知权限类别"),
        };
        let url = format!("x-apple.systempreferences:com.apple.preference.security?{anchor}");
        // Request only the pane explicitly opened by the user.
        let helper = std::env::current_exe()?.with_file_name("../Resources/tunakvm-macos-bridge");
        if pane == "microphone" && helper.is_file() {
            let mut child = Command::new(helper).args(["--request-pane", pane]).spawn()?;
            std::thread::spawn(move || {
                if let Ok(status) = child.wait() {
                    // Exit code 10 means previously denied/restricted; open Settings so the user can re-enable it.
                    if status.code() == Some(10) {
                        let _ = Command::new("open").arg(url).status();
                    }
                }
            });
            return Ok(());
        }
        if helper.is_file() {
            let mut child = Command::new(helper).args(["--request-pane", pane]).spawn()?;
            std::thread::spawn(move || { let _ = child.wait(); });
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        let status = Command::new("open")
            .arg(url)
            .status()
            .context("无法打开 macOS 系统隐私设置")?;
        anyhow::ensure!(status.success(), "macOS 未能打开隐私设置");
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = pane;
        bail!("仅 macOS 支持跳转系统 TCC 隐私设置")
    }
}

pub fn reset_macos_privacy_permissions() -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        let out = Command::new("/usr/bin/tccutil")
            .args(["reset", "All", "io.tunakvm.desktop"])
            .output()
            .context("无法调用 macOS tccutil 重置权限记录")?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            bail!("重置 macOS 权限记录失败: {}", err.trim());
        }
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        bail!("仅 macOS 支持重置系统 TCC 权限记录")
    }
}

#[cfg(target_os = "macos")]
pub fn current_macos_app_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let contents = exe.parent()?.parent()?;
    let bundle = contents.parent()?;
    (bundle.extension().and_then(|s| s.to_str()) == Some("app")).then(|| bundle.to_path_buf())
}

pub fn get_macos_signing_status() -> Option<serde_json::Value> {
    #[cfg(target_os = "macos")]
    {
        let bundle = current_macos_app_bundle()?;
        let out = Command::new("/usr/bin/codesign")
            .args(["-dv", "--verbose=2"])
            .arg(&bundle)
            .output()
            .ok()?;
        let info = String::from_utf8_lossy(&out.stderr);
        let adhoc = info.lines().any(|l| l.trim() == "Signature=adhoc");
        let authority = info
            .lines()
            .find_map(|l| l.trim().strip_prefix("Authority="))
            .unwrap_or("")
            .to_string();
        let stable = out.status.success() && !adhoc && !authority.is_empty();
        let helper_ready = bundle
            .join("Contents/Resources/setup_macos_local_signing.sh")
            .is_file();
        Some(serde_json::json!({
            "stable": stable,
            "adhoc": adhoc,
            "authority": authority,
            "helper_ready": helper_ready,
            "bundle_path": bundle.to_string_lossy(),
        }))
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

#[cfg(target_os = "macos")]
fn sh_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r#"'\''"#))
}

#[cfg(target_os = "macos")]
fn applescript_quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Invokes the bundled macOS privileged setup script via macOS's native Administrator / Touch ID dialog.
/// Returns the app bundle path on success so the caller can stop the daemon and relaunch the newly signed app.
pub fn run_macos_local_signing_setup() -> Result<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        use std::io::Write;
        let bundle = current_macos_app_bundle()
            .context("当前未从 TunaKVM.app 应用程序包启动，请先将应用拖入「应用程序」目录后再运行")?;
        let script = bundle.join("Contents/Resources/setup_macos_local_signing.sh");
        anyhow::ensure!(script.is_file(), "安装包内缺少签名配置脚本，请更新到最新版本");

        let user = std::env::var("USER").context("无法获取当前 macOS 用户名")?;
        let shell_cmd = format!(
            "/bin/bash {} {} {}",
            sh_single_quote(&script.to_string_lossy()),
            sh_single_quote(&bundle.to_string_lossy()),
            sh_single_quote(&user),
        );
        let prompt = "TunaKVM 需要管理员权限安装本地永久签名证书并重签应用，完成后升级不再丢失系统权限。";
        let applescript = format!(
            "do shell script {} with administrator privileges with prompt {}",
            applescript_quote(&shell_cmd),
            applescript_quote(prompt),
        );

        let mut child = Command::new("/usr/bin/osascript")
            .arg("-")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("无法拉起 macOS 管理员授权窗口")?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(applescript.as_bytes())?;
        }
        let out = child.wait_with_output()?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            if err.contains("-128") || err.contains("User canceled") {
                bail!("已取消管理员授权");
            }
            bail!("配置永久签名与后台服务失败: {}", err.trim());
        }
        Ok(bundle)
    }
    #[cfg(not(target_os = "macos"))]
    {
        bail!("仅 macOS 支持本地永久签名与后台服务一键配置")
    }
}

#[cfg(target_os = "macos")]
mod login {
    use super::*;
    const LABEL: &str = "io.tunakvm.desktop.login";

    fn path() -> Result<PathBuf> {
        Ok(PathBuf::from(std::env::var_os("HOME").context("缺少用户目录")?)
            .join("Library/LaunchAgents").join(format!("{LABEL}.plist")))
    }

    fn plist(minimized: bool) -> Result<String> {
        let exe = std::env::current_exe()?;
        let exe = exe.to_str().context("应用路径不是 UTF-8")?
            .replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let arg = if minimized { "<string>--minimized</string>" } else { "" };
        Ok(format!(r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>{LABEL}</string>
<key>AssociatedBundleIdentifiers</key><array><string>io.tunakvm.desktop</string></array>
<key>ProgramArguments</key><array><string>{exe}</string>{arg}</array>
<key>LimitLoadToSessionType</key><string>Aqua</string>
<key>RunAtLoad</key><true/>
<key>KeepAlive</key><dict><key>Crashed</key><true/></dict>
</dict></plist>"#))
    }

    fn gui_domain() -> Option<String> {
        let out = Command::new("/usr/bin/id").arg("-u").output().ok()?;
        let uid = String::from_utf8_lossy(&out.stdout).trim().to_string();
        (!uid.is_empty()).then(|| format!("gui/{uid}"))
    }

    pub fn status() -> AutostartStatus {
        let file = match path() {
            Ok(p) => p,
            Err(_) => {
                return AutostartStatus {
                    supported: true,
                    enabled: false,
                    minimized: true,
                    command: Some("登录后自动启动 TunaKVM（macOS LaunchAgent）".into()),
                }
            }
        };
        let data = std::fs::read_to_string(&file).ok();
        let minimized = data.as_ref().is_none_or(|s| s.contains("--minimized"));
        let enabled = match (&data, plist(minimized).ok()) {
            (Some(actual), Some(expected)) => {
                actual.trim() == expected.trim()
                    || (actual.contains(LABEL)
                        && std::env::current_exe()
                            .ok()
                            .and_then(|p| p.to_str().map(str::to_owned))
                            .is_some_and(|exe| actual.contains(&exe)))
            }
            _ => false,
        };
        AutostartStatus {
            supported: true,
            enabled,
            minimized,
            command: Some(if enabled {
                "LaunchAgent 后台登录自启 · 当前 Mac 用户"
            } else {
                "登录后自动启动 TunaKVM（macOS LaunchAgent）"
            }.into()),
        }
    }

    pub fn set(enabled: bool, minimized: bool) -> Result<AutostartStatus> {
        let file = path()?;
        if enabled {
            std::fs::create_dir_all(file.parent().unwrap())?;
            let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
            let mut writer = std::fs::File::create_new(&tmp)?;
            let result = (|| -> Result<()> {
                use std::io::Write;
                writer.write_all(plist(minimized)?.as_bytes())?;
                writer.sync_all()?;
                anyhow::ensure!(Command::new("/usr/bin/plutil").arg("-lint").arg(&tmp)
                    .status()?.success(), "登录项配置格式错误");
                std::fs::rename(&tmp, &file)?;
                Ok(())
            })();
            if result.is_err() { let _ = std::fs::remove_file(tmp); }
            result?;
            if let Some(domain) = gui_domain() {
                let target = format!("{domain}/{LABEL}");
                // Only bootstrap if not already loaded; avoid killing self via bootout if started by LaunchAgent.
                let loaded = Command::new("/bin/launchctl").args(["print", &target])
                    .stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
                if !loaded {
                    let _ = Command::new("/bin/launchctl").args(["bootstrap", &domain, &file.to_string_lossy()]).status();
                }
            }
        } else {
            // Remove plist BEFORE unloading so bootout cannot terminate a LaunchAgent-started process prior to deletion.
            if file.try_exists()? {
                std::fs::remove_file(&file)?;
            }
            if let Some(domain) = gui_domain() {
                let target = format!("{domain}/{LABEL}");
                let _ = Command::new("/bin/launchctl").args(["disable", &target]).status();
            }
        }
        let current = status();
        anyhow::ensure!(current.enabled == enabled, "登录项写入未生效");
        Ok(current)
    }
}

pub fn get_autostart_status() -> AutostartStatus {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let out = Command::new("schtasks")
            .args(["/Query", "/TN", AUTOSTART_TASK_NAME, "/XML"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output();
        if let Ok(o) = out {
            if o.status.success() {
                let xml = if o.stdout.starts_with(&[0xff, 0xfe]) || o.stdout.get(1) == Some(&0) {
                    let units: Vec<_> = o.stdout.chunks_exact(2)
                        .map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
                    String::from_utf16_lossy(&units)
                } else {
                    String::from_utf8_lossy(&o.stdout).into_owned()
                };
                let level = if xml.contains("HighestAvailable") { "管理员登录任务" } else { "登录任务" };
                let minimized = xml.contains("--minimized");
                return AutostartStatus {
                    supported: true,
                    enabled: !xml.contains("<Enabled>false</Enabled>"),
                    minimized,
                    command: Some(format!("{level} {AUTOSTART_TASK_NAME}")),
                };
            }
        }
        AutostartStatus {
            supported: true,
            enabled: false,
            minimized: true,
            command: None,
        }
    }
    #[cfg(target_os = "macos")]
    { login::status() }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        AutostartStatus {
            supported: false,
            enabled: false,
            minimized: true,
            command: None,
        }
    }
}

/// 登录任务权限须与应用清单一致。
pub fn set_autostart(enabled: bool, minimized: bool) -> Result<AutostartStatus> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let admin = cfg!(feature = "admin-preview");
        if admin && std::env::current_exe()?.parent() != Some(
            std::path::PathBuf::from(std::env::var_os("ProgramFiles").context("ProgramFiles unavailable")?)
                .join("TunaKVM").as_path()
        ) {
            bail!("管理员预览版保留正式版登录任务。请通过预览版快捷方式启动并确认 Windows 权限提示。");
        }
        let level = if admin { "Highest" } else { "Limited" };
        if enabled {
            let exe = std::env::current_exe().context("cannot determine current executable")?;
            let exe_esc = exe.to_string_lossy().replace('\'', "''");
            let work_dir = exe
                .parent()
                .map(|p| p.to_string_lossy().replace('\'', "''"))
                .unwrap_or_default();
            let arg_clause = if minimized {
                " -Argument '--minimized'"
            } else {
                ""
            };
            let ps = format!(
                "$ErrorActionPreference = 'Stop'; $sid = [System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value; \
                 $act = New-ScheduledTaskAction -Execute '{exe_esc}'{arg_clause} -WorkingDirectory '{work_dir}'; \
                 $trg = New-ScheduledTaskTrigger -AtLogOn -User $sid; \
                 $pri = New-ScheduledTaskPrincipal -UserId $sid -LogonType Interactive -RunLevel {level}; \
                 $set = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero); \
                 Register-ScheduledTask -TaskName '{AUTOSTART_TASK_NAME}' -Action $act -Trigger $trg -Principal $pri -Settings $set -Force | Out-Null"
            );
            let output = Command::new("powershell")
                .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
                .creation_flags(CREATE_NO_WINDOW)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output()
                .context("failed to register user autostart task")?;
            if !output.status.success() {
                let err = String::from_utf8_lossy(&output.stderr);
                bail!(
                    "创建登录自启计划任务失败 (exit {:?}): {}",
                    output.status.code(),
                    err.trim()
                );
            }
        } else {
            let _ = Command::new("schtasks")
                .args(["/Delete", "/TN", AUTOSTART_TASK_NAME, "/F"])
                .creation_flags(CREATE_NO_WINDOW)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        let current = get_autostart_status();
        anyhow::ensure!(current.enabled == enabled, "无法确认自启计划任务状态");
        // 清理旧版 HKCU Run 项，防止重复拉起
        let _ = Command::new("reg")
            .args(["delete", LEGACY_RUN_KEY, "/v", LEGACY_RUN_VALUE, "/f"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();

        Ok(current)
    }
    #[cfg(target_os = "macos")]
    { login::set(enabled, minimized) }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (enabled, minimized);
        Ok(get_autostart_status())
    }
}

#[cfg(windows)]
fn strip_win_extended_prefix(p: &str) -> String {
    p.strip_prefix(r"\\?\").unwrap_or(p).to_string()
}

pub fn check_firewall_status(daemon_exe: &str) -> FirewallStatus {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let clean = strip_win_extended_prefix(daemon_exe);
        let normalized = clean.replace('\'', "''");
        let ps = format!(
            "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; \
             $target = '{normalized}'; \
             try {{ $target = [System.IO.Path]::GetFullPath([Environment]::ExpandEnvironmentVariables($target)) }} catch {{}}; \
             $cli = Join-Path (Split-Path $target) 'tunakvm-cli.exe'; \
             $ports = @(); \
             foreach ($app in @($target,$cli)) {{ \
               Get-NetFirewallApplicationFilter -Program $app -ErrorAction SilentlyContinue | Get-NetFirewallRule | ForEach-Object {{ \
                 if ($_.Direction -eq 'Inbound' -and $_.Action -eq 'Allow' -and $_.Enabled -eq 'True' -and $_.Profile -match 'Private' -and $_.Profile -match 'Domain') {{ \
                   $f = $_ | Get-NetFirewallPortFilter; \
                   foreach ($port in $f.LocalPort) {{ if (($app -eq $cli) -eq ($port -eq 24873)) {{ $ports += (''+$f.Protocol+$port) }} }} \
                 }} \
               }} \
             }}; \
             if (!(@('UDP24872','UDP24873','UDP24874','TCP24873') | Where-Object {{ $_ -notin $ports }})) {{ 'TunaKVM (Private / Domain)' }}"
        );
        let out = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output();
        match out {
            Ok(o) if o.status.success() => {
                let name = String::from_utf8_lossy(&o.stdout).trim().to_string();
                if !name.is_empty() {
                    FirewallStatus {
                        supported: true,
                        allowed: true,
                        rule_name: Some(name.clone()),
                        detail: format!("已自动放行当前安装路径入站与出站通信 ({name})"),
                    }
                } else {
                    FirewallStatus {
                        supported: true,
                        allowed: false,
                        rule_name: None,
                        detail: "当前安装路径尚未配置防火墙放行规则".into(),
                    }
                }
            }
            Ok(o) => FirewallStatus {
                supported: true,
                allowed: false,
                rule_name: None,
                detail: String::from_utf8_lossy(&o.stderr).trim().to_string(),
            },
            Err(e) => FirewallStatus {
                supported: true,
                allowed: false,
                rule_name: None,
                detail: format!("查询 Windows 防火墙失败: {e}"),
            },
        }
    }
    #[cfg(not(windows))]
    {
        let _ = daemon_exe;
        FirewallStatus {
            supported: false,
            allowed: false,
            rule_name: None,
            detail: "Windows Defender Firewall check is only available on Windows".into(),
        }
    }
}

pub fn allow_firewall_rule(daemon_exe: &str) -> Result<FirewallStatus> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let path = std::env::current_exe()?.with_file_name("tunakvm-daemon.exe");
        if !path.is_file() || path.canonicalize()? != Path::new(daemon_exe).canonicalize()? {
            bail!("只允许为当前安装目录的后台服务授权");
        }
        let target = strip_win_extended_prefix(&path.to_string_lossy()).replace('\'', "''");
        let ps = format!(r#"
$script = {{
    $ErrorActionPreference = 'Stop'
    $path = '{target}'
    foreach ($spec in 'UDP24872','UDP24873','UDP24874','TCP24873') {{
        $program = if ($spec.EndsWith("24873")) {{ Join-Path (Split-Path $path) 'tunakvm-cli.exe' }} else {{ $path }}
        $name = "TunaKVM local $spec"
        $rules = Get-NetFirewallRule -DisplayName $name -ErrorAction SilentlyContinue
        if ($rules) {{
            $rules | Set-NetFirewallRule -Program $program -Profile Private,Domain -Enabled True -Direction Inbound -Action Allow -Protocol $spec.Substring(0,3) -LocalPort $spec.Substring(3)
        }} else {{
            New-NetFirewallRule -DisplayName $name -Program $program -Profile Private,Domain -Direction Inbound -Action Allow -Protocol $spec.Substring(0,3) -LocalPort $spec.Substring(3)
        }}
    }}
}}
$encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($script.ToString()))
$p = Start-Process -FilePath "$PSHOME\powershell.exe" -Verb RunAs -ArgumentList "-NoProfile -EncodedCommand $encoded" -Wait -PassThru -ErrorAction Stop
exit $p.ExitCode
"#);
        let status = Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", &ps])
            .creation_flags(CREATE_NO_WINDOW).status()?;
        if !status.success() { bail!("未完成防火墙授权 ({status})"); }
        Ok(check_firewall_status(daemon_exe))
    }
    #[cfg(not(windows))]
    {
        let _ = daemon_exe;
        bail!("Windows Firewall rule helper is only supported on Windows")
    }
}

fn locate_cli(daemon_exe: &str) -> PathBuf {
    let base = Path::new(daemon_exe)
        .parent()
        .unwrap_or_else(|| Path::new("."));
    #[cfg(windows)]
    let name = "tunakvm-cli.exe";
    #[cfg(not(windows))]
    let name = "tunakvm-cli";
    base.join(name)
}

pub const CURRENT_APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const GITHUB_LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/RiSASic/TunaKVM/releases/latest";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub tag_name: String,
    pub has_update: bool,
    pub release_name: String,
    pub notes: String,
    pub release_url: String,
    pub download_url: String,
    pub published_at: String,
}

fn parse_semver(v: &str) -> (u64, u64, u64) {
    let clean = v.trim().trim_start_matches(['v', 'V']);
    let core = clean.split('-').next().unwrap_or(clean);
    let mut parts = core.split('.').map(|s| s.parse::<u64>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

fn pick_platform_asset_url(assets: &[serde_json::Value], fallback: &str) -> String {
    let preferred_suffixes: &[&str] = if cfg!(target_os = "windows") {
        &[".exe", ".msi"]
    } else if cfg!(target_os = "macos") {
        &[".dmg", "macOS-AppleSilicon.tar.gz"]
    } else {
        &[".deb", "Linux-x86_64.tar.gz"]
    };
    for suffix in preferred_suffixes {
        for asset in assets {
            let name = asset["name"].as_str().unwrap_or_default();
            let url = asset["browser_download_url"].as_str().unwrap_or_default();
            if name.ends_with(suffix) && !url.is_empty() {
                return url.to_string();
            }
        }
    }
    fallback.to_string()
}

/// Checks GitHub Releases API for the latest TunaKVM release using OS-native HTTPS tooling.
pub fn check_github_update() -> Result<UpdateInfo> {
    #[cfg(windows)]
    let output = {
        use std::os::windows::process::CommandExt;
        let ps = format!(
            "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; \
             $OutputEncoding = [System.Text.Encoding]::UTF8; \
             [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12; \
             $wc = New-Object System.Net.WebClient; \
             $wc.Headers.Add('User-Agent', 'TunaKVM-Updater/{CURRENT_APP_VERSION}'); \
             $wc.Headers.Add('Accept', 'application/vnd.github+json'); \
             $bytes = $wc.DownloadData('{GITHUB_LATEST_RELEASE_API}'); \
             [Console]::OpenStandardOutput().Write($bytes, 0, $bytes.Length)"
        );
        Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .context("failed to query GitHub releases via PowerShell")?
    };

    #[cfg(not(windows))]
    let output = Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "10",
            "-H",
            &format!("User-Agent: TunaKVM-Updater/{CURRENT_APP_VERSION}"),
            "-H",
            "Accept: application/vnd.github+json",
            GITHUB_LATEST_RELEASE_API,
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .context("failed to query GitHub releases via curl")?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        bail!("GitHub 更新检查失败: {}", err.trim());
    }

    let body: serde_json::Value =
        serde_json::from_slice(&output.stdout).context("invalid GitHub release JSON")?;
    let tag_name = body["tag_name"].as_str().unwrap_or_default().to_string();
    let latest_version = tag_name.trim_start_matches(['v', 'V']).to_string();
    let release_url = body["html_url"]
        .as_str()
        .unwrap_or("https://github.com/RiSASic/TunaKVM/releases")
        .to_string();
    let assets = body["assets"].as_array().cloned().unwrap_or_default();
    let download_url = pick_platform_asset_url(&assets, &release_url);
    let release_name = body["name"].as_str().unwrap_or(&tag_name).to_string();
    let notes = body["body"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .take(600)
        .collect::<String>();
    let published_at = body["published_at"].as_str().unwrap_or_default().to_string();
    let has_update = !latest_version.is_empty()
        && parse_semver(&latest_version) > parse_semver(CURRENT_APP_VERSION);

    Ok(UpdateInfo {
        current_version: CURRENT_APP_VERSION.to_string(),
        latest_version,
        tag_name,
        has_update,
        release_name,
        notes,
        release_url,
        download_url,
        published_at,
    })
}

pub fn open_external_url(url: &str) -> Result<()> {
    if !url.starts_with("https://github.com/")
        || !url.bytes().all(|b| b.is_ascii_alphanumeric() || b":/._-+".contains(&b))
    {
        bail!("只允许打开 GitHub 官方发布链接");
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        Command::new("cmd")
            .args(["/C", "start", "", url])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .context("无法打开浏览器")?;
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(url)
            .spawn()
            .context("无法打开浏览器")?;
    }
    #[cfg(target_os = "linux")]
    {
        Command::new("xdg-open")
            .arg(url)
            .spawn()
            .context("无法打开浏览器")?;
    }
    Ok(())
}
