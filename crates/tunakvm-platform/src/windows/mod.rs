//! Read-only R0 diagnostics. No hooks or system setting writes.
use anyhow::{Context, Result};
use serde_json::{json, Value};
use windows::core::BOOL;
use windows::Win32::{
    Devices::Display::*,
    Foundation::{LPARAM, RECT},
    Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR},
    Media::Audio::*,
    System::{Com::*, RemoteDesktop::ProcessIdToSessionId, Threading::GetCurrentProcessId},
};

struct ComApartment;
impl Drop for ComApartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

unsafe extern "system" fn monitor_callback(
    monitor: HMONITOR,
    _: HDC,
    rect: *mut RECT,
    data: LPARAM,
) -> BOOL {
    // EnumDisplayMonitors calls synchronously; pointer is valid for this enumeration.
    let reports = &mut *(data.0 as *mut Vec<Value>);
    let mut count = 0;
    if let Err(e) = GetNumberOfPhysicalMonitorsFromHMONITOR(monitor, &mut count) {
        reports.push(
            json!({"operation":"GetNumberOfPhysicalMonitorsFromHMONITOR", "error":e.to_string()}),
        );
        return BOOL(1);
    }
    let mut physical = vec![PHYSICAL_MONITOR::default(); count as usize];
    if let Err(e) = GetPhysicalMonitorsFromHMONITOR(monitor, &mut physical) {
        reports.push(json!({"operation":"GetPhysicalMonitorsFromHMONITOR", "error":e.to_string()}));
        return BOOL(1);
    }
    for p in &physical {
        let description = p.szPhysicalMonitorDescription;
        let end = description.iter().position(|x| *x == 0).unwrap_or(128);
        let mut kind = MC_VCP_CODE_TYPE::default();
        let (mut current, mut maximum) = (0, 0);
        let result = GetVCPFeatureAndVCPFeatureReply(
            p.hPhysicalMonitor,
            0x60,
            Some(&mut kind),
            &mut current,
            Some(&mut maximum),
        );
        let r = *rect;
        let mut report = json!({"description":String::from_utf16_lossy(&description[..end]),
            "rect":[r.left,r.top,r.right,r.bottom], "input_source_vcp":"0x60"});
        if result != 0 {
            report["current"] = json!(current);
            report["maximum"] = json!(maximum);
        } else {
            let e = windows::core::Error::from_thread();
            report["error"] = json!(e.to_string());
            report["hresult"] = json!(e.code().0);
        }
        reports.push(report);
    }
    if let Err(e) = DestroyPhysicalMonitors(&physical) {
        reports.push(json!({"operation":"DestroyPhysicalMonitors", "error":e.to_string()}));
    }
    BOOL(1)
}

pub fn probe() -> Result<Value> {
    unsafe {
        let mut session = 0;
        ProcessIdToSessionId(GetCurrentProcessId(), &mut session)
            .context("ProcessIdToSessionId")?;
        CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .context("CoInitializeEx")?;
        let _apartment = ComApartment;
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .context("CoCreateInstance(MMDeviceEnumerator)")?;
        let mut audio = Vec::new();
        for (direction, flow) in [("render", eRender), ("capture", eCapture)] {
            let devices = enumerator
                .EnumAudioEndpoints(flow, DEVICE_STATE(DEVICE_STATEMASK_ALL))
                .context("EnumAudioEndpoints")?;
            for i in 0..devices
                .GetCount()
                .context("IMMDeviceCollection::GetCount")?
            {
                let device = devices.Item(i).context("IMMDeviceCollection::Item")?;
                let id = device.GetId().context("IMMDevice::GetId")?;
                let id_string = id.to_string();
                CoTaskMemFree(Some(id.0.cast()));
                let state = device.GetState().context("IMMDevice::GetState")?;
                let mut endpoint = json!({"direction":direction,"id":id_string?,"state":state.0});
                if state == DEVICE_STATE_ACTIVE {
                    let format = (|| -> Result<Value> {
                        let client: IAudioClient = device
                            .Activate(CLSCTX_ALL, None)
                            .context("Activate(IAudioClient)")?;
                        let f = client
                            .GetMixFormat()
                            .context("IAudioClient::GetMixFormat")?;
                        let sample_rate = (*f).nSamplesPerSec;
                        let channels = (*f).nChannels;
                        let bits = (*f).wBitsPerSample;
                        let tag = (*f).wFormatTag;
                        CoTaskMemFree(Some(f.cast()));
                        Ok(
                            json!({"sample_rate":sample_rate,"channels":channels,"bits":bits,"format_tag":tag}),
                        )
                    })();
                    match format {
                        Ok(v) => endpoint["mix_format"] = v,
                        Err(e) => endpoint["mix_format_error"] = json!(format!("{e:#}")),
                    }
                }
                audio.push(endpoint);
            }
        }
        let mut monitors: Vec<Value> = Vec::new();
        EnumDisplayMonitors(
            None,
            None,
            Some(monitor_callback),
            LPARAM(&mut monitors as *mut _ as isize),
        )
        .ok()
        .context("EnumDisplayMonitors")?;
        Ok(
            json!({"session_id":session,"pid":GetCurrentProcessId(),"audio_endpoints":audio,
            "monitors":monitors,"read_only":true}),
        )
    }
}

pub mod input;
pub mod ipc;
pub mod witness;

pub mod ddcci;
pub mod file_metadata;
pub mod ole_clipboard;
pub mod opus;
pub mod usb_isolation;
pub mod usbip;
pub mod wasapi;

pub mod media_foundation;
pub mod usb;
pub mod video;
pub mod video_gpu;
pub mod watchdog;

pub mod video_pattern;

mod video_wgc;

pub mod profile;
