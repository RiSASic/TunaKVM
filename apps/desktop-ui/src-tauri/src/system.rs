//! Windows system integration helpers:
//! - Default elevation detection (`TokenElevation`)
//! - Elevated silent autostart via Windows Task Scheduler (`schtasks /RL HIGHEST /SC ONLOGON`)
//! - Silent Windows Defender Firewall rule auto-provisioning for current install paths (Inbound + Outbound, Private + Public)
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
pub struct PairingResult {
    pub code: Option<String>,
    pub fingerprint: Option<String>,
    pub certificate: Option<String>,
    pub output: String,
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
            _ => "Privacy",
        };
        let url = format!("x-apple.systempreferences:com.apple.preference.security?{anchor}");
        Command::new("open")
            .arg(url)
            .status()
            .context("无法打开 macOS 系统隐私设置")?;
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = pane;
        bail!("仅 macOS 支持跳转系统 TCC 隐私设置")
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
                let xml = String::from_utf8_lossy(&o.stdout);
                let minimized = xml.contains("--minimized");
                return AutostartStatus {
                    supported: true,
                    enabled: true,
                    minimized,
                    command: Some(format!("计划任务 {AUTOSTART_TASK_NAME} (最高权限登录自启)")),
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
    #[cfg(not(windows))]
    {
        AutostartStatus {
            supported: false,
            enabled: false,
            minimized: true,
            command: None,
        }
    }
}

