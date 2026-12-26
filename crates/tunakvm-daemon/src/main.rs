#[cfg(windows)]
mod service;
#[cfg(any(windows,test))]
mod session;
#[cfg(windows)]
mod diagnostics;
#[cfg(windows)]
use anyhow::Context;
use anyhow::Result;
#[cfg(windows)]
fn main() -> Result<()> {
    let mut owner = None;
    let first = std::env::args().nth(1).unwrap_or_default();
    if first.ends_with("-service") {
        anyhow::ensure!(std::env::args().count()==2,"unexpected service arguments");
        return service::command(&first);
    }
    // Must precede runtime, window, and display initialization.
    tunakvm_platform::windows::input::dpi_init()?;
    let mut args = std::env::args().skip(1);
    let (mut config, mut lifetime, mut test_rpc) = (None, None, false);
    let mut debug_watchdog=None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--worker" => {
                let pid=args.next().context("missing supervisor")?.parse()?;
                let session=args.next().context("missing session")?.parse()?;
                anyhow::ensure!(std::env::args().count()==4 && service::active(pid,session)?,"inactive supervisor");
                owner=Some((pid,session));
                let root=tunakvm_platform::windows::profile::data_dir()?;
                config=Some(root.join("config.toml").into_os_string().into_string().map_err(|_|anyhow::anyhow!("invalid profile path"))?);
            }
            "--config" => config = Some(args.next().context("--config requires path")?),
            "--auto-exit-secs" => {
                lifetime = Some(args.next().context("missing lifetime")?.parse::<u64>()?)
            }
            "--debug-watchdog-secs" => {
                let seconds=args.next().context("missing watchdog duration")?.parse::<u64>()?;
                anyhow::ensure!((1..=3600).contains(&seconds),"debug-watchdog-secs outside 1..3600");
                debug_watchdog=Some(seconds);
            }
            "--enable-test-rpc" => test_rpc = true,
            _ => anyhow::bail!("unknown option {a}"),
        }
    }
    if let Some(seconds) = lifetime {
        if !(1..=3600).contains(&seconds) {
            anyhow::bail!("auto-exit-secs outside 1..3600");
        }
    }

    let log = tracing_appender::non_blocking(std::io::stdout());
    let (writer, _log_guard) = log;
    use tracing_subscriber::prelude::*;
    let targets = std::env::var("RUST_LOG")
        .unwrap_or_else(|_| "info".into())
        .parse::<tracing_subscriber::filter::Targets>()
        .context("RUST_LOG module filter")?;
    let (health,_health_guard)=match diagnostics::open(owner.is_some()){
        Ok((layer,guard))=>(Some(layer),Some(guard)),
        Err(error)=>{eprintln!("health log unavailable: {error}");(None,None)}
    };
    tracing_subscriber::registry().with(health)
        .with(
            tracing_subscriber::fmt::layer()
                .json()
                .with_writer(writer)
                .with_filter(targets),
        )
        .init();
    let config = tunakvm_core::config::Config::load(std::path::Path::new(
        &config.context("--config required")?,
    )).inspect_err(|_| tracing::error!(event="input_config_failed", reason="invalid_or_unavailable_profile"))?;
    let runtime=tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(512 * 1024)
        .enable_all()
        .build()?;
    let result=runtime.block_on(run(config, lifetime, test_rpc, debug_watchdog, owner));
    // Native cleanup has its own barrier. Detached discovery or driver calls
    // must not keep the process alive during Runtime::drop.
    runtime.shutdown_timeout(std::time::Duration::from_millis(20));
    result
}
#[cfg(windows)]
async fn run(
    config: tunakvm_core::config::Config,
    seconds: Option<u64>,
    test_rpc: bool,
    debug_watchdog: Option<u64>,
    owner: Option<(u32,u32)>,
) -> Result<()> {
    use tunakvm_platform::{
        traits::Desktop,
        windows::{input::Native, ipc::PipeListener},
    };
    let (tx, rx) = tokio::sync::mpsc::channel(1024);
    let native = Native::start(
        tx,
        config.edge.clone(),
        config.edge_dwell_ms,
        config.edge_max_speed,
        config
            .scenes
            .values()
            .filter_map(|s| s.hotkey.clone())
            .collect(),
    )?;
    if let Some(seconds)=debug_watchdog {native.debug_watchdog(seconds);}
    struct Guard(std::sync::Arc<Native>);
    impl Drop for Guard {
        fn drop(&mut self) {
            self.0.stop();
        }
    }
    let _guard = Guard(native.clone());
    let (cert, key) = tunakvm_core::config::identity(
        &config.identity_dir,
        |b| native.protect_secret(b),
        |b| native.unprotect_secret(b),
    )?;
    let trusted = config
        .trusted_peers
        .iter()
        .map(|p| std::fs::read(&p.certificate))
        .collect::<std::io::Result<Vec<_>>>()?;
    let endpoint = tunakvm_protocol::transport::endpoint(config.listen, &cert, &key, &trusted)?;
    // The external helper must hold our process handle before any display/audio mutation.
    let audio_recovery = std::fs::canonicalize(&config.identity_dir)?.join(format!(
        "audio-recovery-{}-{}.json",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    let watchdog_ready = audio_recovery.with_extension("ready");
    std::env::set_var("TUNAKVM_AUDIO_RECOVERY", &audio_recovery);
    let helper = std::env::current_exe()?.with_file_name("tunakvm-helper.exe");
    let watchdog_log = std::fs::File::create(audio_recovery.with_extension("watchdog.log"))?;
    let mut watchdog_command = std::process::Command::new(helper);
    watchdog_command
        .args([
            "--watchdog-pid",
            &std::process::id().to_string(),
            "--audio-recovery",
        ])
        .arg(&audio_recovery)
        .arg("--ready-file")
        .arg(&watchdog_ready)
        .stdout(watchdog_log.try_clone()?)
        .stderr(watchdog_log);
    if let Some(seconds) = seconds {
        watchdog_command.args(["--auto-exit-secs", &(seconds + 5).to_string()]);
    }
    let mut watchdog = watchdog_command.spawn()?;
    let ready_deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while !watchdog_ready.exists() {
        if watchdog.try_wait()?.is_some() || std::time::Instant::now() >= ready_deadline {
            let _ = watchdog.kill();
            anyhow::bail!("external watchdog failed to arm");
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    tracing::info!(event="watchdog_ready");
    let listener = PipeListener::new()?;
    let (stop, _) = tokio::sync::watch::channel(false);
    let app = tunakvm_core::runtime::App::new(
        tunakvm_protocol::transport::fingerprint(&cert),
        native.clone(),
        config,
        test_rpc,
        stop,
    );
    app.attach_endpoint_identity(endpoint.clone(), cert, key);
    if !app.config.peer_edges.is_empty() {
        native.set_edges(app.config.peer_edges.values().cloned().collect())?;
    }
    let _ = app
        .video
        .service
        .set(tunakvm_platform::windows::video::NativeVideo::new());
    let _ = app
        .scene
        .display
        .set(tunakvm_platform::windows::ddcci::NativeDisplay::start(
            app.config.displays.clone(),
        )?);
    let (usb_tx, usb_rx) = tokio::sync::mpsc::channel(8);
    let _usb_notifications =
        tunakvm_platform::windows::usbip::DeviceNotifications::register(usb_tx)?;
    let usb_events = tokio::spawn(app.clone().usb_device_events(usb_rx));
    app.usb
        .load(&app.config.identity_dir.join("usb_authorizations.json"))?;
    let _ = app.usb.service.set(std::sync::Arc::new(
        tunakvm_platform::windows::usbip::NativeUsb::new(std::fs::canonicalize(
            &app.config.identity_dir,
        )?),
    ));
    let (audio_tx, audio_rx) = tokio::sync::mpsc::channel(64);
    let _ = app.audio.factory.set(std::sync::Arc::new(tunakvm_platform::windows::opus::Opus::open));
    let restore=app.clone();
    let audio_setup=tokio::spawn(async move {
        let mut delay=1;
        loop{
            if restore.stopping.load(std::sync::atomic::Ordering::Acquire){return;}
            if restore.audio.service.get().is_none(){
                match tunakvm_platform::windows::wasapi::NativeAudio::start(audio_tx.clone()){
                    Ok(audio)=>{let _=restore.audio.service.set(audio);}
                    Err(error)=>tracing::warn!(event="audio_worker_retry",%error),
                }
            }
            if restore.audio.service.get().is_some(){
                let app=restore.clone();
                match tokio::task::spawn_blocking(move||app.restore_audio_preferences()).await{
                    Ok(Ok(()))=>return,
                    Ok(Err(error))=>tracing::warn!(event="audio_restore_retry",%error),
                    Err(error)=>tracing::warn!(event="audio_restore_worker_failed",%error),
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(delay)).await;
            delay=(delay*2).min(20);
        }
    });
    let mic_app=app.clone();
    let mic_task=tokio::spawn(async move{
        loop{
            match PipeListener::named(r"\\.\pipe\tunakvm-microphone"){
                Ok(listener)=>{let _=tunakvm_core::modules::audio::microphone_bridge(listener,mic_app.clone()).await;}
                Err(error)=>tracing::warn!(event="microphone_pipe_retry",%error),
            }
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
    });
    let audio_task = tokio::spawn(app.clone().audio_events(audio_rx));
    let clipboard_task = if app.config.clipboard.enabled {
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        let clipboard = tunakvm_platform::windows::ole_clipboard::NativeClipboard::start(
            tx,
            app.config.clipboard.cache_fallback,
        )?;
        app.clipboard
            .service
            .set(clipboard)
            .map_err(|_| anyhow::anyhow!("clipboard initialized twice"))?;
        Some(tokio::spawn(app.clone().clipboard_events(rx)))
    } else {
        None
    };
    let discovery = tokio::spawn(tunakvm_protocol::discovery::respond(
        app.node_id.clone(),
        app.config.listen.port(),
        serde_json::to_value(app.capabilities()?)?,
        app.shutdown.subscribe(),
    ));
    let mut events = tokio::spawn(app.clone().events(rx));
    let mut network = tokio::spawn(app.clone().network(endpoint.clone()));
    spawn_windows_wake_and_net_monitors(app.clone());
    let mut ipc = tokio::spawn(tunakvm_core::ipc::serve(listener, app.clone()));
    // Active capture is sampled at 1 ms. The native lease watchdog also runs while idle.
    let motion_app = app.clone();
    let motion_native = native.clone();
    let mut motion = tokio::spawn(async move {
        loop {
            if !motion_app.remote_active() {
                motion_app.focus_notify.notified().await;
                continue;
            }
            tokio::select! {_=tokio::time::sleep(std::time::Duration::from_millis(1))=>{},_=motion_app.focus_notify.notified()=>{continue;}}
            if motion_native.disabled() {
                let _ = motion_app.release("emergency_latch");
                continue;
            }
            let generation=motion_native.input_generation();
            let (dx, dy) = motion_native.take_motion();
            if dx != 0 || dy != 0 {
                if let Err(e) =
                    motion_app.send_captured(generation,tunakvm_platform::traits::Packet::Motion { dx, dy })
                {
                    tracing::warn!(event="motion_send",error=%e);
                    let _ = motion_app.release("motion_error");
                }
            }
        }
    });
    let safety_app = app.clone();
    let video_safety = tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_millis(100));
        loop {
            tick.tick().await;
            if safety_app
                .video
                .ready
                .load(std::sync::atomic::Ordering::Acquire)
                && safety_app.takeover_active()
                && (safety_app.platform.status().emergency_latched
                    || safety_app
                        .video
                        .active
                        .lock()
                        .unwrap()
                        .values()
                        .any(|a| a.service.status()["running"] == false))
            {
                let _ = safety_app.release("video_safety");
            }
        }
    });
    let startup_app = app.clone();
    let startup_mode = tokio::spawn(async move {
        if startup_app.config.mode == tunakvm_core::config::CoreMode::Takeover {
            if let Some(target) = startup_app.config.takeover_target.clone() {
                for _ in 0..100 {
                    if startup_app.peer_connection(&target).is_ok() {
                        if let Err(e) = startup_app
                            .mode_set(serde_json::json!({"mode":"takeover","target":target}))
                            .await
                        {
                            tracing::warn!(event="startup_takeover_failed",error=%e);
                        }
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
            }
        }
    });
    tracing::info!(event="daemon_ready",node=%app.node_id,auto_exit_secs=?seconds);
    let mut stop = app.shutdown.subscribe();
    let timer = async {
        match seconds {
            Some(s) => tokio::time::sleep(std::time::Duration::from_secs(s)).await,
            None => std::future::pending::<()>().await,
        }
    };
    let watchdog_liveness = async {
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            if let Some(status) = watchdog.try_wait()? {
                anyhow::bail!("external watchdog exited unexpectedly: {status}");
            }
        }
        #[allow(unreachable_code)]
        Ok::<(), anyhow::Error>(())
    };
    let lifecycle_error = tokio::select! {
        _=timer=>None,
        _=service::detached(owner)=>None,
        r=tokio::signal::ctrl_c(), if owner.is_none()=>r.err().map(anyhow::Error::from),
        r=&mut ipc=>match r {Ok(Ok(()))=>None,Ok(Err(e))=>Some(e),Err(e)=>Some(e.into())},
        _=stop.wait_for(|stopping| *stopping)=>None,
        r=watchdog_liveness=>r.err(),
        r=&mut events=>Some(anyhow::anyhow!("desktop event worker stopped: {r:?}")),
        r=&mut network=>Some(anyhow::anyhow!("network worker stopped: {r:?}")),
        r=&mut motion=>Some(anyhow::anyhow!("motion worker stopped: {r:?}")),
    };

    app.stopping
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let exiting=std::time::Instant::now();
    std::thread::spawn(||{
        std::thread::sleep(std::time::Duration::from_millis(230));
        std::process::exit(124);
    });
    native.stop();
    tracing::info!(event="input_shutdown",elapsed_us=exiting.elapsed().as_micros() as u64);
    let released = app.release("shutdown");
    let usb_cleanup = app.usb_shutdown().await;
    let _ = app.shutdown.send(true);
    endpoint.close(0u32.into(), b"shutdown");
    audio_setup.abort();
    if let Some(service) = app.audio.service.get() {
        service.stop()?;
    }
    audio_task.abort();
    mic_task.abort();
    usb_events.abort();
    if let Some(service) = app.clipboard.service.get() {
        service.stop()?;
    }
    if let Some(task) = clipboard_task {
        task.abort();
    }
    discovery.abort();
    events.abort();
    network.abort();
    motion.abort();
    video_safety.abort();
    startup_mode.abort();
    ipc.abort();
    released?;
    usb_cleanup?;
    if let Some(error) = lifecycle_error {
        return Err(error);
    }
    tracing::info!(event = "daemon_exit",elapsed_us=exiting.elapsed().as_micros() as u64);
    Ok(())
}

#[cfg(windows)]
fn spawn_windows_wake_and_net_monitors(app: std::sync::Arc<tunakvm_core::runtime::App>) {
    // 1. Network interface / IP address change monitor via Windows NotifyAddrChange (iphlpapi.dll).
    let net_app = app.clone();
    std::thread::Builder::new()
        .name("tunakvm-net-watch".into())
        .spawn(move || {
            #[link(name = "iphlpapi")]
            unsafe extern "system" {
                fn NotifyAddrChange(handle: *mut core::ffi::c_void, overlapped: *mut core::ffi::c_void) -> u32;
            }
            loop {
                if net_app.stopping.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                let rc = unsafe { NotifyAddrChange(std::ptr::null_mut(), std::ptr::null_mut()) };
                if net_app.stopping.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                if rc == 0 {
                    net_app.trigger_reconnect("windows_notify_addr_change");
                } else {
                    std::thread::sleep(std::time::Duration::from_secs(2));
                }
            }
        })
        .ok();

    // 2. Power resume monitor via hidden Win32 message window (WM_POWERBROADCAST / PBT_APMRESUMEAUTOMATIC).
    let pwr_app = app.clone();
    std::thread::Builder::new()
        .name("tunakvm-power-watch".into())
        .spawn(move || {
            const WM_POWERBROADCAST: u32 = 0x0218;
            const PBT_APMRESUMESUSPEND: usize = 0x0007;
            const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;
            const GWLP_USERDATA: i32 = -21;

            #[repr(C)]
            struct WndClassW {
                style: u32,
                lpfn_wnd_proc: unsafe extern "system" fn(isize, u32, usize, isize) -> isize,
                cb_cls_extra: i32,
                cb_wnd_extra: i32,
                h_instance: isize,
                h_icon: isize,
                h_cursor: isize,
                hbr_background: isize,
                lpsz_menu_name: *const u16,
                lpsz_class_name: *const u16,
            }
            #[repr(C)]
            struct Msg {
                hwnd: isize,
                message: u32,
                wparam: usize,
                lparam: isize,
                time: u32,
                pt_x: i32,
                pt_y: i32,
            }
            #[link(name = "user32")]
            unsafe extern "system" {
                fn RegisterClassW(wc: *const WndClassW) -> u16;
                fn CreateWindowExW(
                    ex_style: u32,
                    class_name: *const u16,
                    window_name: *const u16,
                    style: u32,
                    x: i32,
                    y: i32,
                    w: i32,
                    h: i32,
                    parent: isize,
                    menu: isize,
                    instance: isize,
                    param: *mut core::ffi::c_void,
                ) -> isize;
                fn DefWindowProcW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize;
                fn GetMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32) -> i32;
                fn TranslateMessage(msg: *const Msg) -> i32;
                fn DispatchMessageW(msg: *const Msg) -> isize;
                fn SetWindowLongPtrW(hwnd: isize, index: i32, new_long: isize) -> isize;
                fn GetWindowLongPtrW(hwnd: isize, index: i32) -> isize;
            }
            #[link(name = "kernel32")]
            unsafe extern "system" {
                fn GetModuleHandleW(module_name: *const u16) -> isize;
            }

            unsafe extern "system" fn wnd_proc(
                hwnd: isize,
                msg: u32,
                wparam: usize,
                lparam: isize,
            ) -> isize {
                if msg == WM_POWERBROADCAST
                    && (wparam == PBT_APMRESUMEAUTOMATIC || wparam == PBT_APMRESUMESUSPEND)
                {
                    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) }
                        as *const tunakvm_core::runtime::App;
                    if !ptr.is_null() {
                        let app=unsafe { &*ptr };
                        if let Some(audio)=app.audio.service.get(){audio.wake();}
                        app.trigger_reconnect("windows_power_resume");
                    }
                }
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }

            let class_name: Vec<u16> = "TunaKVMPowerMonitor\0".encode_utf16().collect();
            let hinst = unsafe { GetModuleHandleW(std::ptr::null()) };
            let wc = WndClassW {
                style: 0,
                lpfn_wnd_proc: wnd_proc,
                cb_cls_extra: 0,
                cb_wnd_extra: 0,
                h_instance: hinst,
                h_icon: 0,
                h_cursor: 0,
                hbr_background: 0,
                lpsz_menu_name: std::ptr::null(),
                lpsz_class_name: class_name.as_ptr(),
            };
            unsafe {
                RegisterClassW(&wc);
                let hwnd = CreateWindowExW(
                    0,
                    class_name.as_ptr(),
                    class_name.as_ptr(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    -3isize, // HWND_MESSAGE: message-only window, never appears at (0,0)
                    0,
                    hinst,
                    std::ptr::null_mut(),
                );
                if hwnd != 0 {
                    let raw = std::sync::Arc::as_ptr(&pwr_app) as isize;
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw);
                    let mut msg = std::mem::zeroed::<Msg>();
                    while !pwr_app.stopping.load(std::sync::atomic::Ordering::Relaxed)
                        && GetMessageW(&mut msg, hwnd, 0, 0) > 0
                    {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            }
        })
        .ok();

    // 3. Fallback wall-clock jump detector for modern standby / S0ix wakeups.
    std::thread::Builder::new()
        .name("tunakvm-clock-watch".into())
        .spawn(move || {
            let mut last_wall = std::time::SystemTime::now();
            while !app.stopping.load(std::sync::atomic::Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_secs(1));
                let now_wall = std::time::SystemTime::now();
                if let Ok(delta) = now_wall.duration_since(last_wall) {
                    if delta > std::time::Duration::from_secs(3) {
                        app.trigger_reconnect("windows_standby_clock_jump");
                    }
                }
                last_wall = now_wall;
            }
        })
        .ok();
}
#[cfg(unix)]
mod posix;
#[cfg(unix)]
fn main() -> Result<()> {
    posix::main()
}
