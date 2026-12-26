//! The supervisor never opens a network socket or reads user configuration.
use super::session::{decide, Action};
use anyhow::{Context, Result};
use std::{
    ffi::OsString,
    os::windows::ffi::OsStrExt,
    sync::mpsc,
    time::{Duration, Instant},
};
use windows::{
    core::{PCWSTR, PWSTR},
    Win32::{
        Foundation::*,
        System::{Environment::*, RemoteDesktop::*, Threading::*},
    },
};
use windows_service::{
    define_windows_service,
    service::*,
    service_control_handler::{self, ServiceControlHandlerResult as Reply},
    service_dispatcher,
    service_manager::*,
};
const NAME: &str = "TunaKVM";
define_windows_service!(entry, service_main);
fn manager(access: ServiceManagerAccess) -> Result<ServiceManager> {
    Ok(ServiceManager::local_computer(
        None::<&str>,
        ServiceManagerAccess::CONNECT | access,
    )?)
}
pub fn command(arg: &str) -> Result<()> {
    if arg == "--service" {
        return Ok(service_dispatcher::start(NAME, entry)?);
    }
    if arg == "--install-service" {
        anyhow::ensure!(
            tunakvm_platform::windows::profile::provisioned(),
            "run provision_windows_service.ps1 first"
        );
        let path = std::env::current_exe()?.canonicalize()?;
        let root =
            std::path::PathBuf::from(std::env::var_os("ProgramFiles").context("ProgramFiles")?)
                .canonicalize()?;
        anyhow::ensure!(
            path.starts_with(&root),
            "install the signed binaries under Program Files first"
        );
        let info = ServiceInfo {
            name: NAME.into(),
            display_name: "TunaKVM Session Manager".into(),
            service_type: ServiceType::OWN_PROCESS,
            start_type: ServiceStartType::AutoStart,
            error_control: ServiceErrorControl::Normal,
            executable_path: path,
            launch_arguments: vec!["--service".into()],
            dependencies: vec![],
            account_name: None,
            account_password: None,
        };
        manager(ServiceManagerAccess::CREATE_SERVICE)?
            .create_service(&info, ServiceAccess::QUERY_STATUS)?;
        return Ok(());
    }
    let access = match arg {
        "--start-service" => ServiceAccess::START,
        "--stop-service" => ServiceAccess::STOP,
        "--uninstall-service" => ServiceAccess::STOP | ServiceAccess::DELETE,
        _ => anyhow::bail!("unknown service option"),
    };
    let svc = manager(ServiceManagerAccess::empty())?
        .open_service(NAME, access | ServiceAccess::QUERY_STATUS)?;
    let start = arg == "--start-service";
    let goal = if start {
        ServiceState::Running
    } else {
        ServiceState::Stopped
    };
    let state = svc.query_status()?.current_state;
    if start && state == ServiceState::Stopped {
        svc.start::<&str>(&[])?
    }
    if !start && state == ServiceState::Running {
        svc.stop()?;
    }
    let end = Instant::now() + Duration::from_secs(20);
    while svc.query_status()?.current_state != goal {
        anyhow::ensure!(Instant::now() < end, "service transition timed out");
        std::thread::sleep(Duration::from_millis(150));
    }
    if arg == "--uninstall-service" {
        svc.delete()?
    }
    Ok(())
}
fn service_main(_: Vec<OsString>) {
    if let Err(e) = supervise() {
        tracing::error!(error=?e,"supervisor failed")
    }
}
fn supervise() -> Result<()> {
    let (tx, rx) = mpsc::channel();
    let status = service_control_handler::register(NAME, move |event| {
        let stop = match event {
            ServiceControl::Interrogate => return Reply::NoError,
            ServiceControl::Stop | ServiceControl::Shutdown => true,
            ServiceControl::SessionChange(_) => false,
            _ => return Reply::NotImplemented,
        };
        let _ = tx.send(stop);
        Reply::NoError
    })?;
    let report = |state| {
        let pending = matches!(
            state,
            ServiceState::StartPending | ServiceState::StopPending
        );
        status.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted: if state == ServiceState::Running {
                ServiceControlAccept::STOP
                    | ServiceControlAccept::SHUTDOWN
                    | ServiceControlAccept::SESSION_CHANGE
            } else {
                ServiceControlAccept::empty()
            },
            exit_code: ServiceExitCode::Win32(0),
            checkpoint: u32::from(pending),
            wait_hint: if pending {
                Duration::from_secs(6)
            } else {
                Duration::ZERO
            },
            process_id: None,
        })
    };
    report(ServiceState::StartPending)?;
    anyhow::ensure!(
        tunakvm_platform::windows::profile::provisioned(),
        "missing protected machine directories"
    );
    let logs = std::path::PathBuf::from(std::env::var_os("ProgramData").context("ProgramData")?)
        .join("TunaKVM/logs");
    let file = tracing_appender::rolling::RollingFileAppender::builder()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("service")
        .max_log_files(7)
        .build(logs)?;
    tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(file)
        .init();
    report(ServiceState::Running)?;
    tracing::info!("session supervisor running");
    let mut worker: Option<(u32, Owned)> = None;
    let mut retry = Instant::now();
    let mut delay = 1;
    let mut stopping = false;
    let mut launched = Instant::now();
    loop {
        let id = unsafe { WTSGetActiveConsoleSessionId() };
        if let Some((session, h)) = &worker {
            if unsafe { WaitForSingleObject(h.0, 0) } == WAIT_OBJECT_0 {
                let mut code = 0;
                let _ = unsafe { GetExitCodeProcess(h.0, &mut code) };
                if launched.elapsed() >= Duration::from_secs(30) || code == 0 {
                    delay = 1;
                }
                tracing::info!(session, code, delay, "worker exited");
                worker = None;
                retry = Instant::now() + Duration::from_secs(delay);
                delay = (delay * 2).min(30);
            }
        }
        match decide(
            id,
            worker.as_ref().map(|w| w.0),
            stopping,
            Instant::now() >= retry,
        ) {
            Action::Stop => {
                let (session, h) = worker.take().unwrap();
                tracing::info!(session, "waiting for worker cleanup");
                unsafe {
                    if WaitForSingleObject(h.0, 2500) != WAIT_OBJECT_0 {
                        tracing::warn!(session, "worker cleanup timeout");
                        TerminateProcess(h.0, 1)?;
                        anyhow::ensure!(
                            WaitForSingleObject(h.0, 1500) == WAIT_OBJECT_0,
                            "worker still running"
                        );
                    }
                }
                retry = Instant::now();
                continue;
            }
            Action::Launch(session) => match launch(session) {
                Ok(h) => {
                    worker = Some((session, h));
                    launched = Instant::now();
                    tracing::info!(session, "worker started")
                }
                Err(e) => {
                    tracing::warn!(session,error=?e,delay,"waiting for signed-in user and profile");
                    retry = Instant::now() + Duration::from_secs(delay);
                    delay = (delay * 2).min(30)
                }
            },
            _ => {}
        }
        if stopping {
            break;
        }
        match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(true) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                stopping = true;
                report(ServiceState::StopPending)?
            }
            Ok(false) => {
                retry = Instant::now();
                delay = 1;
                tracing::info!(id, "session change")
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    tracing::info!("session supervisor stopped");
    report(ServiceState::Stopped)?;
    Ok(())
}
struct Owned(HANDLE);
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
fn launch(session: u32) -> Result<Owned> {
    let exe = std::env::current_exe()?;
    let path: Vec<_> = exe.as_os_str().encode_wide().chain([0]).collect();
    let mut args: Vec<_> = format!(
        "tunakvm-daemon.exe --worker {} {}",
        std::process::id(),
        session
    )
    .encode_utf16()
    .chain([0])
    .collect();
    let mut desktop: Vec<_> = "winsta0\\default\0".encode_utf16().collect();
    let startup = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as _,
        lpDesktop: PWSTR(desktop.as_mut_ptr()),
        ..Default::default()
    };
    unsafe {
        let mut token = HANDLE::default();
        WTSQueryUserToken(session, &mut token).context("WTSQueryUserToken")?;
        let token = Owned(token);
        let mut env = std::ptr::null_mut();
        CreateEnvironmentBlock(&mut env, Some(token.0), false)?;
        let mut process = PROCESS_INFORMATION::default();
        let result = CreateProcessAsUserW(
            Some(token.0),
            PCWSTR(path.as_ptr()),
            Some(PWSTR(args.as_mut_ptr())),
            None,
            None,
            false,
            CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
            Some(env),
            PCWSTR::null(),
            &startup,
            &mut process,
        );
        let _ = DestroyEnvironmentBlock(env);
        result.context("create user worker")?;
        let _thread = Owned(process.hThread);
        Ok(Owned(process.hProcess))
    }
}
pub fn active(pid: u32, session: u32) -> Result<bool> {
    let state = manager(ServiceManagerAccess::empty())?
        .open_service(NAME, ServiceAccess::QUERY_STATUS)?
        .query_status()?;
    let mut own = 0;
    unsafe {
        ProcessIdToSessionId(GetCurrentProcessId(), &mut own)?;
    }
    Ok(own == session
        && unsafe { WTSGetActiveConsoleSessionId() } == session
        && state.current_state == ServiceState::Running
        && state.process_id == Some(pid))
}
pub async fn detached(owner: Option<(u32, u32)>) {
    let Some((pid, id)) = owner else {
        return std::future::pending().await;
    };
    loop {
        tokio::time::sleep(Duration::from_millis(350)).await;
        if !active(pid, id).unwrap_or(false) {
            return;
        }
    }
}