/// 通过 Windows 计划任务（`/RL HIGHEST` 登录触发）设置无 UAC 弹窗、无黑框管理员开机自启
pub fn set_autostart(enabled: bool, minimized: bool) -> Result<AutostartStatus> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // 清理旧版 HKCU Run 项，防止重复拉起
        let _ = Command::new("reg")
            .args(["delete", LEGACY_RUN_KEY, "/v", LEGACY_RUN_VALUE, "/f"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();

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
                "$sid = [System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value; \
                 $act = New-ScheduledTaskAction -Execute '{exe_esc}'{arg_clause} -WorkingDirectory '{work_dir}'; \
                 $trg = New-ScheduledTaskTrigger -AtLogOn -User $sid; \
                 $pri = New-ScheduledTaskPrincipal -UserId $sid -LogonType Interactive -RunLevel Highest; \
                 $set = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero); \
                 Register-ScheduledTask -TaskName '{AUTOSTART_TASK_NAME}' -Action $act -Trigger $trg -Principal $pri -Settings $set -Force | Out-Null"
            );
            let output = Command::new("powershell")
                .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
                .creation_flags(CREATE_NO_WINDOW)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output()
                .context("failed to register elevated autostart task")?;
            if !output.status.success() {
                let err = String::from_utf8_lossy(&output.stderr);
                bail!(
                    "创建管理员开机自启计划任务失败 (exit {:?}): {}",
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
        Ok(get_autostart_status())
    }
    #[cfg(not(windows))]
    {
        let _ = (enabled, minimized);
        Ok(get_autostart_status())
    }
}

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
             $matched = @(); \
             $hasUdp24872 = $false; $hasTcp24873 = $false; $hasUdp24874 = $false; \
             $rules = Get-NetFirewallRule -DisplayName 'TunaKVM*' -Action Allow -Enabled True -ErrorAction SilentlyContinue; \
             if ($rules) {{ \
               foreach ($r in $rules) {{ \
                 if ($r.DisplayName -eq 'TunaKVM QUIC UDP 24872') {{ $hasUdp24872 = $true }} \
                 if ($r.DisplayName -eq 'TunaKVM Pairing TCP 24873') {{ $hasTcp24873 = $true }} \
                 if ($r.DisplayName -eq 'TunaKVM Discovery UDP 24874') {{ $hasUdp24874 = $true }} \
                 $af = $r | Get-NetFirewallApplicationFilter -ErrorAction SilentlyContinue; \
                 if ($af -and $af.Program -and $af.Program -ne 'Any') {{ \
                   $p = $af.Program; \
                   try {{ $p = [System.IO.Path]::GetFullPath([Environment]::ExpandEnvironmentVariables($p)) }} catch {{}}; \
                   if ($p.Equals($target, [System.StringComparison]::OrdinalIgnoreCase)) {{ $matched += $r.DisplayName }} \
                 }} \
               }} \
             }}; \
             if ($matched.Count -gt 0) {{ $matched[0] }} elseif ($hasUdp24872 -and $hasTcp24873 -and $hasUdp24874) {{ 'TunaKVM Port Rules (24872-24874)' }} else {{ '' }}"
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

/// 启动时静默为当前安装路径下的 `tunakvm-daemon.exe` 与 `TunaKVM.exe` 写入入站/出站全放行规则（覆盖专用与公用网络）。
/// 因程序默认以管理员权限运行，全程无 UAC 弹窗、无黑框。
pub fn ensure_firewall_rules_silent(daemon_exe: &str, ui_exe: &str) -> Result<FirewallStatus> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let d_clean = strip_win_extended_prefix(daemon_exe);
        let u_clean = strip_win_extended_prefix(ui_exe);
        let d_esc = d_clean.replace('\'', "''");
        let u_esc = u_clean.replace('\'', "''");

        // 若规则已完全匹配当前路径且包含 24873 UDP 规则则跳过重建
        let ps = format!(
            "$ErrorActionPreference = 'SilentlyContinue'; \
             [Console]::OutputEncoding = [System.Text.Encoding]::UTF8; \
             $dPath = '{d_esc}'; \
             $uPath = '{u_esc}'; \
             try {{ if ($dPath) {{ $dPath = [System.IO.Path]::GetFullPath($dPath) }} }} catch {{}}; \
             try {{ if ($uPath) {{ $uPath = [System.IO.Path]::GetFullPath($uPath) }} }} catch {{}}; \
             $hasDaemonIn = $false; $hasUiIn = $false; $hasPairUdp = $false; \
             $existing = Get-NetFirewallRule -DisplayName 'TunaKVM*' -ErrorAction SilentlyContinue; \
             foreach ($r in $existing) {{ \
               if ($r.DisplayName -eq 'TunaKVM Pairing UDP 24873' -and $r.Enabled -eq 'True') {{ $hasPairUdp = $true }} \
               $af = $r | Get-NetFirewallApplicationFilter -ErrorAction SilentlyContinue; \
               $p = if ($af -and $af.Program -and $af.Program -ne 'Any') {{ try {{ [System.IO.Path]::GetFullPath([Environment]::ExpandEnvironmentVariables($af.Program)) }} catch {{ $af.Program }} }} else {{ '' }}; \
               if ($r.DisplayName -eq 'TunaKVM Daemon Inbound' -and $r.Enabled -eq 'True' -and $p.Equals($dPath, [System.StringComparison]::OrdinalIgnoreCase)) {{ $hasDaemonIn = $true }} \
               if ($r.DisplayName -eq 'TunaKVM UI Inbound' -and $r.Enabled -eq 'True' -and $p.Equals($uPath, [System.StringComparison]::OrdinalIgnoreCase)) {{ $hasUiIn = $true }} \
             }}; \
             if (-not ($hasDaemonIn -and $hasUiIn -and $hasPairUdp)) {{ \
               if ($existing) {{ $existing | Remove-NetFirewallRule -ErrorAction SilentlyContinue }}; \
               if ($dPath -and (Test-Path $dPath)) {{ \
                 New-NetFirewallRule -DisplayName 'TunaKVM Daemon Inbound' -Direction Inbound -Action Allow -Program $dPath -Profile Private,Public -Protocol Any | Out-Null; \
                 New-NetFirewallRule -DisplayName 'TunaKVM Daemon Outbound' -Direction Outbound -Action Allow -Program $dPath -Profile Private,Public -Protocol Any | Out-Null; \
               }}; \
               if ($uPath -and (Test-Path $uPath)) {{ \
                 New-NetFirewallRule -DisplayName 'TunaKVM UI Inbound' -Direction Inbound -Action Allow -Program $uPath -Profile Private,Public -Protocol Any | Out-Null; \
                 New-NetFirewallRule -DisplayName 'TunaKVM UI Outbound' -Direction Outbound -Action Allow -Program $uPath -Profile Private,Public -Protocol Any | Out-Null; \
               }}; \
               New-NetFirewallRule -DisplayName 'TunaKVM QUIC UDP 24872' -Direction Inbound -Action Allow -Protocol UDP -LocalPort 24872 -Profile Private,Public | Out-Null; \
               New-NetFirewallRule -DisplayName 'TunaKVM Pairing UDP 24873' -Direction Inbound -Action Allow -Protocol UDP -LocalPort 24873 -Profile Private,Public | Out-Null; \
               New-NetFirewallRule -DisplayName 'TunaKVM Pairing TCP 24873' -Direction Inbound -Action Allow -Protocol TCP -LocalPort 24873 -Profile Private,Public | Out-Null; \
               New-NetFirewallRule -DisplayName 'TunaKVM Discovery UDP 24874' -Direction Inbound -Action Allow -Protocol UDP -LocalPort 24874 -Profile Private,Public | Out-Null; \
             }}"
        );

        let output = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .context("failed to apply Windows Firewall rules")?;

        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            bail!(
                "写入防火墙规则失败 (exit {:?}): {}",
                output.status.code(),
                err.trim()
            );
        }
        Ok(check_firewall_status(daemon_exe))
    }
    #[cfg(not(windows))]
    {
        let _ = (daemon_exe, ui_exe);
        Ok(check_firewall_status(daemon_exe))
    }
}

