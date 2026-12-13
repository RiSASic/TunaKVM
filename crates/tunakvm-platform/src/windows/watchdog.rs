//! External crash recovery, restricted to the display detached before this daemon.
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{path::Path, time::Instant};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Media::Audio::{Endpoints::*, *},
        System::{Com::*, Threading::*},
        UI::Input::KeyboardAndMouse::*,
        UI::WindowsAndMessaging::ClipCursor,
    },
};
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
/// Written and flushed before muting. Recovery never invents a volume value.
pub fn save_audio(device: &str, level: f32, mute: bool) -> Result<()> {
    let Some(path) = std::env::var_os("TUNAKVM_AUDIO_RECOVERY") else {
        return Ok(());
    };
    let mut file = std::fs::File::create(path)?;
    serde_json::to_writer(
        &mut file,
        &json!({"device":device,"level":level,"mute":mute}),
    )?;
    file.sync_all()?;
    Ok(())
}
pub fn clear_audio() {
    if let Some(p) = std::env::var_os("TUNAKVM_AUDIO_RECOVERY") {
        let _ = std::fs::remove_file(p);
    }
}
pub fn monitor(pid: u32, seconds: Option<u64>, audio: &Path, ready: &Path) -> Result<Value> {
    if let Some(seconds) = seconds {
        ensure!((1..=86400).contains(&seconds), "invalid watchdog lifetime");
    }
    unsafe {
        let process = OpenProcess(
            PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
            false,
            pid,
        )?;
        struct Handle(HANDLE);
        impl Drop for Handle {
            fn drop(&mut self) {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
        let _handle = Handle(process);
        // Snapshot only the inactive dedicated output. Never detach a pre-existing screen.
        let displays = super::video::idle_outputs();
        std::fs::write(ready, b"ready")?;
        let wait = WaitForSingleObject(
            process,
            seconds.map(|s| (s * 1000) as u32).unwrap_or(INFINITE),
        );
        ensure!(
            wait == WAIT_OBJECT_0,
            "watchdog deadline elapsed or wait failed: {}",
            wait.0
        );
        let started = Instant::now();
        let mut errors = Vec::<String>::new();
        if let Err(e) = ClipCursor(None) {
            errors.push(format!("cursor: {e}"));
        }
        let events: Vec<INPUT> = (1..=254u16)
            .map(|vk| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(vk),
                        dwFlags: KEYEVENTF_KEYUP,
                        ..Default::default()
                    },
                },
            })
            .collect();
        if SendInput(&events, std::mem::size_of::<INPUT>() as i32) != events.len() as u32 {
            errors.push("SendInput incomplete (possibly UIPI)".into());
        }
        if audio.exists() {
            let result = (|| -> Result<()> {
                CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
                struct Apartment;
                impl Drop for Apartment {
                    fn drop(&mut self) {
                        unsafe {
                            CoUninitialize();
                        }
                    }
                }
                let _com = Apartment;
                let v: Value = serde_json::from_slice(&std::fs::read(audio)?)?;
                let name = wide(v["device"].as_str().context("missing audio device")?);
                let level = v["level"].as_f64().context("missing audio level")? as f32;
                ensure!(
                    level.is_finite() && (0.0..=1.0).contains(&level),
                    "invalid recovery level"
                );
                let e: IMMDeviceEnumerator =
                    CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
                let d = e.GetDevice(PCWSTR(name.as_ptr()))?;
                let volume: IAudioEndpointVolume = d.Activate(CLSCTX_ALL, None)?;
                volume.SetMasterVolumeLevelScalar(level, std::ptr::null())?;
                volume.SetMute(
                    v["mute"].as_bool().context("missing mute")?,
                    std::ptr::null(),
                )?;
                std::fs::remove_file(audio)?;
                Ok(())
            })();
            if let Err(e) = result {
                errors.push(format!("audio: {e:#}"));
            }
        }
        let input_audio_recovery_us = started.elapsed().as_micros();
        for (name, key) in displays {
            let claim = super::video::lease_path(audio, &name);
            if std::fs::read_to_string(&claim).ok().as_ref() != Some(&key) {
                continue;
            }
            if let Err(e) = super::video::detach_managed_display(&name, &key) {
                errors.push(format!("display: {e:#}"));
            } else {
                let _ = std::fs::remove_file(claim);
            }
        }
        let _ = std::fs::remove_file(ready);
        Ok(
            json!({"daemon_pid":pid,"input_audio_recovery_us":input_audio_recovery_us,"recovery_us":started.elapsed().as_micros(),"errors":errors}),
        )
    }
}
