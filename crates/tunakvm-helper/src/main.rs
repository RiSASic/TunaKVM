#[cfg(windows)]
use anyhow::Context;
use anyhow::{bail, Result};
#[cfg(windows)]
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    use tunakvm_platform::{
        services::UsbOperation,
        traits::LocalListener,
        windows::{ipc::PipeListener, usbip},
    };
    use tunakvm_protocol::transport::{read_frame, write_frame};
    let raw: Vec<String> = std::env::args().skip(1).collect();
    if raw.first().is_some_and(|a| a == "--watchdog-pid") {
        let mut args = raw.into_iter();
        let (mut pid, mut seconds, mut audio, mut ready) = (None, None, None, None);
        while let Some(option) = args.next() {
            let value = args.next().context("missing watchdog option value")?;
            match option.as_str() {
                "--watchdog-pid" if pid.is_none() => pid = Some(value.parse::<u32>()?),
                "--auto-exit-secs" if seconds.is_none() => seconds = Some(value.parse::<u64>()?),
                "--audio-recovery" if audio.is_none() => {
                    audio = Some(std::path::PathBuf::from(value))
                }
                "--ready-file" if ready.is_none() => ready = Some(std::path::PathBuf::from(value)),
                _ => bail!("invalid or duplicate watchdog option"),
            }
        }
        let result = tunakvm_platform::windows::watchdog::monitor(
            pid.context("watchdog pid required")?,
            seconds,
            &audio.context("audio recovery path required")?,
            &ready.context("ready path required")?,
        )?;
        println!("{result}");
        return Ok(());
    }
    let mut args = raw.into_iter();
    let (mut seconds, mut state) = (None, None);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--version" => {
                println!(
                    "tunakvm-helper {} restricted local USB/IP",
                    env!("CARGO_PKG_VERSION")
                );
                return Ok(());
            }
            "--auto-exit-secs" => {
                seconds = Some(args.next().context("lifetime required")?.parse::<u64>()?)
            }
            "--state-dir" => {
                state = Some(std::path::PathBuf::from(
                    args.next().context("state directory required")?,
                ))
            }
            _ => bail!("unknown helper argument"),
        }
    }
    let seconds = seconds.context("helper requires --auto-exit-secs")?;
    if !(1..=3600).contains(&seconds) {
        bail!("helper lifetime outside 1..3600")
    };
    let state = state.context("--state-dir required")?;
    let mut isolation = tunakvm_platform::windows::usb_isolation::ServerIsolation::new()?;
    let mut listener = PipeListener::named(r"\\.\pipe\tunakvm-helper")?;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(seconds);
    struct Owned {
        bound: std::collections::HashSet<String>,
        imports: std::collections::BTreeMap<u32, String>,
    }
    impl Drop for Owned {
        fn drop(&mut self) {
            for (port, instance_id) in &self.imports {
                if let Err(e) = usbip::execute(UsbOperation::Detach {
                    port: *port,
                    instance_id: instance_id.clone(),
                }) {
                    eprintln!("helper safe detach cleanup refused: {e:#}");
                }
            }
            for fingerprint in &self.bound {
                if let Err(e) = usbip::execute(UsbOperation::Unbind {
                    fingerprint: fingerprint.clone(),
                }) {
                    eprintln!("helper export cleanup refused: {e:#}");
                }
            }
        }
    }
    let mut owned = Owned {
        bound: Default::default(),
        imports: Default::default(),
    };
    loop {
        let mut io =
            tokio::select! {r=listener.accept()=>r?,_=tokio::time::sleep_until(deadline)=>break};
        let request: UsbOperation = match tokio::time::timeout(
            std::time::Duration::from_secs(2),
            read_frame(&mut io),
        )
        .await
        {
            Ok(Ok(r)) => r,
            _ => continue,
        };
        if matches!(request, UsbOperation::ProbeIsolation) {
            let response = match isolation.ensure_server() {
                Ok(()) => {
                    serde_json::json!({"result":{"loopback_server_ready":true,"non_loopback_blocked_by_wfp":true}})
                }
                Err(e) => serde_json::json!({"error":format!("{e:#}")}),
            };
            write_frame(&mut io, &response).await?;
            continue;
        }
        if matches!(request, UsbOperation::Shutdown) {
            if owned.bound.is_empty() && owned.imports.is_empty() {
                write_frame(&mut io, &serde_json::json!({"result":{"stopped":true}})).await?;
                break;
            }
            write_frame(&mut io,&serde_json::json!({"error":"active USB ownership must be safely released before helper shutdown"})).await?;
            continue;
        }
        let allowed: Result<()> = (|| {
            if let UsbOperation::Bind { fingerprint } = &request {
                let permissions: std::collections::BTreeMap<String, bool> = serde_json::from_slice(
                    &std::fs::read(state.join("usb_authorizations.json"))
                        .context("no USB authorizations; default deny")?,
                )?;
                if permissions.get(fingerprint) != Some(&true) {
                    bail!("USB device not authorized")
                }
            }
            Ok(())
        })();
        let allowed = allowed.and_then(|_| {
            if matches!(request, UsbOperation::Bind { .. }) {
                isolation.ensure_server()?;
            }
            Ok(())
        });
        let copy = request.clone();
        let result = match allowed {
            Ok(()) => tokio::task::spawn_blocking(move || usbip::execute(copy)).await?,
            Err(e) => Err(e),
        };
        if result.is_ok() {
            match request {
                UsbOperation::Bind { fingerprint } => {
                    owned.bound.insert(fingerprint);
                }
                UsbOperation::Unbind { fingerprint } => {
                    owned.bound.remove(&fingerprint);
                }
                UsbOperation::Attach { .. } => {
                    if let Ok(v) = &result {
                        if let (Some(port), Some(instance)) =
                            (v["port"].as_u64(), v["instance_id"].as_str())
                        {
                            owned.imports.insert(port as u32, instance.into());
                        }
                    }
                }
                UsbOperation::Detach { port, .. } => {
                    owned.imports.remove(&port);
                }
                _ => {}
            }
        }
        let reply = match result {
            Ok(v) => serde_json::json!({"result":v}),
            Err(e) => serde_json::json!({"error":format!("{e:#}")}),
        };
        let _ = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            write_frame(&mut io, &reply),
        )
        .await;
    }
    drop(owned);
    Ok(())
}
#[cfg(not(windows))]
fn main() -> Result<()> {
    bail!("USB/IP helper requires Windows")
}
