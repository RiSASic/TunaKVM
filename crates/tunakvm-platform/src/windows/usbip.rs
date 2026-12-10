//! SetupAPI identity, conservative anti-lockout policy, and restricted USB/IP commands.
use crate::services::*;
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use windows::{
    core::*,
    Win32::{
        Devices::{DeviceAndDriverInstallation::*, Usb::*},
        Foundation::*,
        Storage::FileSystem::*,
        System::{Ioctl::*, IO::*},
    },
};
struct Info(HDEVINFO);
impl Drop for Info {
    fn drop(&mut self) {
        unsafe {
            let _ = SetupDiDestroyDeviceInfoList(self.0);
        }
    }
}
struct Handle(HANDLE);
struct VolumeLocks {
    _handles: Vec<Handle>,
}
struct BoundExport {
    device: UsbDevice,
    guid: String,
    locks: Option<VolumeLocks>,
}
// Owned kernel handles may be closed from a different helper worker; access is mutex-serialized.
unsafe impl Send for VolumeLocks {}
static EXPORT_LOCKS: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<String, BoundExport>>,
> = std::sync::OnceLock::new();
fn export_locks() -> &'static std::sync::Mutex<std::collections::HashMap<String, BoundExport>> {
    EXPORT_LOCKS.get_or_init(Default::default)
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
unsafe fn property(
    info: HDEVINFO,
    data: &SP_DEVINFO_DATA,
    key: SETUP_DI_REGISTRY_PROPERTY,
) -> Option<String> {
    let mut bytes = vec![0; 8192];
    let mut n = 0;
    if SetupDiGetDeviceRegistryPropertyW(info, data, key, None, Some(&mut bytes), Some(&mut n))
        .is_err()
    {
        return None;
    };
    let wide: Vec<_> = bytes[..n as usize]
        .chunks_exact(2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .take_while(|x| *x != 0)
        .collect();
    Some(String::from_utf16_lossy(&wide))
}
struct Row {
    dev: u32,
    id: String,
    class: String,
    description: String,
    location: String,
    service: String,
    hardware: String,
    product: String,
    removable: bool,
    port: u32,
}
unsafe fn rows() -> Result<Vec<Row>> {
    let set = Info(SetupDiGetClassDevsW(
        None,
        None,
        None,
        DIGCF_PRESENT | DIGCF_ALLCLASSES,
    )?);
    let mut out = vec![];
    for i in 0..100000 {
        let mut data = SP_DEVINFO_DATA {
            cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
            ..Default::default()
        };
        if let Err(e) = SetupDiEnumDeviceInfo(set.0, i, &mut data) {
            if e.code() == HRESULT::from_win32(ERROR_NO_MORE_ITEMS.0) {
                break;
            };
            return Err(e.into());
        };
        let mut id = vec![0; 4096];
        SetupDiGetDeviceInstanceIdW(set.0, &data, Some(&mut id), None)?;
        let n = id.iter().position(|x| *x == 0).unwrap_or(id.len());
        out.push(Row {
            dev: data.DevInst,
            id: String::from_utf16_lossy(&id[..n]),
            class: property(set.0, &data, SPDRP_CLASS).unwrap_or_default(),
            description: property(set.0, &data, SPDRP_DEVICEDESC).unwrap_or_default(),
            product: {
                let mut bytes = vec![0u8; 8192];
                let mut kind = windows::Win32::Devices::Properties::DEVPROPTYPE::default();
                let mut needed = 0;
                if SetupDiGetDevicePropertyW(
                    set.0,
                    &data,
                    &windows::Win32::Devices::Properties::DEVPKEY_Device_BusReportedDeviceDesc,
                    &mut kind,
                    Some(&mut bytes),
                    Some(&mut needed),
                    0,
                )
                .is_ok()
                {
                    let wide: Vec<_> = bytes[..needed as usize]
                        .chunks_exact(2)
                        .map(|b| u16::from_le_bytes([b[0], b[1]]))
                        .take_while(|c| *c != 0)
                        .collect();
                    String::from_utf16_lossy(&wide)
                } else {
                    String::new()
                }
            },
            service: property(set.0, &data, SPDRP_SERVICE).unwrap_or_default(),
            hardware: property(set.0, &data, SPDRP_COMPATIBLEIDS).unwrap_or_default(),
            port: {
                let mut bytes = [0u8; 4];
                let _ = SetupDiGetDeviceRegistryPropertyW(
                    set.0,
                    &data,
                    SPDRP_ADDRESS,
                    None,
                    Some(&mut bytes),
                    None,
                );
                u32::from_le_bytes(bytes)
            },
            removable: {
                let mut bytes = [0u8; 4];
                SetupDiGetDeviceRegistryPropertyW(
                    set.0,
                    &data,
                    SPDRP_CAPABILITIES,
                    None,
                    Some(&mut bytes),
                    None,
                )
                .is_ok()
                    && u32::from_le_bytes(bytes) & 0x80 != 0
            },
            location: property(set.0, &data, SPDRP_LOCATION_PATHS).unwrap_or_default(),
        });
    }
    Ok(out)
}
unsafe fn descendant(mut dev: u32, parent: u32) -> bool {
    for _ in 0..32 {
        if dev == parent {
            return true;
        };
        let mut p = 0;
        if CM_Get_Parent(&mut p, dev, 0) != CR_SUCCESS {
            return false;
        };
        dev = p;
    }
    false
}
/// Query the physical upstream hub, rather than guessing internal ports from a VID.
unsafe fn user_connectable(root: &Row) -> Option<bool> {
    let mut parent = 0;
    if CM_Get_Parent(&mut parent, root.dev, 0) != CR_SUCCESS || root.port == 0 {
        return None;
    }
    let guid = GUID_DEVINTERFACE_USB_HUB;
    let set = Info(
        SetupDiGetClassDevsW(
            Some(&guid),
            None,
            None,
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )
        .ok()?,
    );
    for i in 0..256 {
        let mut interface = SP_DEVICE_INTERFACE_DATA {
            cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
            ..Default::default()
        };
        if SetupDiEnumDeviceInterfaces(set.0, None, &guid, i, &mut interface).is_err() {
            break;
        }
        let mut needed = 0;
        let _ =
            SetupDiGetDeviceInterfaceDetailW(set.0, &interface, None, 0, Some(&mut needed), None);
        if !(8..=65536).contains(&needed) {
            continue;
        }
        let mut buffer = vec![0u64; (needed as usize + 7) / 8];
        let detail = buffer
            .as_mut_ptr()
            .cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
        (*detail).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
        let mut data = SP_DEVINFO_DATA {
            cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
            ..Default::default()
        };
        if SetupDiGetDeviceInterfaceDetailW(
            set.0,
            &interface,
            Some(detail),
            needed,
            None,
            Some(&mut data),
        )
        .is_err()
            || data.DevInst != parent
        {
            continue;
        }
        let hub = Handle(
            CreateFileW(
                PCWSTR((*detail).DevicePath.as_ptr()),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
            .ok()?,
        );
        // Variable-length companion names are irrelevant; leave room for the reported payload.
        let mut payload = vec![0u32; 2048];
        payload[0] = root.port;
        let mut returned = 0;
        DeviceIoControl(
            hub.0,
            IOCTL_USB_GET_PORT_CONNECTOR_PROPERTIES,
            Some(payload.as_ptr().cast()),
            (payload.len() * 4) as u32,
            Some(payload.as_mut_ptr().cast()),
            (payload.len() * 4) as u32,
            Some(&mut returned),
            None,
        )
        .ok()?;
        if returned < 12 {
            return None;
        }
        return Some(payload[2] & 1 != 0);
    }
    None
}
pub fn enumerate() -> Result<Vec<UsbDevice>> {
    unsafe {
        let rows = rows()?;
        let mut out = vec![];
        for root in &rows {
            let upper = root.id.to_ascii_uppercase();
            if (!upper.starts_with("USB\\VID_") && !upper.starts_with("USB\\ROOT_HUB"))
                || upper.contains("&MI_")
            {
                continue;
            };
            let vid = upper
                .get(8..12)
                .and_then(|s| u16::from_str_radix(s, 16).ok())
                .unwrap_or(0);
            let pid = upper
                .split("PID_")
                .nth(1)
                .and_then(|s| s.get(..4))
                .and_then(|s| u16::from_str_radix(s, 16).ok())
                .unwrap_or(0);
            let serial = root
                .id
                .rsplit('\\')
                .next()
                .filter(|s| !s.contains('&'))
                .map(String::from);
            let classes: HashSet<_> = rows
                .iter()
                .filter(|r| descendant(r.dev, root.dev))
                .map(|r| r.class.clone())
                .collect();
            let descendants: Vec<_> = rows
                .iter()
                .filter(|r| descendant(r.dev, root.dev))
                .collect();
            let user_port = user_connectable(root);
            let category = super::usb::classify(&super::usb::UsbFacts {
                classes: classes.iter().map(String::as_str).collect(),
                descriptors: descendants
                    .iter()
                    .map(|r| {
                        format!(
                            "{} {} {} {} {}",
                            r.description, r.product, r.service, r.hardware, r.id
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" "),
                removable: user_port.unwrap_or(root.removable),
            });
            let storage = classes.contains("DiskDrive")
                || classes.contains("Volume")
                || classes.contains("SCSIAdapter");
            let protected_reason = if !category.shareable() {
                Some(format!(
                    "system USB device ({category:?}): sharing blocked to preserve local recovery"
                ))
            } else if classes.contains("Keyboard") || classes.contains("Mouse") {
                Some(
                    "physical keyboard/mouse subtree: sharing blocked to preserve local recovery"
                        .into(),
                )
            } else if classes.contains("Net") {
                Some("USB network adapter: sharing blocked to preserve LAN connectivity".into())
            } else if root.location.is_empty() {
                Some("physical USB port path unavailable".into())
            } else {
                None
            };
            let fingerprint = blake3::hash(
                format!(
                    "{vid:04x}:{pid:04x}|{}|{}",
                    serial.as_deref().unwrap_or("<no-hardware-serial>"),
                    root.location
                )
                .as_bytes(),
            )
            .to_hex()
            .to_string();
            out.push(UsbDevice {
                category,
                user_connectable: user_port,
                fingerprint,
                vid,
                pid,
                serial,
                port_path: root.location.clone(),
                instance_id: root.id.clone(),
                description: if root.product.is_empty() {
                    root.description.clone()
                } else {
                    root.product.clone()
                },
                classes: classes.into_iter().collect(),
                storage,
                protected_reason,
            });
        }
        Ok(out)
    }
}
fn tool(name: &str) -> Option<PathBuf> {
    let program = std::env::var_os("ProgramFiles")
        .map(PathBuf::from)
        .unwrap_or_default();
    let candidates = match name {
        "usbipd" => vec![program.join("usbipd-win/usbipd.exe")],
        _ => vec![
            program.join("usbip-win2/usbip.exe"),
            program.join("USBip/usbip.exe"),
        ],
    };
    for p in candidates {
        if p.is_file() {
            return Some(p);
        }
    }
    std::env::var_os("PATH").and_then(|p| {
        std::env::split_paths(&p)
            .map(|p| p.join(format!("{name}.exe")))
            .find(|p| p.is_file())
    })
}
fn run(path: &std::path::Path, args: &[&str]) -> Result<String> {
    use std::os::windows::process::CommandExt;
    let mut child = Command::new(path)
        .args(args)
        .creation_flags(0x08000000)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = child.stdout.take().context("USB tool stdout missing")?;
    let stderr = child.stderr.take().context("USB tool stderr missing")?;
    let reader = |mut input: Box<dyn std::io::Read + Send>| {
        std::thread::spawn(move || -> std::io::Result<Vec<u8>> {
            let mut all = vec![];
            let mut chunk = [0u8; 8192];
            loop {
                let n = input.read(&mut chunk)?;
                if n == 0 {
                    break;
                };
                if all.len() < 1024 * 1024 {
                    let count = n.min(1024 * 1024 - all.len());
                    all.extend_from_slice(&chunk[..count]);
                }
            }
            Ok(all)
        })
    };
    let output = reader(Box::new(stdout));
    let errors = reader(Box::new(stderr));
    let start = Instant::now();
    let mut timed_out = false;
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        };
        if start.elapsed() > Duration::from_secs(8) {
            timed_out = true;
            let _ = child.kill();
            break child.wait()?;
        };
        std::thread::sleep(Duration::from_millis(20));
    };
    let stdout = output
        .join()
        .map_err(|_| anyhow::anyhow!("USB stdout reader panic"))??;
    let stderr = errors
        .join()
        .map_err(|_| anyhow::anyhow!("USB stderr reader panic"))??;
    if timed_out {
        bail!("USB/IP command exceeded 8 seconds")
    };
    if !status.success() {
        bail!(
            "{} {:?}: {} {}",
            path.display(),
            args,
            String::from_utf8_lossy(&stdout),
            String::from_utf8_lossy(&stderr)
        )
    };
    Ok(String::from_utf8_lossy(&stdout).into_owned())
}
pub fn readiness() -> Result<Value> {
    let server = tool("usbipd");
    let client = tool("usbip");
    let server_version = server
        .as_ref()
        .map(|p| run(p, &["--version"]).map_err(|e| e.to_string()));
    let client_version = client
        .as_ref()
        .map(|p| run(p, &["--version"]).map_err(|e| e.to_string()));
    Ok(
        json!({"usbipd":server,"usbip":client,"server_version":server_version,"client_version":client_version,"export_tool_ready":server.is_some(),"import_tool_ready":client.is_some(),"driver_readiness_requires_attach_test":true,"install_server":"winget install --exact --id dorssel.usbipd-win","install_client":"official attestation-signed usbip-win2 installer","secure_boot_changes_allowed":false}),
    )
}
fn state() -> Result<Value> {
    serde_json::from_str(&run(
        &tool("usbipd").context("usbipd-win not installed")?,
        &["state"],
    )?)
    .context("usbipd state JSON")
}
fn bus_for(device: &UsbDevice) -> Result<String> {
    let state = state()?;
    let rows = state["Devices"]
        .as_array()
        .context("usbipd state Devices missing")?;
    rows.iter()
        .find(|r| {
            r["InstanceId"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(&device.instance_id))
        })
        .and_then(|r| r["BusId"].as_str())
        .map(String::from)
        .context("device has no current usbipd BusId")
}
unsafe fn device_number(h: HANDLE) -> Result<u32> {
    let mut n = STORAGE_DEVICE_NUMBER::default();
    let mut returned = 0;
    DeviceIoControl(
        h,
        IOCTL_STORAGE_GET_DEVICE_NUMBER,
        None,
        0,
        Some((&mut n as *mut STORAGE_DEVICE_NUMBER).cast()),
        std::mem::size_of_val(&n) as u32,
        Some(&mut returned),
        None,
    )?;
    Ok(n.DeviceNumber)
}
unsafe fn safe_volumes(device: &UsbDevice) -> Result<Vec<Handle>> {
    let rows = rows()?;
    let target = rows
        .iter()
        .find(|r| r.id.eq_ignore_ascii_case(&device.instance_id))
        .context("USB device disappeared")?
        .dev;
    // Find disk interfaces belonging to the selected USB subtree, then map volumes by disk number.
    let guid = GUID::from_u128(0x53f56307_b6bf_11d0_94f2_00a0c91efb8b);
    let set = Info(SetupDiGetClassDevsW(
        Some(&guid),
        None,
        None,
        DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
    )?);
    let mut disks = HashSet::new();
    for i in 0..1024 {
        let mut interface = SP_DEVICE_INTERFACE_DATA {
            cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
            ..Default::default()
        };
        if let Err(e) = SetupDiEnumDeviceInterfaces(set.0, None, &guid, i, &mut interface) {
            if e.code() == HRESULT::from_win32(ERROR_NO_MORE_ITEMS.0) {
                break;
            };
            return Err(e.into());
        };
        let mut needed = 0;
        let _ =
            SetupDiGetDeviceInterfaceDetailW(set.0, &interface, None, 0, Some(&mut needed), None);
        if needed > 65536 || needed < 8 {
            bail!("invalid disk interface size")
        };
        let mut buf = vec![0u64; (needed as usize + 7) / 8];
        let detail = buf.as_mut_ptr().cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
        (*detail).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
        let mut data = SP_DEVINFO_DATA {
            cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
            ..Default::default()
        };
        SetupDiGetDeviceInterfaceDetailW(
            set.0,
            &interface,
            Some(detail),
            needed,
            None,
            Some(&mut data),
        )?;
        if descendant(data.DevInst, target) {
            let path = PCWSTR((*detail).DevicePath.as_ptr());
            let h = Handle(CreateFileW(
                path,
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )?);
            disks.insert(device_number(h.0)?);
        }
    }
    if disks.is_empty() {
        bail!("storage USB disk identity unavailable; safe detach refused")
    };
    let mut volumes = vec![];
    let mut name = vec![0u16; 1024];
    let search = FindFirstVolumeW(&mut name)?;
    struct Search(HANDLE);
    impl Drop for Search {
        fn drop(&mut self) {
            unsafe {
                let _ = FindVolumeClose(self.0);
            }
        }
    }
    let _search = Search(search);
    loop {
        let n = name
            .iter()
            .position(|c| *c == 0)
            .context("unterminated volume name")?;
        let text = String::from_utf16(&name[..n])?;
        let path = HSTRING::from(text.trim_end_matches('\\'));
        let probe = Handle(
            CreateFileW(
                &path,
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
            .context("open volume for USB disk identity")?,
        );
        let volume_disk = device_number(probe.0).ok();
        drop(probe);
        if volume_disk.is_some_and(|n| disks.contains(&n)) {
            let h = Handle(
                CreateFileW(
                    &path,
                    GENERIC_READ.0 | GENERIC_WRITE.0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAGS_AND_ATTRIBUTES(0),
                    None,
                )
                .with_context(|| format!("USB volume {text} cannot be opened for safe release"))?,
            );
            FlushFileBuffers(h.0).context("flush USB volume")?;
            let mut returned = 0;
            DeviceIoControl(
                h.0,
                FSCTL_LOCK_VOLUME,
                None,
                0,
                None,
                0,
                Some(&mut returned),
                None,
            )
            .with_context(|| {
                format!("USB volume {text} busy; close applications before switching")
            })?;
            volumes.push(h);
        }
        if let Err(e) = FindNextVolumeW(search, &mut name) {
            if e.code() == HRESULT::from_win32(ERROR_NO_MORE_FILES.0) {
                break;
            };
            return Err(e.into());
        }
    }
    // Lock every related volume before dismounting any of them.
    for volume in &volumes {
        let mut returned = 0;
        DeviceIoControl(
            volume.0,
            FSCTL_DISMOUNT_VOLUME,
            None,
            0,
            None,
            0,
            Some(&mut returned),
            None,
        )
        .context("dismount locked USB volume")?;
    }

    Ok(volumes)
}
pub fn execute(operation: UsbOperation) -> Result<Value> {
    match operation {
        UsbOperation::ProbeIsolation => bail!("isolation probe is managed by helper lifecycle"),
        UsbOperation::Shutdown => bail!("helper lifecycle command is not a device operation"),
        UsbOperation::BeginImport { fingerprint } => {
            let mut exports = export_locks().lock().unwrap();
            let entry = exports
                .get_mut(&fingerprint)
                .context("export ownership missing")?;
            entry.locks.take();
            Ok(json!({"capture_handoff_ready":true}))
        }
        UsbOperation::CommitExport { fingerprint } => {
            let current = state()?;
            let mut exports = export_locks().lock().unwrap();
            let entry = exports
                .get_mut(&fingerprint)
                .context("export ownership missing")?;
            let attached = current["Devices"]
                .as_array()
                .context("Devices missing")?
                .iter()
                .any(|r| {
                    r["InstanceId"]
                        .as_str()
                        .is_some_and(|s| s.eq_ignore_ascii_case(&entry.device.instance_id))
                        && !r["ClientIPAddress"].is_null()
                });
            if !attached {
                bail!("export commit requires confirmed importer connection")
            };
            entry.locks.take();
            Ok(json!({"committed":true}))
        }
        UsbOperation::Readiness => readiness(),
        UsbOperation::State => state(),
        UsbOperation::Bind { fingerprint } => {
            let d = enumerate()?
                .into_iter()
                .find(|d| d.fingerprint == fingerprint)
                .context("USB fingerprint not present")?;
            if let Some(reason) = &d.protected_reason {
                bail!("protected USB device: {reason}")
            };
            let bus = bus_for(&d)?;
            let existing = state()?;
            if existing["Devices"]
                .as_array()
                .context("Devices missing")?
                .iter()
                .any(|r| {
                    r["InstanceId"]
                        .as_str()
                        .is_some_and(|s| s.eq_ignore_ascii_case(&d.instance_id))
                        && (!r["PersistedGuid"].is_null() || !r["ClientIPAddress"].is_null())
                })
            {
                bail!("device already exported outside this lease; refusing to take ownership")
            };
            let _volumes = if d.storage {
                unsafe { safe_volumes(&d)? }
            } else {
                vec![]
            };
            run(
                &tool("usbipd").context("usbipd-win not installed")?,
                &["bind", "--busid", &bus],
            )?;
            let persisted = (|| -> Result<String> {
                let state = state()?;
                state["Devices"]
                    .as_array()
                    .context("Devices missing after bind")?
                    .iter()
                    .find(|r| {
                        r["InstanceId"]
                            .as_str()
                            .is_some_and(|id| id.eq_ignore_ascii_case(&d.instance_id))
                    })
                    .and_then(|r| r["PersistedGuid"].as_str())
                    .map(String::from)
                    .context("bound USB persistence GUID missing")
            })();
            let guid = match persisted {
                Ok(guid) => guid,
                Err(e) => {
                    let cleanup = run(
                        &tool("usbipd").context("usbipd missing")?,
                        &["unbind", "--busid", &bus],
                    );
                    bail!("cannot register export identity: {e:#}; cleanup: {cleanup:?}")
                }
            };
            export_locks().lock().unwrap().insert(
                fingerprint.clone(),
                BoundExport {
                    device: d.clone(),
                    guid,
                    locks: Some(VolumeLocks { _handles: _volumes }),
                },
            );
            Ok(json!({"bus_id":bus,"fingerprint":fingerprint,"bound":true,"storage":d.storage}))
        }
        UsbOperation::Unbind { fingerprint } => {
            let saved = export_locks()
                .lock()
                .unwrap()
                .get(&fingerprint)
                .map(|e| (e.device.instance_id.clone(), e.guid.clone()));
            let current = state()?;
            let (instance, known_guid) = if let Some(saved) = saved {
                saved
            } else {
                let d = enumerate()?
                    .into_iter()
                    .find(|d| d.fingerprint == fingerprint)
                    .context("USB fingerprint not present")?;
                (d.instance_id, String::new())
            };
            let row = current["Devices"]
                .as_array()
                .context("Devices missing")?
                .iter()
                .find(|r| {
                    r["InstanceId"]
                        .as_str()
                        .is_some_and(|id| id.eq_ignore_ascii_case(&instance))
                        || (!known_guid.is_empty() && r["PersistedGuid"] == known_guid)
                });
            if let Some(row) = row {
                if !row["ClientIPAddress"].is_null() {
                    bail!("USB importer is still connected; safe detach acknowledgement required")
                };
                if let Some(guid) = row["PersistedGuid"].as_str() {
                    run(
                        &tool("usbipd").context("usbipd-win not installed")?,
                        &["unbind", "--guid", guid],
                    )?;
                }
            } else if !known_guid.is_empty() {
                run(
                    &tool("usbipd").context("usbipd-win not installed")?,
                    &["unbind", "--guid", &known_guid],
                )?;
            }
            export_locks().lock().unwrap().remove(&fingerprint);
            Ok(json!({"unbound":true}))
        }
        UsbOperation::Attach {
            port,
            bus_id,
            device,
        } => {
            if !bus_id.chars().all(|c| c.is_ascii_digit() || c == '-')
                || bus_id.len() > 31
                || port == 0
            {
                bail!("invalid USB tunnel endpoint")
            };
            let before: HashSet<_> = enumerate()?.into_iter().map(|d| d.instance_id).collect();
            let output = run(
                &tool("usbip").context("usbip-win2 not installed")?,
                &[
                    "--tcp-port",
                    &port.to_string(),
                    "attach",
                    "--remote",
                    "127.0.0.1",
                    "-b",
                    &bus_id,
                    "--once",
                    "--terse",
                ],
            )?;
            let port = output
                .trim()
                .parse::<u32>()
                .context("usbip attach did not return a port number")?;
            let start = Instant::now();
            let imported = loop {
                if let Some(d) = enumerate()?.into_iter().find(|d| {
                    !before.contains(&d.instance_id)
                        && d.vid == device.vid
                        && d.pid == device.pid
                        && (device.serial.is_none() || device.serial == d.serial)
                }) {
                    break d;
                };
                if start.elapsed() > Duration::from_secs(3) {
                    let _ = run(
                        &tool("usbip").context("usbip-win2 not installed")?,
                        &["detach", "--port", &port.to_string()],
                    );
                    bail!("imported device identity did not enumerate")
                };
                std::thread::sleep(Duration::from_millis(100));
            };
            Ok(json!({"port":port,"attached":true,"instance_id":imported.instance_id}))
        }
        UsbOperation::Detach { port, instance_id } => {
            if port == 0 || port > 65535 {
                bail!("invalid imported USB port")
            };
            let d = enumerate()?
                .into_iter()
                .find(|d| d.instance_id == instance_id)
                .context("imported device disappeared before safe detach")?;
            let _volumes = if d.storage {
                unsafe { safe_volumes(&d)? }
            } else {
                vec![]
            };
            run(
                &tool("usbip").context("usbip-win2 not installed")?,
                &["detach", "--port", &port.to_string()],
            )?;
            Ok(json!({"detached":true}))
        }
    }
}

/// Notifications are kernel callbacks; they enqueue a change and never enumerate in the callback.
pub struct DeviceNotifications {
    handle: HCMNOTIFICATION,
    context: *mut tokio::sync::mpsc::Sender<()>,
}
unsafe impl Send for DeviceNotifications {}
unsafe impl Sync for DeviceNotifications {}
unsafe extern "system" fn changed(
    _: HCMNOTIFICATION,
    context: *const std::ffi::c_void,
    _: CM_NOTIFY_ACTION,
    _: *const CM_NOTIFY_EVENT_DATA,
    _: u32,
) -> u32 {
    let tx = &*(context as *const tokio::sync::mpsc::Sender<()>);
    let _ = tx.try_send(());
    0
}
impl DeviceNotifications {
    pub fn register(tx: tokio::sync::mpsc::Sender<()>) -> Result<Self> {
        unsafe {
            let context = Box::into_raw(Box::new(tx));
            let filter = CM_NOTIFY_FILTER {
                cbSize: std::mem::size_of::<CM_NOTIFY_FILTER>() as u32,
                Flags: CM_NOTIFY_FILTER_FLAG_ALL_INTERFACE_CLASSES,
                FilterType: CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE,
                ..Default::default()
            };
            let mut handle = HCMNOTIFICATION::default();
            let result =
                CM_Register_Notification(&filter, Some(context.cast()), Some(changed), &mut handle);
            if result != CR_SUCCESS {
                drop(Box::from_raw(context));
                bail!("CM_Register_Notification: {}", result.0)
            };
            Ok(Self { handle, context })
        }
    }
}
impl Drop for DeviceNotifications {
    fn drop(&mut self) {
        unsafe {
            let result = CM_Unregister_Notification(self.handle);
            if result == CR_SUCCESS {
                drop(Box::from_raw(self.context))
            } else {
                tracing::error!(event = "usb_notification_unregister", code = result.0);
            }
        }
    }
}

pub struct NativeUsb {
    state_dir: PathBuf,
    helper: std::sync::Mutex<Option<Handle>>,
}
// HANDLE is used only for waiting/closing under the mutex, never as a raw Rust pointer.
unsafe impl Send for NativeUsb {}
unsafe impl Sync for NativeUsb {}
impl NativeUsb {
    pub fn new(state_dir: PathBuf) -> Self {
        Self {
            state_dir,
            helper: std::sync::Mutex::new(None),
        }
    }
    fn elevated(&self, operation: UsbOperation) -> Result<Value> {
        use windows::Win32::UI::Shell::*;
        use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
        let mut guard = self.helper.lock().unwrap();
        if guard.as_ref().is_some_and(|h| unsafe {
            windows::Win32::System::Threading::WaitForSingleObject(h.0, 0) == WAIT_OBJECT_0
        }) {
            guard.take();
        }
        let helper_available = unsafe {
            windows::Win32::System::Pipes::WaitNamedPipeW(w!(r"\\.\pipe\tunakvm-helper"), 50)
                .as_bool()
        };
        if guard.is_none() && !helper_available {
            unsafe {
                let exe = std::env::current_exe()?
                    .parent()
                    .context("exe directory")?
                    .join("tunakvm-helper.exe");
                let file = HSTRING::from(exe.as_os_str());
                let params = HSTRING::from(format!(
                    "--auto-exit-secs 120 --state-dir \"{}\"",
                    self.state_dir.display()
                ));
                let mut info = SHELLEXECUTEINFOW {
                    cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
                    fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
                    lpVerb: w!("runas"),
                    lpFile: PCWSTR(file.as_ptr()),
                    lpParameters: PCWSTR(params.as_ptr()),
                    nShow: SW_HIDE.0,
                    ..Default::default()
                };
                ShellExecuteExW(&mut info).context("USB helper elevation declined or failed")?;
                if info.hProcess.is_invalid() {
                    bail!("helper process handle unavailable")
                };
                *guard = Some(Handle(info.hProcess));
            }
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        runtime.block_on(async {
            use tokio::net::windows::named_pipe::ClientOptions;
            let until = tokio::time::Instant::now() + Duration::from_secs(5);
            let mut pipe = loop {
                match ClientOptions::new().open(r"\\.\pipe\tunakvm-helper") {
                    Ok(p) => break p,
                    Err(e) if tokio::time::Instant::now() < until => {
                        let _ = e;
                        tokio::time::sleep(Duration::from_millis(50)).await
                    }
                    Err(e) => return Err(e.into()),
                }
            };
            if guard.is_none() {
                use std::os::windows::io::AsRawHandle;
                let mut pid = 0;
                unsafe {
                    windows::Win32::System::Pipes::GetNamedPipeServerProcessId(
                        HANDLE(pipe.as_raw_handle()),
                        &mut pid,
                    )?;
                    *guard = Some(Handle(windows::Win32::System::Threading::OpenProcess(
                        windows::Win32::System::Threading::PROCESS_SYNCHRONIZE,
                        false,
                        pid,
                    )?));
                }
            }
            // Helper and daemon use identical bounded framing; no shell text crosses IPC.
            let bytes = serde_json::to_vec(&operation)?;
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            pipe.write_u32_le(bytes.len() as u32).await?;
            pipe.write_all(&bytes).await?;
            let value: Value = tokio::time::timeout(Duration::from_secs(12), async {
                let n = pipe.read_u32_le().await?;
                if n == 0 || n > 262144 {
                    bail!("invalid helper response")
                };
                let mut bytes = vec![0; n as usize];
                pipe.read_exact(&mut bytes).await?;
                Ok::<Value, anyhow::Error>(serde_json::from_slice(&bytes)?)
            })
            .await??;
            if let Some(e) = value.get("error") {
                bail!("USB helper: {e}")
            };
            Ok(value["result"].clone())
        })
    }
}
impl UsbService for NativeUsb {
    fn devices(&self) -> Result<Vec<UsbDevice>> {
        enumerate()
    }
    fn execute(&self, o: UsbOperation) -> Result<Value> {
        if matches!(o, UsbOperation::Shutdown) && self.helper.lock().unwrap().is_none() {
            return Ok(json!({"stopped":true,"started":false}));
        }
        match o {
            UsbOperation::Readiness => readiness(),
            UsbOperation::State => state(),
            _ => self.elevated(o),
        }
    }
}