pub fn allow_firewall_rule(daemon_exe: &str) -> Result<FirewallStatus> {
    #[cfg(windows)]
    {
        let ui_exe = std::env::current_exe()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        ensure_firewall_rules_silent(daemon_exe, &ui_exe)
    }
    #[cfg(not(windows))]
    {
        let _ = daemon_exe;
        bail!("Windows Firewall rule helper is only supported on Windows")
    }
}

pub fn run_pairing_cli(
    daemon_exe: &str,
    mode: &str,
    identity_dir: &str,
    address: &str,
    peer_cert_out: &str,
    code: Option<String>,
) -> Result<PairingResult> {
    let cli_path = locate_cli(daemon_exe);
    if !cli_path.exists() {
        bail!("tunakvm-cli executable not found near {}", daemon_exe);
    }
    let sub = match mode {
        "listen" => "pair-listen",
        "connect" => "pair-connect",
        _ => bail!("invalid pairing mode: {mode}"),
    };
    let mut cmd = Command::new(&cli_path);
    cmd.args([sub, identity_dir, address, peer_cert_out])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd.spawn().context("failed to spawn tunakvm-cli")?;
    if sub == "pair-connect" {
        if let Some(c) = code {
            if let Some(mut stdin) = child.stdin.take() {
                use std::io::Write;
                let _ = writeln!(stdin, "{}", c.trim());
            }
        }
    }
    let output = child.wait_with_output()?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let parsed_code = stderr
        .lines()
        .find_map(|l| l.strip_prefix("Pairing code: "))
        .and_then(|rest| rest.split_whitespace().next())
        .map(str::to_string);

    if !output.status.success() {
        bail!("pairing failed: {stderr}");
    }
    let parsed: serde_json::Value = serde_json::from_str(&stdout).unwrap_or_default();
    Ok(PairingResult {
        code: parsed_code,
        fingerprint: parsed["fingerprint"].as_str().map(str::to_string),
        certificate: parsed["certificate"].as_str().map(str::to_string),
        output: if stdout.is_empty() { stderr } else { stdout },
    })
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

pub const CURRENT_APP_VERSION: &str = "0.0.2";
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
    if !url.starts_with("https://github.com/") {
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
