//! Read-only prerequisites. A failed probe is unknown, never evidence of a missing driver.
use serde_json::{json, Value};
use std::time::Duration;
use tokio::time::timeout;

async fn query(method: &str) -> Value {
    timeout(
        Duration::from_secs(6),
        crate::ipc::call_rpc(method, json!({})),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default()
}

#[cfg(windows)]
async fn windows_details() -> Option<Value> {
    // No user-controlled command arguments. Query DirectShow registration, not
    // Win32_PnPEntity: software filters need not have a physical PnP device.
    const PROBE: &str = r#"
$ErrorActionPreference = 'Stop'
function Probe([scriptblock]$read) { try { & $read } catch { $null } }
$drivers = Probe { @(Get-CimInstance Win32_SystemDriver -Filter "Name='usbip2_ude' OR Name='VBoxUSBMon'" | ForEach-Object Name) -join ',' }
$camera = Probe {
    $key = 'Registry::HKEY_LOCAL_MACHINE\SOFTWARE\Classes\CLSID\{860BB310-5D01-11D0-BD3B-00A0C911CE86}\Instance'
    if (!(Test-Path -LiteralPath $key)) { return $false }
    [bool](Get-ChildItem -LiteralPath $key | Where-Object { $_.GetValue('FriendlyName') -eq 'OBS Virtual Camera' })
}
@{
    obs = Probe { Test-Path -LiteralPath "$env:ProgramFiles\obs-studio\bin\64bit\obs64.exe" }
    camera = $camera
    exportExe = Probe { Test-Path -LiteralPath "$env:ProgramFiles\usbipd-win\usbipd.exe" }
    exportDriver = $(if ($null -ne $drivers) { $drivers.Split(',') -contains 'VBoxUSBMon' })
    importDriver = $(if ($null -ne $drivers) { $drivers.Split(',') -contains 'usbip2_ude' })
    audioService = Probe { (Get-Service Audiosrv).Status -eq 'Running' }
} | ConvertTo-Json -Compress
"#;
    let path = std::path::PathBuf::from(std::env::var_os("SystemRoot")?)
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let mut cmd = tokio::process::Command::new(path);
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", PROBE])
        .creation_flags(0x0800_0000)
        .kill_on_drop(true);
    let output = timeout(Duration::from_secs(8), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !output.status.success() {
        return None;
    }
    serde_json::from_slice(&output.stdout).ok()
}

#[cfg(not(windows))]
async fn windows_details() -> Option<Value> {
    None
}

fn audio_summary(devices: &Value) -> Option<Value> {
    let devices = devices.as_array()?;
    let count = |flow: &str| devices.iter().filter(|d| d["flow"] == flow).count();
    Some(json!({"render":count("render"),"capture":count("capture")}))
}

pub async fn check() -> Value {
    let (permissions, audio, usb, windows, signing, autostart) = tokio::join!(
        query("permissions.get"),
        query("audio.list-devices"),
        async {
            if cfg!(windows) {
                query("usb.list").await
            } else {
                Value::Null
            }
        },
        windows_details(),
        async {
            tokio::task::spawn_blocking(crate::system::get_macos_signing_status)
                .await
                .ok()
                .flatten()
        },
        async {
            tokio::task::spawn_blocking(crate::system::get_autostart_status)
                .await
                .ok()
        }
    );
    let env = &usb["environment"];
    json!({
        "platform": std::env::consts::OS,
        "elevated": crate::system::is_elevated(),
        "connected": permissions["platform"].is_string(),
        "system": permissions["system"],
        "blocked": permissions["input"]["uipi_blocked"],
        "video": permissions["video"],
        "audio": audio_summary(&audio),
        "exportTool": env["export_tool_ready"],
        "importTool": env["import_tool_ready"],
        "windows": windows,
        "signing": signing,
        "autostart": autostart
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distinguish_probe_failure_from_no_devices_and_hide_identifiers() {
        assert_eq!(audio_summary(&Value::Null), None);
        assert_eq!(
            audio_summary(&json!([])),
            Some(json!({"render":0,"capture":0}))
        );
        let devices =
            json!([{"flow":"render","id":"private"},{"flow":"capture"},{"flow":"capture"}]);
        assert_eq!(
            audio_summary(&devices),
            Some(json!({"render":1,"capture":2}))
        );
    }
}
