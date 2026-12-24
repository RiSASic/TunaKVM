#![allow(non_snake_case)]
//! WASAPI endpoints stay on one MTA thread. Disabled audio blocks on commands.
use crate::{audio::Jitter, services::*};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Media::Audio::{Endpoints::*, *},
        System::Com::*,
    },
};
type Answer<T> = mpsc::SyncSender<std::result::Result<T, String>>;
enum Command {
    Devices(Answer<Vec<AudioDevice>>),
    Configure(AudioSettings, Answer<()>),
    Frame(String, AudioFrame),
    Status(Answer<Value>),
    Reset(String),
    Wake,
    Stop,
}
#[implement(IMMNotificationClient)]
struct Notification(mpsc::SyncSender<Command>, Arc<AtomicBool>);
impl IMMNotificationClient_Impl for Notification_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> windows::core::Result<()> {
        self.1.store(true, Ordering::Release);
        let _ = self.0.try_send(Command::Wake);
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> windows::core::Result<()> {
        self.1.store(true, Ordering::Release);
        let _ = self.0.try_send(Command::Wake);
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> windows::core::Result<()> {
        self.1.store(true, Ordering::Release);
        let _ = self.0.try_send(Command::Wake);
        Ok(())
    }
    fn OnDefaultDeviceChanged(
        &self,
        _: EDataFlow,
        _: ERole,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        self.1.store(true, Ordering::Release);
        let _ = self.0.try_send(Command::Wake);
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> windows::core::Result<()> {
        Ok(())
    }
}
unsafe fn id(device: &IMMDevice) -> Result<String> {
    let p = device.GetId()?;
    let s = p.to_string();
    CoTaskMemFree(Some(p.0.cast()));
    Ok(s?)
}
unsafe fn endpoints(e: &IMMDeviceEnumerator) -> Result<Vec<AudioDevice>> {
    let mut out = vec![];
    for (flow, label) in [(eRender, "render"), (eCapture, "capture")] {
        let default = e
            .GetDefaultAudioEndpoint(flow, eConsole)
            .ok()
            .and_then(|d| id(&d).ok());
        let list = e.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
        for i in 0..list.GetCount()? {
            let d = list.Item(i)?;
            let device_id = id(&d)?;
            let store = d.OpenPropertyStore(STGM_READ)?;
            let value = store.GetValue(&PROPERTYKEY {
                fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
                pid: 14,
            })?;
            let text = StructuredStorage::PropVariantToStringAlloc(&value)?;
            let name = text.to_string();
            CoTaskMemFree(Some(text.0.cast()));
            out.push(AudioDevice {
                id: device_id.clone(),
                name: name?,
                flow: label.into(),
                default: default.as_ref() == Some(&device_id),
            });
        }
    }
    Ok(out)
}
unsafe fn device(
    e: &IMMDeviceEnumerator,
    name: &Option<String>,
    flow: EDataFlow,
) -> Result<IMMDevice> {
    Ok(match name {
        Some(n) => e.GetDevice(&HSTRING::from(n))?,
        None => e.GetDefaultAudioEndpoint(flow, eConsole)?,
    })
}
fn wave() -> WAVEFORMATEX {
    WAVEFORMATEX {
        wFormatTag: 3,
        nChannels: 2,
        nSamplesPerSec: 48000,
        nAvgBytesPerSec: 384000,
        nBlockAlign: 8,
        wBitsPerSample: 32,
        cbSize: 0,
    }
}
struct Restore {
    volume: IAudioEndpointVolume,
    level: f32,
    mute: bool,
}
impl Drop for Restore {
    fn drop(&mut self) {
        unsafe {
            let level = self
                .volume
                .SetMasterVolumeLevelScalar(self.level, std::ptr::null());
            let mute = self.volume.SetMute(self.mute, std::ptr::null());
            if let Err(e) = &level {
                tracing::error!(event="restore_volume",error=%e);
            }
            if let Err(e) = &mute {
                tracing::error!(event="restore_mute",error=%e);
            }
            if level.is_ok() && mute.is_ok() {
                super::watchdog::clear_audio();
            }
        }
    }
}
// Capture all other processes so received audio is never looped back to its sender.
#[implement(IActivateAudioInterfaceCompletionHandler)]
struct LoopbackActivation {
    answer: mpsc::SyncSender<std::result::Result<IAudioClient, String>>,
    _params: Box<AUDIOCLIENT_ACTIVATION_PARAMS>,
    _variant:
        Box<std::mem::ManuallyDrop<windows::Win32::System::Com::StructuredStorage::PROPVARIANT>>,
}
// These buffers are immutable after activation; their pointees are heap-stable until COM releases the callback.
unsafe impl Send for LoopbackActivation {}
unsafe impl Sync for LoopbackActivation {}
impl IActivateAudioInterfaceCompletionHandler_Impl for LoopbackActivation_Impl {
    fn ActivateCompleted(
        &self,
        operation: Ref<IActivateAudioInterfaceAsyncOperation>,
    ) -> windows::core::Result<()> {
        let result: Result<IAudioClient> = (|| unsafe {
            let mut status = HRESULT(0);
            let mut unknown = None;
            operation
                .as_ref()
                .context("loopback activation operation missing")?
                .GetActivateResult(&mut status, &mut unknown)?;
            status.ok()?;
            Ok(unknown
                .context("loopback activation interface missing")?
                .cast()?)
        })();
        let _ = self.answer.try_send(result.map_err(|e| format!("{e:#}")));
        Ok(())
    }
}
unsafe fn process_loopback() -> Result<IAudioClient> {
    use windows::Win32::System::{
        Com::StructuredStorage::*, Threading::GetCurrentProcessId, Variant::VT_BLOB,
    };
    let mut params = Box::new(AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: GetCurrentProcessId(),
                ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
            },
        },
    });
    // The BLOB borrows the Rust-owned params buffer. PROPVARIANT::drop must not CoTaskMemFree it.
    let mut variant = Box::new(std::mem::ManuallyDrop::new(PROPVARIANT::default()));
    (*variant.Anonymous.Anonymous).vt = VT_BLOB;
    (*variant.Anonymous.Anonymous).Anonymous.blob = windows::Win32::System::Com::BLOB {
        cbSize: std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
        pBlobData: (&mut *params as *mut AUDIOCLIENT_ACTIVATION_PARAMS).cast(),
    };
    let address = &**variant as *const PROPVARIANT;
    let (answer, wait) = mpsc::sync_channel(1);
    let handler: IActivateAudioInterfaceCompletionHandler = LoopbackActivation {
        answer,
        _params: params,
        _variant: variant,
    }
    .into();
    let _operation = ActivateAudioInterfaceAsync(
        VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
        &IAudioClient::IID,
        Some(address),
        &handler,
    )?;
    wait.recv_timeout(Duration::from_secs(2))
        .context("process loopback activation timeout")?
        .map_err(anyhow::Error::msg)
}
struct Capture {
    client: IAudioClient,
    service: IAudioCaptureClient,
    _restore: Option<Restore>,
}
impl Drop for Capture {
    fn drop(&mut self) {
        unsafe {
            if let Err(e) = self.client.Stop() {
                tracing::warn!(event="capture_stop",error=%e)
            }
        }
    }
}
impl Capture {
    unsafe fn open(e: &IMMDeviceEnumerator, s: &AudioSettings) -> Result<Self> {
        let d = device(e, &s.input, if s.microphone { eCapture } else { eRender })?;
        let client: IAudioClient = if s.microphone {
            d.Activate(CLSCTX_ALL, None)?
        } else {
            if s.input.is_some() {
                bail!("system send captures all output devices; input selection is only supported for microphone capture");
            }
            process_loopback().context(
                "system capture excluding TunaKVM playback requires Windows build 20348 or newer",
            )?
        };
        client
            .Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                    | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY
                    | if s.microphone {
                        0
                    } else {
                        AUDCLNT_STREAMFLAGS_LOOPBACK
                    },
                200000,
                0,
                &wave(),
                None,
            )
            .context("WASAPI capture Initialize 48kHz float stereo")?;
        let service = client.GetService()?;
        let restore = if s.mute_local_on_send && s.send_enabled && !s.microphone {
            let volume: IAudioEndpointVolume = d.Activate(CLSCTX_ALL, None)?;
            let level = volume.GetMasterVolumeLevelScalar()?;
            let mute = volume.GetMute()?.as_bool();
            super::watchdog::save_audio(&id(&d)?, level, mute)?;
            volume.SetMute(true, std::ptr::null())?;
            Some(Restore {
                volume,
                level,
                mute,
            })
        } else {
            None
        };
        let capture = Self {
            client,
            service,
            _restore: restore,
        };
        capture.client.Start()?;
        Ok(capture)
    }
    unsafe fn read(&self) -> Result<Vec<f32>> {
        let mut out = vec![];
        while self.service.GetNextPacketSize()? > 0 {
            let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
            self.service
                .GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
            if frames > 48000 {
                let _ = self.service.ReleaseBuffer(frames);
                bail!("WASAPI oversized capture packet")
            };
            if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                out.resize(out.len() + frames as usize * 2, 0.)
            } else if !data.is_null() {
                out.extend_from_slice(std::slice::from_raw_parts(
                    data.cast::<f32>(),
                    frames as usize * 2,
                ));
            } else {
                let _ = self.service.ReleaseBuffer(frames);
                bail!("WASAPI null capture buffer")
            };
            self.service.ReleaseBuffer(frames)?;
        }
        Ok(out)
    }
}
struct Render {
    client: IAudioClient,
    service: IAudioRenderClient,
    capacity: u32,
}
impl Drop for Render {
    fn drop(&mut self) {
        unsafe {
            if let Err(e) = self.client.Stop() {
                tracing::warn!(event="render_stop",error=%e)
            }
        }
    }
}
impl Render {
    unsafe fn open(e: &IMMDeviceEnumerator, name: &Option<String>) -> Result<Self> {
        let d = device(e, name, eRender)?;
        let client: IAudioClient = d.Activate(CLSCTX_ALL, None)?;
        client
            .Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                200000,
                0,
                &wave(),
                None,
            )
            .context("WASAPI render Initialize")?;
        let service = client.GetService()?;
        let capacity = client.GetBufferSize()?;
        let render = Self {
            client,
            service,
            capacity,
        };
        render.client.Start()?;
        Ok(render)
    }
    unsafe fn available(&self) -> Result<u32> {
        Ok(self
            .capacity
            .saturating_sub(self.client.GetCurrentPadding()?))
    }
    unsafe fn write(&self, samples: &[f32]) -> Result<()> {
        let frames = (samples.len() / 2) as u32;
        if frames == 0 {
            return Ok(());
        };
        let p = self.service.GetBuffer(frames)?;
        if p.is_null() {
            bail!("null WASAPI render buffer")
        };
        let output = std::slice::from_raw_parts_mut(p.cast::<f32>(), samples.len());
        for (a, b) in output.iter_mut().zip(samples) {
            *a = b.clamp(-1., 1.)
        }
        self.service.ReleaseBuffer(frames, 0)?;
        Ok(())
    }
}
pub struct NativeAudio {
    tx: mpsc::SyncSender<Command>,
    join: Mutex<Option<thread::JoinHandle<()>>>,
}
fn ask<T>(tx: &mpsc::SyncSender<Command>, build: impl FnOnce(Answer<T>) -> Command) -> Result<T> {
    let (a, b) = mpsc::sync_channel(1);
    tx.try_send(build(a)).context("audio queue full/stopped")?;
    b.recv_timeout(Duration::from_secs(3))?
        .map_err(anyhow::Error::msg)
}
impl AudioService for NativeAudio {
    fn reset_peer(&self, peer: &str) {
        if self.tx.try_send(Command::Reset(peer.into())).is_err() {
            tracing::warn!(event = "audio_reset_queue_full");
        }
    }
    fn wake(&self) {
        let _ = self.tx.try_send(Command::Wake);
    }
    fn devices(&self) -> Result<Vec<AudioDevice>> {
        ask(&self.tx, Command::Devices)
    }
    fn configure(&self, s: AudioSettings) -> Result<()> {
        if !["mix", "focus", "local"].contains(&s.route.as_str()) {
            bail!("audio route must be mix, focus, or local")
        };
        if s.codec != "pcm" && s.codec != "opus" {
            bail!("codec must be pcm or opus")
        };
        for p in s.peers.values() {
            if !p.gain.is_finite() || !(0. ..=2.).contains(&p.gain) {
                bail!("gain outside 0..2")
            };
        }
        ask(&self.tx, |a| Command::Configure(s, a))
    }
    fn receive(&self, p: String, f: AudioFrame) -> Result<()> {
        self.tx
            .try_send(Command::Frame(p, f))
            .context("audio receive queue saturated")?;
        Ok(())
    }
    fn status(&self) -> Result<Value> {
        ask(&self.tx, Command::Status)
    }
    fn stop(&self) -> Result<()> {
        let _ = self.tx.send(Command::Stop);
        if let Some(j) = self.join.lock().unwrap().take() {
            j.join()
                .map_err(|_| anyhow::anyhow!("WASAPI actor panic"))?
        };
        Ok(())
    }
}
impl Drop for NativeAudio {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
impl NativeAudio {
    pub fn start(events: tokio::sync::mpsc::Sender<AudioFrame>) -> Result<Arc<Self>> {
        let (tx, rx) = mpsc::sync_channel(512);
        let notify_tx = tx.clone();
        let join = thread::Builder::new()
            .name("tunakvm-wasapi".into())
            .spawn(move || supervise(events, notify_tx, rx))?;
        Ok(Arc::new(Self {
            tx,
            join: Mutex::new(Some(join)),
        }))
    }
}
fn audio_code(error: &anyhow::Error) -> i32 {
    error
        .downcast_ref::<windows::core::Error>()
        .map(|e| e.code().0)
        .unwrap_or_default()
}
fn supervise(
    events: tokio::sync::mpsc::Sender<AudioFrame>,
    notify_tx: mpsc::SyncSender<Command>,
    rx: mpsc::Receiver<Command>,
) {
    let mut settings = AudioSettings::default();
    let mut epoch = 0u64;
    let mut backoff = 250u64;
    let mut rebuilds = 0u64;
    let mut last_error = String::new();
    loop {
        let result: Result<()> = (|| unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            struct Com;
            impl Drop for Com {
                fn drop(&mut self) {
                    unsafe { CoUninitialize() }
                }
            }
            let _com = Com;
            let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let dirty = Arc::new(AtomicBool::new(false));
            let notify: IMMNotificationClient =
                Notification(notify_tx.clone(), dirty.clone()).into();
            e.RegisterEndpointNotificationCallback(&notify)?;
            struct NotifyGuard(IMMDeviceEnumerator, IMMNotificationClient);
            impl Drop for NotifyGuard {
                fn drop(&mut self) {
                    unsafe {
                        let _ = self.0.UnregisterEndpointNotificationCallback(&self.1);
                    }
                }
            }
            let _notify = NotifyGuard(e.clone(), notify);
            backoff = 250;
            let mut capture: Option<Capture> = None;
            let mut renders: HashMap<String, Render> = HashMap::new();
            let mut streams: HashMap<String, Jitter> = HashMap::new();
            let mut stream_epochs = HashMap::new();
            let started = Instant::now();
            let (mut seq, mut captured, mut rendered, mut dropped) = (0u64, 0u64, 0u64, 0u64);
            let mut capture_pending = std::collections::VecDeque::<f32>::new();
            let mut capture_peak = 0.0f32;
            let mut render_peak = 0.0f32;
            let mut retry = Instant::now();
            let mut output_retry: HashMap<String, Instant> = HashMap::new();
            let mut next_silence = Instant::now();
            let mut silent_frames = 0u64;
            let mut failures = 0u32;
            let mut next_report = Instant::now() + Duration::from_secs(10);
            tracing::info!(event = "audio_devices_ready", rebuilds);
            loop {
                let active = capture.is_some() || !renders.is_empty() || settings.send_enabled;
                let command = if active {
                    match rx.recv_timeout(Duration::from_millis(5)) {
                        Ok(c) => Some(c),
                        Err(mpsc::RecvTimeoutError::Timeout) => None,
                        Err(_) => break,
                    }
                } else {
                    Some(match rx.recv() {
                        Ok(c) => c,
                        Err(_) => break,
                    })
                };
                let changed =
                    dirty.swap(false, Ordering::AcqRel) || matches!(command, Some(Command::Wake));
                if changed {
                    capture = None;
                    renders.clear();
                    streams.clear();
                    stream_epochs.clear();
                    capture_pending.clear();
                    output_retry.clear();
                    rebuilds += 1;
                    retry = Instant::now() + Duration::from_millis(100);
                    tracing::info!(event = "audio_endpoint_change", rebuilds);
                }
                match command {
                    Some(Command::Stop) => break,
                    Some(Command::Reset(peer)) => {
                        streams.remove(&peer);
                        stream_epochs.remove(&peer);
                        if streams.is_empty() {
                            renders.clear();
                        }
                    }
                    Some(Command::Devices(a)) => {
                        let _ = a.send(endpoints(&e).map_err(|e| e.to_string()));
                    }
                    Some(Command::Status(a)) => {
                        let peers:Vec<_>=streams.iter().map(|(id,j)|json!({"peer":id,"buffer_frames":j.level(),"target_frames":j.target_frames,"ratio":j.ratio,"lost":j.lost,"late":j.late,"underruns":j.underruns})).collect();
                        let _=a.send(Ok(json!({"send_enabled":settings.send_enabled,"receive_enabled":settings.receive_enabled,"mute_local_on_send":settings.mute_local_on_send,"loopback_excludes_self":!settings.microphone,"settings":settings,"streams":peers,"capture_active":capture.is_some(),"epoch":epoch,"silence_packets":silent_frames,"waiting_for_device":settings.send_enabled&&capture.is_none(),"outputs":renders.keys().collect::<Vec<_>>(),"capture_peak":capture_peak,"render_peak":render_peak,"captured_frames":captured,"rendered_frames":rendered,"rebuilds":rebuilds,"dropped_capture_packets":dropped,"last_error":last_error})));
                    }
                    Some(Command::Configure(s, a)) => {
                        let outputs_same = settings.peers.keys().chain(s.peers.keys()).all(|id| {
                            settings.peers.get(id).and_then(|p| p.output.as_ref())
                                == s.peers.get(id).and_then(|p| p.output.as_ref())
                        });
                        if settings.receive_enabled == s.receive_enabled
                            && settings.send_enabled == s.send_enabled
                            && settings.microphone == s.microphone
                            && settings.input == s.input
                            && settings.output == s.output
                            && settings.mute_local_on_send == s.mute_local_on_send
                            && settings.codec == s.codec
                            && outputs_same
                        {
                            settings = s;
                            let _ = a.send(Ok(()));
                            continue;
                        }
                        capture = None;
                        renders.clear();
                        streams.clear();
                        stream_epochs.clear();
                        capture_pending.clear();
                        output_retry.clear();
                        settings = s;
                        retry = Instant::now();
                        failures = 0;
                        let _ = a.send(Ok(()));
                    }
                    Some(Command::Frame(peer, frame))
                        if settings.receive_enabled && frame.stream == 1 =>
                    {
                        if stream_epochs.insert(peer.clone(), frame.epoch) != Some(frame.epoch) {
                            streams.remove(&peer);
                        }
                        let key = settings
                            .peers
                            .get(&peer)
                            .and_then(|s| s.output.clone())
                            .or(settings.output.clone())
                            .unwrap_or_default();
                        if !renders.contains_key(&key)
                            && output_retry.get(&key).is_none_or(|t| Instant::now() >= *t)
                        {
                            match Render::open(
                                &e,
                                &if key.is_empty() {
                                    None
                                } else {
                                    Some(key.clone())
                                },
                            ) {
                                Ok(r) => {
                                    output_retry.remove(&key);
                                    renders.insert(key.clone(), r);
                                    streams.remove(&peer);
                                    tracing::info!(event = "audio_render_ready");
                                }
                                Err(error) => {
                                    last_error = format!("{error:#}");
                                    tracing::warn!(event="audio_render_retry",code=audio_code(&error),error=%last_error);
                                    output_retry.insert(
                                        key.clone(),
                                        Instant::now() + Duration::from_secs(1),
                                    );
                                }
                            }
                        }
                        if renders.contains_key(&key) {
                            streams.entry(peer).or_default().push(
                                frame.seq,
                                frame.timestamp_us,
                                started.elapsed().as_micros() as u64,
                                frame.samples,
                            );
                        }
                    }
                    _ => {}
                }
                if settings.send_enabled && capture.is_none() && Instant::now() >= retry {
                    match Capture::open(&e, &settings) {
                        Ok(c) => {
                            capture = Some(c);
                            rebuilds += 1;
                            epoch += 1;
                            seq = 0;
                            failures = 0;
                            last_error.clear();
                            capture_pending.clear();
                            next_silence = Instant::now() + Duration::from_millis(20);
                            tracing::info!(event = "audio_capture_ready", epoch, rebuilds);
                        }
                        Err(error) => {
                            last_error = format!("{error:#}");
                            failures += 1;
                            let delay_ms = 250u64 << failures.min(4);
                            retry = Instant::now() + Duration::from_millis(delay_ms);
                            if failures.is_power_of_two() {
                                tracing::warn!(event="audio_capture_retry",code=audio_code(&error),failures,delay_ms,error=%last_error);
                            }
                            if failures % 8 == 0 && renders.is_empty() {
                                return Err(error);
                            }
                        }
                    }
                }
                if let Some(c) = &capture {
                    match c.read() {
                        Ok(samples) => {
                            let now = Instant::now();
                            if !samples.is_empty() {
                                capture_peak = capture_peak
                                    .max(samples.iter().fold(0.0f32, |a, b| a.max(b.abs())));
                                capture_pending.extend(samples);
                                next_silence = now + Duration::from_millis(20);
                            } else if !settings.microphone && now >= next_silence {
                                // Only fill a stalled loopback clock. Never replay a suspend-sized backlog.
                                let due = (1 + now.duration_since(next_silence).as_millis() / 5)
                                    .min(4) as usize;
                                capture_pending.resize(480 * due, 0.);
                                silent_frames += due as u64;
                                next_silence += Duration::from_millis(due as u64 * 5);
                                if next_silence <= now {
                                    next_silence = now + Duration::from_millis(5);
                                }
                            }
                            while capture_pending.len() >= 480 {
                                let samples = capture_pending.drain(..480).collect();
                                seq += 1;
                                captured += 240;
                                let frame = AudioFrame {
                                    epoch,
                                    stream: if settings.microphone { 2 } else { 1 },
                                    seq,
                                    timestamp_us: started.elapsed().as_micros() as u64,
                                    samples,
                                };
                                if events.try_send(frame).is_err() {
                                    dropped += 1;
                                }
                            }
                        }
                        Err(error) => {
                            last_error = format!("{error:#}");
                            capture = None;
                            capture_pending.clear();
                            retry = Instant::now() + Duration::from_millis(100);
                            tracing::warn!(event="audio_capture_invalidated",code=audio_code(&error),epoch,error=%last_error);
                        }
                    }
                }
                if Instant::now() >= next_report && active {
                    next_report = Instant::now() + Duration::from_secs(10);
                    let underruns = streams.values().map(|j| j.underruns).sum::<u64>();
                    let late = streams.values().map(|j| j.late).sum::<u64>();
                    tracing::info!(
                        event = "audio_health",
                        epoch,
                        captured,
                        rendered,
                        silent_frames,
                        dropped,
                        underruns,
                        late
                    );
                }
                let mut failed = vec![];
                for (key, r) in &renders {
                    let result: Result<()> = (|| {
                        let frames = r.available()?.min(960);
                        if frames == 0 {
                            return Ok(());
                        };
                        let mut mix = vec![0.; frames as usize * 2];
                        for (peer, j) in &mut streams {
                            let p = settings.peers.get(peer).cloned().unwrap_or_default();
                            let output = p.output.or(settings.output.clone()).unwrap_or_default();
                            if output == *key {
                                j.render(&mut mix, if p.mute { 0. } else { p.gain });
                            }
                        }
                        render_peak =
                            render_peak.max(mix.iter().fold(0.0f32, |a, b| a.max(b.abs())));
                        r.write(&mix)?;
                        rendered += frames as u64;
                        Ok(())
                    })();
                    if let Err(e) = result {
                        last_error = e.to_string();
                        failed.push((key.clone(), audio_code(&e)));
                    }
                }
                for (k, code) in failed {
                    renders.remove(&k);
                    rebuilds += 1;
                    output_retry.insert(k, Instant::now() + Duration::from_millis(100));
                    tracing::warn!(event="audio_render_invalidated",code,error=%last_error);
                }
            }
            drop(capture);
            drop(renders);
            Ok(())
        })();
        match result {
            Ok(_) => break,
            Err(error) => {
                last_error = format!("{error:#}");
                tracing::warn!(event="audio_service_retry",code=audio_code(&error),backoff,error=%last_error);
            }
        }
        let deadline = Instant::now() + Duration::from_millis(backoff);
        backoff = (backoff * 2).min(8000);
        while Instant::now() < deadline {
            match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(Command::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
                Ok(Command::Wake) | Err(mpsc::RecvTimeoutError::Timeout) => break,
                Ok(Command::Configure(s, reply)) => {
                    settings = s;
                    let _ = reply.send(Ok(()));
                    break;
                }
                Ok(Command::Status(reply)) => {
                    let _=reply.send(Ok(json!({"settings":settings,"send_enabled":settings.send_enabled,"receive_enabled":settings.receive_enabled,"capture_active":false,"waiting_for_device":true,"last_error":last_error})));
                }
                Ok(Command::Devices(reply)) => {
                    let _ = reply.send(Err(last_error.clone()));
                }
                _ => {}
            }
        }
    }
}
/// Bounded integration stimulus through the same WASAPI render implementation.
pub fn test_tone(seconds: u64) -> Result<()> {
    if seconds == 0 || seconds > 30 {
        bail!("test tone duration outside 1..30")
    };
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let result = (|| -> Result<()> {
            let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let r = Render::open(&e, &None)?;
            let start = Instant::now();
            let mut index = 0u64;
            while start.elapsed() < Duration::from_secs(seconds) {
                let frames = r.available()?.min(480);
                if frames > 0 {
                    let mut samples = vec![0.; frames as usize * 2];
                    for frame in samples.chunks_exact_mut(2) {
                        let value = ((index as f64 * 440. * std::f64::consts::TAU / 48000.).sin()
                            * 0.02) as f32;
                        frame.fill(value);
                        index += 1;
                    }
                    r.write(&samples)?;
                }
                thread::sleep(Duration::from_millis(3));
            }
            Ok(())
        })();
        CoUninitialize();
        result
    }
}
pub fn endpoint_state() -> Result<Value> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let result = (|| -> Result<Value> {
            let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let d = e.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let volume: IAudioEndpointVolume = d.Activate(CLSCTX_ALL, None)?;
            Ok(
                json!({"device":id(&d)?,"volume":volume.GetMasterVolumeLevelScalar()?,"mute":volume.GetMute()?.as_bool()}),
            )
        })();
        CoUninitialize();
        result
    }
}
