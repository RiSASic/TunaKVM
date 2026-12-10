//! Physical handles are scoped to each operation and always destroyed.
use crate::services::*;
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    sync::{mpsc, Mutex},
    thread,
    time::Duration,
};
use windows::{
    core::*,
    Win32::{Devices::Display::*, Foundation::*, Graphics::Gdi::*},
};
struct Physical {
    handle: HANDLE,
    id: String,
    description: String,
    rect: [i32; 4],
}
impl Drop for Physical {
    fn drop(&mut self) {
        unsafe {
            if let Err(e) = DestroyPhysicalMonitor(self.handle) {
                tracing::warn!(event="physical_monitor_close",error=%e)
            }
        }
    }
}
struct Enumeration {
    monitors: Vec<Physical>,
    errors: Vec<String>,
}
unsafe extern "system" fn callback(m: HMONITOR, _: HDC, rect: *mut RECT, context: LPARAM) -> BOOL {
    let out = &mut *(context.0 as *mut Enumeration);
    let result: Result<()> = (|| {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        GetMonitorInfoW(m, &mut info.monitorInfo).ok()?;
        let name = String::from_utf16_lossy(
            &info.szDevice[..info.szDevice.iter().position(|c| *c == 0).unwrap_or(32)],
        );
        let mut count = 0;
        GetNumberOfPhysicalMonitorsFromHMONITOR(m, &mut count)?;
        if count > 16 {
            bail!("invalid physical monitor count")
        };
        let mut physical = vec![PHYSICAL_MONITOR::default(); count as usize];
        GetPhysicalMonitorsFromHMONITOR(m, &mut physical)?;
        for (i, p) in physical.into_iter().enumerate() {
            let d = p.szPhysicalMonitorDescription;
            let r = *rect;
            out.monitors.push(Physical {
                handle: p.hPhysicalMonitor,
                id: format!("{name}:{i}"),
                description: String::from_utf16_lossy(
                    &d[..d.iter().position(|c| *c == 0).unwrap_or(128)],
                ),
                rect: [r.left, r.top, r.right, r.bottom],
            });
        }
        Ok(())
    })();
    if let Err(e) = result {
        out.errors.push(e.to_string())
    };
    BOOL(1)
}
unsafe fn enumerate() -> Result<Vec<Physical>> {
    let mut out = Enumeration {
        monitors: vec![],
        errors: vec![],
    };
    EnumDisplayMonitors(
        None,
        None,
        Some(callback),
        LPARAM((&mut out as *mut Enumeration) as isize),
    )
    .ok()?;
    if !out.errors.is_empty() {
        bail!("enumerate physical monitors: {}", out.errors.join("; "))
    };
    Ok(out.monitors)
}
unsafe fn read(m: &Physical, code: u8) -> Result<Value> {
    let mut attempts = 0;
    loop {
        let (mut current, mut maximum) = (0, 0);
        let mut kind = MC_VCP_CODE_TYPE::default();
        if GetVCPFeatureAndVCPFeatureReply(
            m.handle,
            code,
            Some(&mut kind),
            &mut current,
            Some(&mut maximum),
        ) != 0
        {
            return Ok(
                json!({"current":current,"maximum":maximum,"code":code,"zero_input_source":code==0x60&&current==0}),
            );
        }
        let error = Error::from_thread();
        attempts += 1;
        if attempts >= 3 {
            return Err(error).with_context(|| {
                format!(
                    "GetVCP monitor={} code=0x{code:02x} after {attempts} attempts",
                    m.id
                )
            });
        }
        std::thread::sleep(Duration::from_millis(75));
    }
}
unsafe fn write(m: &Physical, code: u8, value: u32) -> Result<()> {
    if SetVCPFeature(m.handle, code, value) == 0 {
        return Err(Error::from_thread()).with_context(|| {
            format!(
                "SetVCP monitor={} code=0x{code:02x} value=0x{value:x}",
                m.id
            )
        });
    };
    Ok(())
}
fn result_value(r: Result<Value>) -> Value {
    match r {
        Ok(v) => v,
        Err(e) => json!({"error":format!("{e:#}")}),
    }
}
unsafe fn execute(
    policies: &BTreeMap<String, DisplayPolicy>,
    method: &str,
    params: Value,
) -> Result<Value> {
    let monitors = enumerate()?;
    if method == "display.list" {
        return Ok(json!(monitors.iter().map(|m|json!({"id":m.id,"description":m.description,"rect":m.rect,"policy":policies.get(&m.id).cloned().unwrap_or_default()})).collect::<Vec<_>>()));
    };
    let selected = params["monitor"].as_str();
    let mut reports = vec![];
    for m in &monitors {
        if selected.is_some_and(|id| id != m.id) {
            continue;
        };
        let policy = policies.get(&m.id).cloned().unwrap_or_default();
        if !policy.ddc_supported {
            if method == "display.probe" {
                reports.push(json!({"id":m.id,"skipped":"DDC disabled by configuration"}));
                continue;
            };
            bail!("DDC disabled for {}", m.id)
        };
        if method == "display.probe" {
            let mut n = 0;
            let capability =
                if GetCapabilitiesStringLength(m.handle, &mut n) != 0 && n > 0 && n < 65536 {
                    let mut bytes = vec![0; n as usize];
                    if CapabilitiesRequestAndCapabilitiesReply(m.handle, &mut bytes) != 0 {
                        Ok(json!(String::from_utf8_lossy(&bytes).trim_end_matches('\0')))
                    } else {
                        Err(anyhow::anyhow!(
                            "capabilities reply: {}",
                            Error::from_thread()
                        ))
                    }
                } else {
                    Err(anyhow::anyhow!(
                        "capabilities length: {}",
                        Error::from_thread()
                    ))
                };
            let mut report = json!({"id":m.id,"capabilities":result_value(capability),"input":result_value(read(m,0x60)),"brightness":result_value(read(m,0x10)),"power":result_value(read(m,0xd6)),"write_only":policy.ddc_write_only});
            // Explicit same-value write probe only; never guess an input source.
            if params["write_test"].as_bool() == Some(true) {
                let value = read(m, 0x60)?["current"]
                    .as_u64()
                    .context("current input missing")? as u32;
                if value == 0 {
                    bail!("input source readback is zero; explicit set-input required for write-only probe")
                };
                write(m, 0x60, value)?;
                report["write_test"] = json!({"code":0x60,"value":value,"accepted":true});
            }
            reports.push(report);
            continue;
        }
        if selected.is_none() {
            bail!("monitor ID required")
        };
        let code = match method {
            "display.set-input" => 0x60,
            "display.set-brightness" => 0x10,
            "display.read" | "display.set-vcp" => params["code"]
                .as_u64()
                .context("VCP code required")?
                .try_into()
                .context("VCP code outside byte range")?,
            _ => bail!("unknown display method"),
        };
        if ![0x60, 0x10, 0xd6].contains(&code) {
            bail!("only input, brightness and power VCP supported")
        };
        if method == "display.read" {
            if policy.ddc_write_only {
                bail!("monitor configured write-only; explicit rollback value required")
            };
            return read(m, code);
        };
        let value = params["value"]
            .as_u64()
            .context("VCP value required")?
            .try_into()
            .context("VCP value outside u32")?;
        if code == 0x10 && value > 100 {
            bail!("brightness outside 0..100")
        };
        if code == 0x60 && value == 0 {
            bail!("zero is not a known input source")
        };
        write(m, code, value)?;
        return Ok(json!({"monitor":m.id,"code":code,"value":value,"written":true}));
    }
    if method == "display.probe" {
        if selected.is_some() && reports.is_empty() {
            bail!("monitor not found")
        };
        Ok(json!(reports))
    } else {
        bail!("monitor not found")
    }
}
pub struct NativeDisplay {
    tx: mpsc::SyncSender<(
        String,
        Value,
        mpsc::SyncSender<std::result::Result<Value, String>>,
    )>,
    join: Mutex<Option<thread::JoinHandle<()>>>,
}
impl NativeDisplay {
    pub fn start(policies: BTreeMap<String, DisplayPolicy>) -> Result<std::sync::Arc<Self>> {
        let (tx, rx) = mpsc::sync_channel::<(
            String,
            Value,
            mpsc::SyncSender<std::result::Result<Value, String>>,
        )>(8);
        let join = thread::Builder::new()
            .name("tunakvm-ddcci".into())
            .spawn(move || {
                while let Ok((method, params, reply)) = rx.recv() {
                    if method == "stop" {
                        break;
                    };
                    let value = unsafe { execute(&policies, &method, params) }
                        .map_err(|e| format!("{e:#}"));
                    let _ = reply.send(value);
                }
            })?;
        Ok(std::sync::Arc::new(Self {
            tx,
            join: Mutex::new(Some(join)),
        }))
    }
}
impl DisplayService for NativeDisplay {
    fn execute(&self, method: &str, p: Value) -> Result<Value> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.tx
            .try_send((method.into(), p, tx))
            .context("DDC worker saturated/stopped")?;
        rx.recv_timeout(Duration::from_secs(15))
            .context("DDC request timed out; mark unsupported monitor ddc_supported=false")?
            .map_err(anyhow::Error::msg)
    }
}
impl Drop for NativeDisplay {
    fn drop(&mut self) {
        let (tx, _) = mpsc::sync_channel(1);
        let _ = self.tx.try_send(("stop".into(), Value::Null, tx));
        if let Some(join) = self.join.lock().unwrap().take() {
            if join.is_finished() {
                let _ = join.join();
            } /* An unresponsive monitor must never delay emergency input cleanup. */
        }
    }
}
