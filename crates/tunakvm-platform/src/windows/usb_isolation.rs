//! USB/IP's plain TCP server is a bounded child, protected independently of firewall profiles.
use anyhow::{bail, Context, Result};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        NetworkManagement::WindowsFilteringPlatform::*,
        System::{JobObjects::*, Threading::*},
    },
};
fn check(code: u32, operation: &str) -> Result<()> {
    if code != 0 {
        bail!("{operation}: Win32/WFP 0x{code:08x}")
    };
    Ok(())
}
pub struct ServerIsolation {
    engine: HANDLE,
    job: HANDLE,
    server: Option<HANDLE>,
}
impl ServerIsolation {
    pub fn new() -> Result<Self> {
        unsafe {
            let mut engine = HANDLE::default();
            let session = FWPM_SESSION0 {
                flags: FWPM_SESSION_FLAG_DYNAMIC,
                ..Default::default()
            };
            check(
                FwpmEngineOpen0(None, 10, None, Some(&session), &mut engine),
                "FwpmEngineOpen0",
            )?;
            let mut guard = Self {
                engine,
                job: HANDLE::default(),
                server: None,
            };
            let sublayer = GUID::from_u128(0x10c7c28e_1193_4877_99a9_48649709ef71);
            let mut label: Vec<u16> = "TunaKVM USB loopback isolation"
                .encode_utf16()
                .chain(Some(0))
                .collect();
            let display = FWPM_DISPLAY_DATA0 {
                name: PWSTR(label.as_mut_ptr()),
                description: PWSTR::null(),
            };
            check(
                FwpmSubLayerAdd0(
                    engine,
                    &FWPM_SUBLAYER0 {
                        subLayerKey: sublayer,
                        displayData: display,
                        weight: u16::MAX,
                        ..Default::default()
                    },
                    None,
                ),
                "FwpmSubLayerAdd0",
            )?;
            let mut loopback = FWP_V4_ADDR_AND_MASK {
                addr: 0x7f000001,
                mask: u32::MAX,
            };
            let port = FWPM_FILTER_CONDITION0 {
                fieldKey: FWPM_CONDITION_IP_LOCAL_PORT,
                matchType: FWP_MATCH_EQUAL,
                conditionValue: FWP_CONDITION_VALUE0 {
                    r#type: FWP_UINT16,
                    Anonymous: FWP_CONDITION_VALUE0_0 { uint16: 3240 },
                },
            };
            let remote = FWPM_FILTER_CONDITION0 {
                fieldKey: FWPM_CONDITION_IP_REMOTE_ADDRESS,
                matchType: FWP_MATCH_NOT_EQUAL,
                conditionValue: FWP_CONDITION_VALUE0 {
                    r#type: FWP_V4_ADDR_MASK,
                    Anonymous: FWP_CONDITION_VALUE0_0 {
                        v4AddrMask: &mut loopback,
                    },
                },
            };
            let mut conditions = [port, remote];
            let mut weight = u64::MAX;
            let mut filter = FWPM_FILTER0 {
                displayData: display,
                layerKey: FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V4,
                subLayerKey: sublayer,
                weight: FWP_VALUE0 {
                    r#type: FWP_UINT64,
                    Anonymous: FWP_VALUE0_0 {
                        uint64: &mut weight,
                    },
                },
                numFilterConditions: 2,
                filterCondition: conditions.as_mut_ptr(),
                action: FWPM_ACTION0 {
                    r#type: FWP_ACTION_BLOCK,
                    ..Default::default()
                },
                ..Default::default()
            };
            check(
                FwpmFilterAdd0(engine, &filter, None, None),
                "FwpmFilterAdd0 IPv4 non-loopback block",
            )?;
            // The bridge uses IPv4 loopback exclusively. No IPv6 USB/IP access is needed.
            filter.layerKey = FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V6;
            filter.numFilterConditions = 1;
            check(
                FwpmFilterAdd0(engine, &filter, None, None),
                "FwpmFilterAdd0 IPv6 block",
            )?;
            guard.job = CreateJobObjectW(None, None)?;
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                guard.job,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of_val(&limits) as u32,
            )?;
            Ok(guard)
        }
    }
    pub fn ensure_server(&mut self) -> Result<()> {
        unsafe {
            if let Some(h) = self.server {
                if WaitForSingleObject(h, 0) == WAIT_TIMEOUT {
                    return Ok(());
                };
                bail!("isolated USB/IP server exited unexpectedly")
            };
            // Never coexist with an unowned USB/IP service instance.
            if std::net::TcpStream::connect_timeout(
                &"127.0.0.1:3240".parse()?,
                std::time::Duration::from_millis(150),
            )
            .is_ok()
            {
                bail!("USB/IP port 3240 already owned; stop the unisolated usbipd service first")
            };
            let program = std::env::var_os("ProgramFiles").context("ProgramFiles missing")?;
            let exe = std::path::PathBuf::from(program).join("usbipd-win/usbipd.exe");
            if !exe.is_file() {
                bail!("usbipd-win is not installed")
            };
            let application = HSTRING::from(exe.as_os_str());
            let mut command: Vec<u16> = format!("\"{}\" server", exe.display())
                .encode_utf16()
                .chain(Some(0))
                .collect();
            let startup = STARTUPINFOW {
                cb: std::mem::size_of::<STARTUPINFOW>() as u32,
                ..Default::default()
            };
            let mut process = PROCESS_INFORMATION::default();
            CreateProcessW(
                &application,
                Some(PWSTR(command.as_mut_ptr())),
                None,
                None,
                false,
                CREATE_SUSPENDED | CREATE_NO_WINDOW,
                None,
                None,
                &startup,
                &mut process,
            )
            .context("start isolated usbipd server")?;
            let assigned = AssignProcessToJobObject(self.job, process.hProcess);
            if let Err(e) = assigned {
                let _ = TerminateProcess(process.hProcess, 1);
                let _ = CloseHandle(process.hThread);
                let _ = CloseHandle(process.hProcess);
                return Err(e).context("assign USB server kill-on-close job");
            };
            self.server = Some(process.hProcess);
            let resumed = ResumeThread(process.hThread);
            let _ = CloseHandle(process.hThread);
            if resumed == u32::MAX {
                return Err(Error::from_thread()).context("resume isolated USB server");
            };
            let start = std::time::Instant::now();
            while start.elapsed() < std::time::Duration::from_secs(5) {
                if WaitForSingleObject(process.hProcess, 0) != WAIT_TIMEOUT {
                    bail!("USB/IP server failed during startup")
                };
                if std::net::TcpStream::connect_timeout(
                    &"127.0.0.1:3240".parse()?,
                    std::time::Duration::from_millis(100),
                )
                .is_ok()
                {
                    return Ok(());
                };
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            bail!("isolated USB/IP server startup timeout")
        }
    }
}
impl Drop for ServerIsolation {
    fn drop(&mut self) {
        unsafe {
            // Kill/close the child before removing its WFP guard; never create an unprotected interval.
            if !self.job.is_invalid() {
                let _ = CloseHandle(self.job);
            }
            if let Some(h) = self.server {
                let result = WaitForSingleObject(h, 3000);
                if result != WAIT_OBJECT_0 {
                    tracing::error!(event = "usb_server_shutdown_timeout")
                };
                let _ = CloseHandle(h);
            }
            if !self.engine.is_invalid() {
                let result = FwpmEngineClose0(self.engine);
                if result != 0 {
                    tracing::error!(event = "usb_wfp_close", code = result)
                }
            }
        }
    }
}
