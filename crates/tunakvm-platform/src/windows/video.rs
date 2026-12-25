//! Owned IddCx desktop extension, DXGI duplication and D3D11 fullscreen presentation.
//! Hardware H.264/HEVC is the default. Lossless BGRA remains an explicit option.
use crate::video::{VideoService, VideoSpec};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};
use windows::Win32::Storage::Compression::*;
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, *},
            Gdi::*,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
};
static EMERGENCY: AtomicBool = AtomicBool::new(false);
static OVERLAY: AtomicIsize = AtomicIsize::new(0);
pub fn emergency_stop() {
    EMERGENCY.store(true, Ordering::Release);
    let h = OVERLAY.load(Ordering::Acquire);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(h as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}
struct Mailbox {
    latest: Arc<Mutex<Option<Vec<u8>>>>,
    signal: std::sync::mpsc::SyncSender<()>,
}
struct Session {
    stop: Arc<AtomicBool>,
    join: thread::JoinHandle<()>,
}
pub struct NativeVideo {
    session: Mutex<Option<Session>>,
    cancellation: Mutex<Option<Arc<AtomicBool>>>,
    inbox: Mutex<Option<Mailbox>>,
    frames: Arc<AtomicU64>,
    running: Arc<AtomicBool>,
    error: Arc<Mutex<String>>,
    last_frame_hash: Arc<Mutex<String>>,
    frame_work_us: Arc<AtomicU64>,
    encoded_bytes: Arc<AtomicU64>,
    capture_backend: Arc<Mutex<String>>,
    gpu_input: Arc<AtomicBool>,
    hardware: Arc<AtomicBool>,
    hardware_decode: Arc<AtomicBool>,
    codec: Arc<Mutex<String>>,
    encoder_name: Arc<Mutex<String>>,
    submitted: Arc<Mutex<std::collections::BTreeMap<i64, std::time::Instant>>>,
    latencies: Arc<Mutex<Vec<u64>>>,
    presented: Arc<Mutex<Option<crate::video::PresentedCallback>>>,
    owned: Arc<Mutex<std::collections::BTreeMap<String, Extension>>>,
}
impl NativeVideo {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            session: Mutex::new(None),
            cancellation: Default::default(),
            inbox: Mutex::new(None),
            frames: Default::default(),
            running: Default::default(),
            error: Default::default(),
            last_frame_hash: Default::default(),
            frame_work_us: Default::default(),
            encoded_bytes: Default::default(),
            capture_backend: Default::default(),
            gpu_input: Default::default(),
            hardware: Default::default(),
            hardware_decode: Default::default(),
            codec: Default::default(),
            encoder_name: Default::default(),
            submitted: Default::default(),
            latencies: Default::default(),
            presented: Default::default(),
            owned: Default::default(),
        })
    }
    fn start(
        &self,
        worker: impl FnOnce(
                Arc<AtomicBool>,
                std::sync::mpsc::SyncSender<std::result::Result<(), String>>,
            ) -> Result<()>
            + Send
            + 'static,
    ) -> Result<()> {
        let mut slot = self.session.lock().unwrap();
        if slot.is_some() {
            bail!("video session already active");
        }
        if EMERGENCY.load(Ordering::Acquire) {
            bail!("video disabled by emergency latch; restart required");
        }
        let stop = Arc::new(AtomicBool::new(false));
        *self.cancellation.lock().unwrap() = Some(stop.clone());
        let flag = stop.clone();
        let (ready, wait) = std::sync::mpsc::sync_channel(1);
        let error = self.error.clone();
        let running = self.running.clone();
        self.frames.store(0, Ordering::Relaxed);
        self.last_frame_hash.lock().unwrap().clear();
        self.frame_work_us.store(0, Ordering::Relaxed);
        self.encoded_bytes.store(0, Ordering::Relaxed);
        *error.lock().unwrap() = String::new();
        running.store(true, Ordering::Release);
        let join = thread::Builder::new()
            .name("tunakvm-video".into())
            .spawn(move || {
                if let Err(e) = worker(flag, ready.clone()) {
                    let message = format!("{e:#}");
                    *error.lock().unwrap() = message.clone();
                    let _ = ready.send(Err(message));
                }
                running.store(false, Ordering::Release);
            })?;
        match wait.recv_timeout(Duration::from_secs(8)) {
            Ok(Ok(())) => {
                *slot = Some(Session { stop, join });
                Ok(())
            }
            r => {
                stop.store(true, Ordering::Release);
                let _ = join.join();
                bail!("video initialization failed: {r:?}");
            }
        }
    }
}
impl VideoService for NativeVideo {
    fn display_bounds(&self, id: &str) -> Result<[i32; 4]> {
        let name = self
            .owned
            .lock()
            .unwrap()
            .get(id)
            .map(|e| text(&e.name))
            .unwrap_or(id.into());
        Ok(super::input::cached_topology()?
            .into_iter()
            .find(|m| m.name == name)
            .context("display not active")?
            .rect)
    }

    fn set_presented_callback(&self, callback: crate::video::PresentedCallback) -> Result<()> {
        *self.presented.lock().unwrap() = Some(callback);
        Ok(())
    }
    fn acknowledge_presented(&self, pts: i64) -> Result<()> {
        if let Some(start) = self.submitted.lock().unwrap().remove(&pts) {
            let mut values = self.latencies.lock().unwrap();
            if values.len() < 4096 {
                values.push(start.elapsed().as_micros() as u64);
            }
        }
        Ok(())
    }

    fn fork(&self) -> Result<Arc<dyn VideoService>> {
        let mut child = Self::new();
        Arc::get_mut(&mut child).unwrap().owned = self.owned.clone();
        Ok(child)
    }
    fn displays(&self) -> Result<Vec<tunakvm_protocol::display::DisplayResource>> {
        use tunakvm_protocol::display::*;
        let owned = self.owned.lock().unwrap();
        Ok(super::input::topology()?
            .into_iter()
            .map(|m| DisplayResource {
                virtual_display: owned.values().any(|e| text(&e.name) == m.name),
                display_id: owned
                    .iter()
                    .find(|(_, e)| text(&e.name) == m.name)
                    .map(|(id, _)| id.clone())
                    .unwrap_or(m.name),
                spec: DisplaySpec {
                    width: m.physical[0],
                    height: m.physical[1],
                    refresh_millihz: m.refresh_hz * 1000,
                    dpi: m.dpi[0],
                    rotation: if m.physical[0] >= m.physical[1] {
                        Rotation::Landscape
                    } else {
                        Rotation::Portrait
                    },
                },
                sink_peer_id: None,
                streaming: false,
                generation: 0,
            })
            .collect())
    }
    fn create_display(&self, spec: &tunakvm_protocol::display::DisplaySpec) -> Result<String> {
        spec.validate()?;
        let mut owned = self.owned.lock().unwrap();
        let video = VideoSpec {
            width: spec.width,
            height: spec.height,
            refresh_hz: (spec.refresh_millihz + 500) / 1000,
            bitrate_bps: None,
            edge: "right".into(),
            display_id: None,
            codec: "h264".into(),
            presentation: "extend".into(),
        };
        let extension = unsafe { Extension::activate(&video)? };
        static NEXT_DISPLAY: AtomicU64 = AtomicU64::new(1);
        let id = format!(
            "windows-v-{}-{}",
            std::process::id(),
            NEXT_DISPLAY.fetch_add(1, Ordering::Relaxed)
        );
        owned.insert(id.clone(), extension);
        Ok(id)
    }
    fn destroy_display(&self, id: &str) -> Result<()> {
        self.owned
            .lock()
            .unwrap()
            .remove(id)
            .context("display is not owned")?;
        Ok(())
    }
    fn resize_display(
        &self,
        id: &str,
        spec: &tunakvm_protocol::display::DisplaySpec,
    ) -> Result<()> {
        spec.validate()?;
        let mut owned = self.owned.lock().unwrap();
        let old = owned.remove(id).context("display is not owned")?;
        let before = super::input::topology()?
            .into_iter()
            .find(|m| m.name == text(&old.name))
            .context("display missing")?;
        drop(old);
        let mut request = VideoSpec {
            width: spec.width,
            height: spec.height,
            refresh_hz: (spec.refresh_millihz + 500) / 1000,
            bitrate_bps: None,
            edge: "right".into(),
            display_id: None,
            codec: "h264".into(),
            presentation: "extend".into(),
        };
        match unsafe { Extension::activate(&request) } {
            Ok(next) => {
                owned.insert(id.into(), next);
                Ok(())
            }
            Err(error) => {
                request.width = before.physical[0];
                request.height = before.physical[1];
                request.refresh_hz = before.refresh_hz;
                if let Ok(restored) = unsafe { Extension::activate(&request) } {
                    owned.insert(id.into(), restored);
                }
                Err(error)
            }
        }
    }
    fn readiness(&self) -> Result<Value> {
        let adapter = unsafe { unused_managed_display() };
        let mut modes = std::collections::BTreeSet::new();
        if let Ok(display) = &adapter {
            unsafe {
                for index in 0..1024 {
                    let mut mode = DEVMODEW {
                        dmSize: std::mem::size_of::<DEVMODEW>() as u16,
                        ..Default::default()
                    };
                    if !EnumDisplaySettingsW(
                        PCWSTR(display.DeviceName.as_ptr()),
                        ENUM_DISPLAY_SETTINGS_MODE(index),
                        &mut mode,
                    )
                    .as_bool()
                    {
                        break;
                    }
                    modes.insert((mode.dmPelsWidth, mode.dmPelsHeight, mode.dmDisplayFrequency));
                }
            }
        }
        static CAP: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
        let cap=CAP.get_or_init(||{
            let mfts=super::media_foundation::probe().ok().and_then(|v|v["hardware_mfts"].as_array().cloned()).unwrap_or_default();
            let encode=mfts.iter().any(|v|v["direction"]=="encode");
            let decoder=|hevc|unsafe{device(None).and_then(|(d,_)|super::video_gpu::Decoder::new(&d,1280,720,hevc)).is_ok()};
            let h264_decoder=decoder(false);let hevc_decoder=decoder(true);
            let hevc_encoder=mfts.iter().any(|v|v["direction"]=="encode"&&v["codec"]=="hevc");
            let mut codecs=vec!["h264","bgra_lossless"];if hevc_encoder||hevc_decoder{codecs.insert(0,"hevc");}
            let mut decode_codecs=Vec::new();if h264_decoder{decode_codecs.push("h264");}if hevc_decoder{decode_codecs.push("hevc");}
            json!({"hardware_encode_available":encode,"hardware_decode_available":h264_decoder||hevc_decoder,"codecs":codecs,"decode_codecs":decode_codecs})
        });
        let mut result = json!({"ready":adapter.is_ok(),"virtual_display":adapter.is_ok(),"controller":"MttVDD/IddCx + ChangeDisplaySettingsExW","encoder":"media_foundation","hardware_encoding":false,"max_displays":1,"supported_modes":modes.into_iter().map(|(width,height,refresh_hz)|json!({"width":width,"height":height,"refresh_hz":refresh_hz})).collect::<Vec<_>>(),"reason":adapter.err().map(|e|e.to_string()),"installation":"docs/install_virtual_display.ps1"});
        result
            .as_object_mut()
            .unwrap()
            .extend(cap.as_object().unwrap().clone());
        Ok(result)
    }
    fn capture(
        &self,
        spec: VideoSpec,
        frames: tokio::sync::watch::Sender<Option<Arc<Vec<u8>>>>,
    ) -> Result<()> {
        spec.validate()?;
        let count = self.frames.clone();
        let hash = self.last_frame_hash.clone();
        let work_us = self.frame_work_us.clone();
        let encoded_bytes = self.encoded_bytes.clone();
        let submitted = self.submitted.clone();
        let input_mode = self.gpu_input.clone();
        let capture_backend = self.capture_backend.clone();
        let hardware = self.hardware.clone();
        let codec_name = self.codec.clone();
        let encoder_name = self.encoder_name.clone();
        let resolved = spec
            .display_id
            .as_ref()
            .and_then(|id| self.owned.lock().unwrap().get(id).map(|e| e.name.clone()));
        self.start(move |stop, ready| unsafe {
            let codec = FrameCodec::new()?;
            let extension = if spec.display_id.is_none() {
                Some(Extension::activate(&spec)?)
            } else {
                None
            };
            let name = resolved
                .or_else(|| {
                    spec.display_id
                        .as_ref()
                        .map(|s| s.encode_utf16().chain(Some(0)).collect())
                })
                .or_else(|| extension.as_ref().map(|e| e.name.clone()))
                .context("capture display missing")?;
            let (mut device, mut context, initial_dup) = duplication(&name)?;
            let mut converter =
                super::video_gpu::Converter::new(&device, &context, spec.width, spec.height).ok();
            let mut gpu_input = false;
            let mut encoder = if spec.codec == "lossless" {
                None
            } else {
                let gpu = if converter.is_some() {
                    super::media_foundation::HardwareEncoder::with_device(
                        spec.width,
                        spec.height,
                        spec.codec == "hevc",
                        &device,
                    )
                } else {
                    Err(anyhow::anyhow!("GPU color conversion unavailable"))
                };
                Some(match gpu {
                    Ok(encoder) => {
                        gpu_input = true;
                        encoder
                    }
                    Err(error) => {
                        tracing::warn!(event="encoder_gpu_input_unavailable",error=%error);
                        super::media_foundation::HardwareEncoder::new(
                            spec.width,
                            spec.height,
                            spec.codec == "hevc",
                        )?
                    }
                })
            };
            let mut wgc=None;
            if encoder.is_some() {
                if gpu_input {
                    match super::video_wgc::Capture::new(&device,&name,spec.width,spec.height,spec.refresh_hz) {
                        Ok(capture)=>wgc=Some(capture),
                        Err(error)=>tracing::warn!(event="gpu_capture_unavailable",error=%error),
                    }
                } else {
                    match encoder_gpu_capture(&name,&spec) {
                        Ok(pipeline)=>{
                            device=pipeline.device;context=pipeline.context;converter=Some(pipeline.converter);
                            encoder=Some(pipeline.encoder);wgc=Some(pipeline.capture);gpu_input=true;
                        }
                        Err(error)=>tracing::warn!(event="cross_adapter_gpu_capture_unavailable",error=%error),
                    }
                }
            }
            let dup=if wgc.is_some(){drop(initial_dup);None}else{Some(initial_dup)};
            *encoder_name.lock().unwrap() = encoder
                .as_ref()
                .map(|e| e.name.clone())
                .unwrap_or_else(|| "CPU lossless".into());
            input_mode.store(gpu_input, Ordering::Release);
            *codec_name.lock().unwrap() = spec.codec.clone();
            hardware.store(false, Ordering::Release);
            let clock = std::time::Instant::now();
            // Warm up the hardware transform before acquiring any desktop frame.
            // Timestamp zero is reserved for this internal black unit and is never streamed.
            if let Some(encoder) = encoder.as_mut() {
                if let Some(bps)=spec.bitrate_bps {
                    if let Err(error)=encoder.set_bitrate(bps) {
                        tracing::warn!(event="encoder_bitrate_rejected",bps,%error);
                    }
                }
                let pixels = spec.width as usize * spec.height as usize;
                let mut black = vec![16u8; pixels * 3 / 2];
                black[pixels..].fill(128);
                encoder.force_keyframe()?;
                let mut output = if gpu_input {
                    let mut texture = None;
                    device.CreateTexture2D(
                        &D3D11_TEXTURE2D_DESC {
                            Width: spec.width,
                            Height: spec.height,
                            MipLevels: 1,
                            ArraySize: 1,
                            Format: DXGI_FORMAT_NV12,
                            SampleDesc: DXGI_SAMPLE_DESC {
                                Count: 1,
                                Quality: 0,
                            },
                            Usage: D3D11_USAGE_DEFAULT,
                            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                            ..Default::default()
                        },
                        Some(&D3D11_SUBRESOURCE_DATA {
                            pSysMem: black.as_ptr().cast(),
                            SysMemPitch: spec.width,
                            SysMemSlicePitch: 0,
                        }),
                        Some(&mut texture),
                    )?;
                    encoder
                        .encode_texture(texture.as_ref().context("warm-up texture missing")?, 0)?
                } else {
                    encoder.encode_nv12(&black, 0)?
                };
                let deadline = std::time::Instant::now() + Duration::from_secs(2);
                while output.is_empty() {
                    anyhow::ensure!(
                        !stop.load(Ordering::Acquire) && !EMERGENCY.load(Ordering::Acquire),
                        "emergency during encoder warm-up"
                    );
                    anyhow::ensure!(
                        std::time::Instant::now() < deadline,
                        "hardware encoder warm-up timeout"
                    );
                    encoder.poll(&mut output)?;
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            let mut submitted_frames = 0u64;
            let reusable_nv12: Option<ID3D11Texture2D> = if gpu_input && encoder.is_some() {
                let mut nv12 = None;
                device.CreateTexture2D(
                    &D3D11_TEXTURE2D_DESC {
                        Width: spec.width,
                        Height: spec.height,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: DXGI_FORMAT_NV12,
                        SampleDesc: DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                        ..Default::default()
                    },
                    None,
                    Some(&mut nv12),
                ).ok();
                nv12
            } else {
                None
            };
            if let Some(dup)=dup.as_ref() {
                let desc=dup.GetDesc();
                if desc.ModeDesc.Width!=spec.width||desc.ModeDesc.Height!=spec.height {bail!("DXGI size differs from negotiated screen");}
            }
            if let Some(capture)=wgc.as_ref(){capture.start().context("start hardware GPU monitor capture")?;}
            let mut staging = None;
            device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: spec.width,
                    Height: spec.height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_STAGING,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut staging),
            )?;
            let staging = staging.context("staging texture missing")?;
            let mut gdi: Option<GdiCapture> = None;
            let mut had_dxgi_frame = false;
            let capture_ready = std::time::Instant::now();
            let mut next_gdi_frame = capture_ready;
            *capture_backend.lock().unwrap() = if wgc.is_some(){"wgc_gpu"}else{"dxgi"}.into();
            let _ = ready.send(Ok(()));
            while !stop.load(Ordering::Acquire) && !EMERGENCY.load(Ordering::Acquire) {
                let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
                let mut resource = None;
                let mut acquired = false;
                let mut work_start = std::time::Instant::now();
                let mut captured_wgc=None;
                let mut no_frame=false;
                if let Some(capture)=wgc.as_ref() {
                    captured_wgc=capture.next().context("GPU monitor frame acquisition")?;
                    no_frame=captured_wgc.is_none();
                    work_start=std::time::Instant::now();
                } else if gdi.is_none() {
                    match dup.as_ref().context("desktop duplication missing")?.AcquireNextFrame(5,&mut info,&mut resource) {
                        Err(e) if e.code()==DXGI_ERROR_WAIT_TIMEOUT=>{
                            if !had_dxgi_frame&&capture_ready.elapsed()>=Duration::from_secs(1) {
                                gdi=Some(GdiCapture::new(&device,&name,spec.width,spec.height)?);
                                *capture_backend.lock().unwrap()="gdi_compatibility".into();
                            } else {no_frame=true;}
                        }
                        Err(e) if e.code()==DXGI_ERROR_ACCESS_LOST||e.code()==DXGI_ERROR_INVALID_CALL=>{
                            tracing::warn!(event="desktop_capture_fallback",reason=%e,backend="gdi_compatibility");
                            gdi=Some(GdiCapture::new(&device,&name,spec.width,spec.height).context("GDI fallback after desktop duplication reset")?);
                            *capture_backend.lock().unwrap()="gdi_compatibility".into();
                        }
                        Err(e)=>return Err(anyhow::Error::new(e).context("DXGI acquire desktop frame")),
                        Ok(())=>{had_dxgi_frame=true;acquired=true;work_start=std::time::Instant::now();}
                    }
                }
                if no_frame {
                    if let Some(encoder)=encoder.as_mut() {
                        let mut output=Vec::new();encoder.poll(&mut output).context("hardware idle poll")?;
                        for sample in output {
                            if sample.pts_100ns==0 {continue;}
                            hardware.store(true,Ordering::Release);
                            let mut packet=vec![if spec.codec=="hevc"{5}else{4}];
                            packet.extend(sample.pts_100ns.to_le_bytes());packet.extend(sample.bytes);
                            encoded_bytes.store(packet.len() as u64,Ordering::Relaxed);
                            frames.send_replace(Some(Arc::new(packet)));count.fetch_add(1,Ordering::Relaxed);
                        }
                    }
                    std::thread::sleep(Duration::from_millis(1));continue;
                }
                struct Frame<'a>(Option<&'a IDXGIOutputDuplication>);
                impl Drop for Frame<'_> {
                    fn drop(&mut self) {
                        unsafe {
                            if let Some(dup) = self.0 {
                                let _ = dup.ReleaseFrame();
                            }
                        }
                    }
                }
                let _frame = Frame(if acquired{dup.as_ref()}else{None});
                let texture: ID3D11Texture2D = if let Some(frame)=captured_wgc.as_ref() {
                    frame.texture.clone()
                } else if let Some(gdi) = gdi.as_mut() {
                    while std::time::Instant::now() < next_gdi_frame {
                        if stop.load(Ordering::Acquire) || EMERGENCY.load(Ordering::Acquire) {
                            return Ok(());
                        }
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    work_start = std::time::Instant::now();
                    next_gdi_frame = work_start
                        + Duration::from_nanos(1_000_000_000 / u64::from(spec.refresh_hz));
                    let texture = gdi.capture(&context)?;
                    *hash.lock().unwrap() = gdi.hash();
                    texture
                } else {
                    resource.context("DXGI frame missing")?.cast()?
                };
                let frame_work_started=work_start;
                if let Some(frame)=captured_wgc.as_ref() {
                    work_start=work_start.checked_sub(frame.age()?).context("compositor timestamp outside monotonic clock")?;
                }
                let pts = (clock.elapsed().as_nanos() / 100).min(i64::MAX as u128) as i64;
                {
                    let mut pending = submitted.lock().unwrap();
                    if pending.len() >= 256 {
                        pending.pop_first();
                    }
                    pending.insert(pts, work_start);
                }
                let mut pending;
                if let Some(encoder) = encoder.as_mut() {
                    // Request periodic IDR keyframes (every 60 frames = 1s GOP) instead of all-IDR
                    // so 1440p/4K text stays razor-sharp at high bitrate with low encode latency.
                    if submitted_frames % 60 == 0 {
                        let _ = encoder.force_keyframe();
                    }
                    submitted_frames = submitted_frames.wrapping_add(1);
                    if gpu_input {
                        let nv12 = if let Some(tex) = reusable_nv12.as_ref() {
                            tex.clone()
                        } else {
                            let mut tmp = None;
                            device.CreateTexture2D(
                                &D3D11_TEXTURE2D_DESC {
                                    Width: spec.width,
                                    Height: spec.height,
                                    MipLevels: 1,
                                    ArraySize: 1,
                                    Format: DXGI_FORMAT_NV12,
                                    SampleDesc: DXGI_SAMPLE_DESC {
                                        Count: 1,
                                        Quality: 0,
                                    },
                                    Usage: D3D11_USAGE_DEFAULT,
                                    BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                                    ..Default::default()
                                },
                                None,
                                Some(&mut tmp),
                            ).context("allocate NV12 hardware encoder texture")?;
                            tmp.context("NV12 texture missing")?
                        };
                        converter
                            .as_ref()
                            .unwrap()
                            .blit(&texture, 0, &nv12)
                            .context("GPU BGRA to NV12")?;
                        pending = encoder
                            .encode_texture(&nv12, pts)
                            .context("hardware texture submission")?;
                    } else {
                        context.CopyResource(&staging, &texture);
                        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
                        context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
                        let raw = std::slice::from_raw_parts(
                            map.pData as *const u8,
                            map.RowPitch as usize * spec.height as usize,
                        );
                        let nv12 = bgra_nv12(
                            raw,
                            map.RowPitch as usize,
                            spec.width as usize,
                            spec.height as usize,
                        );
                        context.Unmap(&staging, 0);
                        pending = encoder
                            .encode_nv12(&nv12, pts)
                            .context("hardware NV12 submission")?;
                    }
                    let until = std::time::Instant::now() + Duration::from_millis(8);
                    while pending.is_empty() && std::time::Instant::now() < until {
                        encoder.poll(&mut pending).context("hardware output poll")?;
                        std::thread::yield_now();
                    }
                    for sample in pending {
                        if sample.pts_100ns == 0 {
                            continue;
                        }
                        hardware.store(true, Ordering::Release);
                        let mut packet = vec![if spec.codec == "hevc" { 5 } else { 4 }];
                        packet.extend(sample.pts_100ns.to_le_bytes());
                        packet.extend(sample.bytes);
                        encoded_bytes.store(packet.len() as u64, Ordering::Relaxed);
                        frames.send_replace(Some(Arc::new(packet)));
                        count.fetch_add(1, Ordering::Relaxed);
                    }
                } else {
                    context.CopyResource(&staging, &texture);
                    let mut map = D3D11_MAPPED_SUBRESOURCE::default();
                    context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
                    let mut raw = vec![0; spec.bytes()];
                    for row in 0..spec.height as usize {
                        std::ptr::copy_nonoverlapping(
                            (map.pData as *const u8).add(row * map.RowPitch as usize),
                            raw.as_mut_ptr().add(row * spec.width as usize * 4),
                            spec.width as usize * 4,
                        );
                    }
                    context.Unmap(&staging, 0);
                    let encoded = codec.encode(&raw)?;
                    encoded_bytes.store(encoded.len() as u64, Ordering::Relaxed);
                    frames.send_replace(Some(Arc::new(encoded)));
                    *hash.lock().unwrap() = blake3::hash(&raw).to_hex().to_string();
                    count.fetch_add(1, Ordering::Relaxed);
                }
                work_us.store(frame_work_started.elapsed().as_micros() as u64, Ordering::Relaxed);
            }
            Ok(()) // Extension restores only the display it owns, even on DXGI failure.
        })
    }
    fn render(&self, spec: VideoSpec) -> Result<()> {
        spec.validate()?;
        let (tx, rx) = std::sync::mpsc::sync_channel::<()>(1);
        let latest = Arc::new(Mutex::new(None::<Vec<u8>>));
        let incoming = latest.clone();
        let count = self.frames.clone();
        let hash = self.last_frame_hash.clone();
        let work_us = self.frame_work_us.clone();
        let encoded_bytes = self.encoded_bytes.clone();
        let callback = self.presented.clone();
        let hardware_decode = self.hardware_decode.clone();
        let codec_name = self.codec.clone();
        self.start(move |stop, ready| unsafe {
            let codec = FrameCodec::new()?;
            *codec_name.lock().unwrap() = spec.codec.clone();
            let screen = super::input::topology()?
                .into_iter()
                .find(|m| m.primary)
                .context("primary screen missing")?;
            let scale = (0.85 * (screen.rect[2] - screen.rect[0]) as f64 / spec.width as f64)
                .min(0.85 * (screen.rect[3] - screen.rect[1]) as f64 / spec.height as f64)
                .min(1.);
            let window_width = if spec.presentation == "takeover" {
                screen.rect[2] - screen.rect[0]
            } else {
                (spec.width as f64 * scale) as i32
            };
            let window_height = if spec.presentation == "takeover" {
                screen.rect[3] - screen.rect[1]
            } else {
                (spec.height as f64 * scale) as i32
            };
            let instance = GetModuleHandleW(None)?;
            let class = w!("TunaKVM.Takeover.v1");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance.into(),
                lpszClassName: class,
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);
            let h = CreateWindowExW(
                if spec.presentation == "takeover" {
                    WS_EX_TOPMOST | WS_EX_NOACTIVATE
                } else {
                    WINDOW_EX_STYLE(0)
                },
                class,
                w!("TunaKVM takeover"),
                if spec.presentation == "takeover" {
                    WS_POPUP
                } else {
                    WS_OVERLAPPEDWINDOW
                },
                screen.rect[0],
                screen.rect[1],
                window_width,
                window_height,
                None,
                None,
                Some(instance.into()),
                None,
            )?;
            struct Window(HWND);
            impl Drop for Window {
                fn drop(&mut self) {
                    OVERLAY.store(0, Ordering::Release);
                    unsafe {
                        let _ = DestroyWindow(self.0);
                    }
                }
            }
            let _window = Window(h);
            OVERLAY.store(h.0 as isize, Ordering::Release);
            let (device, context) = device(None)?;
            let mut decoder = if spec.codec == "lossless" {
                None
            } else {
                Some(super::video_gpu::Decoder::new(
                    &device,
                    spec.width,
                    spec.height,
                    spec.codec == "hevc",
                )?)
            };
            let mut client = RECT::default();
            GetClientRect(h, &mut client)?;
            let mut output_size = [
                (client.right - client.left).max(1) as u32,
                (client.bottom - client.top).max(1) as u32,
            ];
            let mut converter = super::video_gpu::Converter::scaled(
                &device,
                &context,
                spec.width,
                spec.height,
                output_size[0],
                output_size[1],
            )?;
            let dxgi: IDXGIDevice = device.cast()?;
            let factory: IDXGIFactory = dxgi.GetAdapter()?.GetParent()?;
            let desc = DXGI_SWAP_CHAIN_DESC {
                BufferDesc: DXGI_MODE_DESC {
                    Width: output_size[0],
                    Height: output_size[1],
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    ..Default::default()
                },
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                OutputWindow: h,
                Windowed: BOOL(1),
                SwapEffect: DXGI_SWAP_EFFECT_DISCARD,
                ..Default::default()
            };
            let mut swap = None;
            factory.CreateSwapChain(&device, &desc, &mut swap).ok()?;
            let swap = swap.context("swapchain missing")?;
            let mut back: Option<ID3D11Texture2D> = Some(swap.GetBuffer(0)?);
            let mut source_texture = None;
            if decoder.is_none() {
                device.CreateTexture2D(
                    &D3D11_TEXTURE2D_DESC {
                        Width: spec.width,
                        Height: spec.height,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        SampleDesc: DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).0 as u32,
                        ..Default::default()
                    },
                    None,
                    Some(&mut source_texture),
                )?;
            }
            let mut completion = None;
            device.CreateQuery(
                &D3D11_QUERY_DESC {
                    Query: D3D11_QUERY_EVENT,
                    MiscFlags: 0,
                },
                Some(&mut completion),
            )?;
            let completion = completion.context("GPU completion query missing")?;
            // Black initial frame guarantees the previous desktop is covered immediately.
            let black = vec![0u8; output_size[0] as usize * output_size[1] as usize * 4];
            context.UpdateSubresource(
                back.as_ref().unwrap(),
                0,
                None,
                black.as_ptr().cast(),
                output_size[0] * 4,
                0,
            );
            swap.Present(0, DXGI_PRESENT(0)).ok()?;
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            SetWindowPos(
                h,
                Some(if spec.presentation == "takeover" {
                    HWND_TOPMOST
                } else {
                    HWND_TOP
                }),
                screen.rect[0],
                screen.rect[1],
                window_width,
                window_height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )?;
            let _ = ready.send(Ok(()));
            while !stop.load(Ordering::Acquire) && !EMERGENCY.load(Ordering::Acquire) {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    if msg.message == WM_QUIT {
                        return Ok(());
                    }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                match rx.recv_timeout(Duration::from_millis(5)) {
                    Ok(()) => {
                        let Some(encoded) = incoming.lock().unwrap().take() else {
                            continue;
                        };
                        GetClientRect(h, &mut client)?;
                        let new_size = [
                            (client.right - client.left).max(0) as u32,
                            (client.bottom - client.top).max(0) as u32,
                        ];
                        if new_size.contains(&0) {
                            continue;
                        }
                        if new_size != output_size {
                            back.take();
                            context.ClearState();
                            swap.ResizeBuffers(
                                0,
                                new_size[0],
                                new_size[1],
                                DXGI_FORMAT_UNKNOWN,
                                DXGI_SWAP_CHAIN_FLAG(0),
                            )?;
                            output_size = new_size;
                            back = Some(swap.GetBuffer(0)?);
                            converter = super::video_gpu::Converter::scaled(
                                &device,
                                &context,
                                spec.width,
                                spec.height,
                                output_size[0],
                                output_size[1],
                            )?;
                        }
                        let back = back.as_ref().context("render target missing")?;
                        let work_start = std::time::Instant::now();
                        if let Some(decoder) = decoder.as_mut() {
                            if encoded.len() < 10 || ![4, 5].contains(&encoded[0]) {
                                bail!("compressed packet header invalid");
                            }
                            let pts = i64::from_le_bytes(encoded[1..9].try_into()?);
                            for (texture, index, presented_pts) in decoder
                                .decode(&encoded[9..], pts)
                                .context("DXVA decode access unit")?
                            {
                                converter
                                    .blit(&texture, index, back)
                                    .context("DXVA NV12 presentation conversion")?;
                                // Wait for decode/conversion work to finish before measuring
                                // presentation, rather than timing only a queued GPU command.
                                context.End(&completion);
                                context.Flush();
                                let until = std::time::Instant::now() + Duration::from_millis(500);
                                let mut finished = BOOL(0);
                                while !finished.as_bool() {
                                    context.GetData(
                                        &completion,
                                        Some((&mut finished as *mut BOOL).cast()),
                                        std::mem::size_of::<BOOL>() as u32,
                                        0,
                                    )?;
                                    if stop.load(Ordering::Acquire)
                                        || EMERGENCY.load(Ordering::Acquire)
                                    {
                                        return Ok(());
                                    }
                                    if std::time::Instant::now() > until {
                                        bail!("GPU completion timeout");
                                    }
                                    if !finished.as_bool() {
                                        std::thread::yield_now();
                                    }
                                }
                                swap.Present(0, DXGI_PRESENT(0)).ok()?;
                                hardware_decode.store(decoder.hardware, Ordering::Release);
                                count.fetch_add(1, Ordering::Relaxed);
                                if let Some(callback) = callback.lock().unwrap().as_ref() {
                                    callback(presented_pts);
                                }
                            }
                        } else {
                            let raw = codec.decode(&encoded, spec.bytes())?;
                            context.UpdateSubresource(
                                source_texture
                                    .as_ref()
                                    .context("lossless upload texture missing")?,
                                0,
                                None,
                                raw.as_ptr().cast(),
                                spec.width * 4,
                                0,
                            );
                            converter.blit(source_texture.as_ref().unwrap(), 0, back)?;
                            swap.Present(0, DXGI_PRESENT(0)).ok()?;
                            *hash.lock().unwrap() = blake3::hash(&raw).to_hex().to_string();
                            count.fetch_add(1, Ordering::Relaxed);
                        }
                        work_us.store(work_start.elapsed().as_micros() as u64, Ordering::Relaxed);
                        encoded_bytes.store(encoded.len() as u64, Ordering::Relaxed);
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    Err(_) => break,
                }
            }
            Ok(())
        })?;
        *self.inbox.lock().unwrap() = Some(Mailbox { latest, signal: tx });
        Ok(())
    }
    fn present(&self, frame: Vec<u8>) -> Result<()> {
        let inbox = self.inbox.lock().unwrap();
        let tx = inbox.as_ref().context("video renderer inactive")?;
        *tx.latest.lock().unwrap() = Some(frame);
        match tx.signal.try_send(()) {
            Ok(()) | Err(std::sync::mpsc::TrySendError::Full(_)) => Ok(()),
            Err(_) => bail!("video renderer stopped"),
        }
    }
    fn stop(&self) -> Result<()> {
        if let Some(stop) = self.cancellation.lock().unwrap().take() {
            stop.store(true, Ordering::Release);
        }
        self.inbox.lock().unwrap().take();
        if let Some(session) = self.session.lock().unwrap().take() {
            session.stop.store(true, Ordering::Release);
            session
                .join
                .join()
                .map_err(|_| anyhow::anyhow!("video actor panicked"))?;
        }
        Ok(())
    }
    fn status(&self) -> Value {
        let backend = self.capture_backend.lock().unwrap().clone();
        let definition = if backend == "wgc_gpu" {
            "WGC compositor QPC timestamp to remote GPU completion, Present return and authenticated acknowledgement received; includes framepool wait and reverse network; excludes display scanout"
        } else if backend == "gdi_compatibility" {
            "GDI desktop BitBlt begin to remote GPU completion, Present return and authenticated acknowledgement received; includes reverse network; excludes display scanout"
        } else {
            "DXGI acquired frame to remote GPU completion, Present return and authenticated acknowledgement received; includes reverse network; excludes display scanout"
        };
        let mut latencies = self.latencies.lock().unwrap().clone();
        latencies.sort_unstable();
        let n = latencies.len();
        let latency = if n == 0 {
            Value::Null
        } else {
            json!({"samples":n,"min":latencies[0],"p50":latencies[n/2],"p95":latencies[(95*n).div_ceil(100)-1],"max":latencies[n-1],"definition":definition})
        };
        json!({"capture_backend":backend,"hardware_encoder":*self.encoder_name.lock().unwrap(),"encoder_input_memory":if !self.hardware.load(Ordering::Acquire){Value::Null}else if self.gpu_input.load(Ordering::Acquire){json!("gpu_nv12_texture")}else{json!("cpu_nv12_upload")},"capture_to_present_ack_us":latency,"running":self.running.load(Ordering::Acquire),"frames":self.frames.load(Ordering::Relaxed),"overlay":OVERLAY.load(Ordering::Acquire)!=0,"last_error":*self.error.lock().unwrap(),"codec":*self.codec.lock().unwrap(),"hardware_encoding":self.hardware.load(Ordering::Acquire),"hardware_decoding":self.hardware_decode.load(Ordering::Acquire),"intra_only":false,"last_frame_hash":*self.last_frame_hash.lock().unwrap(),"frame_work_us":self.frame_work_us.load(Ordering::Relaxed),"encoded_bytes":self.encoded_bytes.load(Ordering::Relaxed)})
    }
}
impl Drop for NativeVideo {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
unsafe extern "system" fn window_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_SETCURSOR => {
            let _ = SetCursor(None);
            LRESULT(1)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(h);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, w, l),
    }
}
struct GpuCapturePipeline {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    converter: super::video_gpu::Converter,
    encoder: super::media_foundation::HardwareEncoder,
    capture: super::video_wgc::Capture,
}
unsafe fn encoder_gpu_capture(name: &[u16], spec: &VideoSpec) -> Result<GpuCapturePipeline> {
    let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
    let mut failures = Vec::new();
    for index in 0..16 {
        let Ok(adapter) = factory.EnumAdapters1(index) else {
            break;
        };
        let desc = adapter.GetDesc1()?;
        if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            continue;
        }
        let result = (|| -> Result<GpuCapturePipeline> {
            let (device, context) = device(Some(&adapter))?;
            let converter =
                super::video_gpu::Converter::new(&device, &context, spec.width, spec.height)?;
            let encoder = super::media_foundation::HardwareEncoder::with_device(
                spec.width,
                spec.height,
                spec.codec == "hevc",
                &device,
            )?;
            let capture = super::video_wgc::Capture::new(
                &device,
                name,
                spec.width,
                spec.height,
                spec.refresh_hz,
            )?;
            Ok(GpuCapturePipeline {
                device,
                context,
                converter,
                encoder,
                capture,
            })
        })();
        match result {
            Ok(pipeline) => return Ok(pipeline),
            Err(e) => failures.push(format!("{}: {e:#}", text(&desc.Description))),
        }
    }
    bail!(
        "no encoder-compatible GPU capture device: {}",
        failures.join("; ")
    )
}
/// Persistent GDI fallback for third-party display drivers that never signal DXGI updates.
/// Pixels always come from the active OS desktop; this is not a generated video source.
struct GdiCapture {
    screen: HDC,
    memory: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    pixels: *mut std::ffi::c_void,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    texture: ID3D11Texture2D,
}
impl GdiCapture {
    unsafe fn new(device: &ID3D11Device, name: &[u16], w: u32, h: u32) -> Result<Self> {
        let mut mode = DEVMODEW {
            dmSize: std::mem::size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        anyhow::ensure!(
            EnumDisplaySettingsW(PCWSTR(name.as_ptr()), ENUM_CURRENT_SETTINGS, &mut mode).as_bool(),
            "GDI display mode unavailable"
        );
        anyhow::ensure!(
            mode.dmPelsWidth == w && mode.dmPelsHeight == h,
            "GDI display mode changed"
        );
        let position = mode.Anonymous1.Anonymous2.dmPosition;
        let screen = GetDC(None);
        anyhow::ensure!(!screen.is_invalid(), "desktop DC unavailable");
        let memory = CreateCompatibleDC(Some(screen));
        if memory.is_invalid() {
            ReleaseDC(None, screen);
            bail!("compatible desktop DC unavailable");
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = std::ptr::null_mut();
        let bitmap =
            match CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut pixels, None, 0) {
                Ok(v) => v,
                Err(e) => {
                    let _ = DeleteDC(memory);
                    ReleaseDC(None, screen);
                    return Err(e.into());
                }
            };
        let previous = SelectObject(memory, HGDIOBJ(bitmap.0));
        let mut texture = None;
        let result = device.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).0 as u32,
                ..Default::default()
            },
            None,
            Some(&mut texture),
        );
        if let Err(e) = result {
            let _ = SelectObject(memory, previous);
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            let _ = DeleteDC(memory);
            ReleaseDC(None, screen);
            return Err(e.into());
        }
        Ok(Self {
            screen,
            memory,
            bitmap,
            previous,
            pixels,
            x: position.x,
            y: position.y,
            w,
            h,
            texture: texture.context("GDI upload texture missing")?,
        })
    }
    unsafe fn capture(&self, context: &ID3D11DeviceContext) -> Result<ID3D11Texture2D> {
        BitBlt(
            self.memory,
            0,
            0,
            self.w as i32,
            self.h as i32,
            Some(self.screen),
            self.x,
            self.y,
            SRCCOPY | CAPTUREBLT,
        )
        .context("capture real GDI desktop")?;
        anyhow::ensure!(GdiFlush().as_bool(), "desktop GDI flush failed");
        context.UpdateSubresource(&self.texture, 0, None, self.pixels, self.w * 4, 0);
        Ok(self.texture.clone())
    }
    unsafe fn hash(&self) -> String {
        blake3::hash(std::slice::from_raw_parts(
            self.pixels.cast::<u8>(),
            self.w as usize * self.h as usize * 4,
        ))
        .to_hex()
        .to_string()
    }
}
impl Drop for GdiCapture {
    fn drop(&mut self) {
        unsafe {
            let _ = SelectObject(self.memory, self.previous);
            let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            let _ = DeleteDC(self.memory);
            ReleaseDC(None, self.screen);
        }
    }
}
unsafe fn device(adapter: Option<&IDXGIAdapter1>) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let mut device = None;
    let mut context = None;
    let base: Option<IDXGIAdapter> = adapter.map(|a| a.cast()).transpose()?;
    let create =
        |flags, device: &mut Option<ID3D11Device>, context: &mut Option<ID3D11DeviceContext>| {
            D3D11CreateDevice(
                base.as_ref(),
                if adapter.is_some() {
                    D3D_DRIVER_TYPE_UNKNOWN
                } else {
                    D3D_DRIVER_TYPE_HARDWARE
                },
                HMODULE::default(),
                flags,
                None,
                D3D11_SDK_VERSION,
                Some(device),
                None,
                Some(context),
            )
        };
    create(
        D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
        &mut device,
        &mut context,
    )
    .or_else(|_| create(D3D11_CREATE_DEVICE_BGRA_SUPPORT, &mut device, &mut context))?;
    let device = device.context("D3D11 device missing")?;
    let context = context.context("D3D11 context missing")?;
    if let Ok(multithread) = context.cast::<ID3D11Multithread>() {
        let _ = multithread.SetMultithreadProtected(true);
    }
    Ok((device, context))
}
unsafe fn duplication(
    name: &[u16],
) -> Result<(ID3D11Device, ID3D11DeviceContext, IDXGIOutputDuplication)> {
    let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
    for i in 0..32 {
        let Ok(adapter) = factory.EnumAdapters1(i) else {
            break;
        };
        for j in 0..32 {
            let Ok(output) = adapter.EnumOutputs(j) else {
                break;
            };
            let d = output.GetDesc()?;
            if text(&d.DeviceName) == text(name) {
                let (device, context) = device(Some(&adapter))?;
                let dup = output.cast::<IDXGIOutput1>()?.DuplicateOutput(&device)?;
                return Ok((device, context, dup));
            }
        }
    }
    bail!("virtual display DXGI output unavailable")
}
fn text(wide: &[u16]) -> String {
    String::from_utf16_lossy(&wide[..wide.iter().position(|c| *c == 0).unwrap_or(wide.len())])
}
fn managed_outputs() -> Vec<DISPLAY_DEVICEW> {
    let mut outputs = Vec::new();
    for i in 0..64 {
        let mut display = DISPLAY_DEVICEW {
            cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        if !unsafe { EnumDisplayDevicesW(None, i, &mut display, 0) }.as_bool() {
            break;
        }
        if text(&display.DeviceString) == "Virtual Display Driver" {
            outputs.push(display);
        }
    }
    outputs
}

unsafe fn unused_managed_display() -> Result<DISPLAY_DEVICEW> {
    let outputs = managed_outputs();
    if outputs.is_empty() {
        bail!("MttVDD adapter not detected; verify compatibility and driver signature before installation");
    }
    outputs.into_iter()
        .find(|d| (d.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP).0 == 0)
        .context("no unoccupied MttVDD output available")
}

// A display name can be reused after a hotplug. Verify the adapter key too.
pub(super) fn idle_outputs() -> Vec<(String, String)> {
    managed_outputs().into_iter()
        .filter(|d| (d.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP).0 == 0)
        .map(|d| (text(&d.DeviceName), text(&d.DeviceKey)))
        .collect()
}

pub(super) fn lease_path(audio: &std::path::Path, name: &str) -> std::path::PathBuf {
    let suffix: String = name.chars().filter(char::is_ascii_alphanumeric).collect();
    audio.with_extension(format!("{suffix}.lease"))
}

struct Extension {
    name: Vec<u16>,
    adapter_key: String,
    lease: Option<std::path::PathBuf>,
}
impl Extension {
    unsafe fn activate(spec: &VideoSpec) -> Result<Self> {
        let display = unused_managed_display()?;
        let name = display.DeviceName.to_vec();
        // Never borrow or reconfigure a pre-existing active virtual desktop.
        if (display.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP).0 != 0 {
            bail!("managed virtual display is already in use; detach it before takeover");
        }
        let adapter_key = text(&display.DeviceKey);
        let screens = super::input::topology()?;
        let left = screens.iter().map(|s| s.rect[0]).min().unwrap_or(0);
        let top = screens.iter().map(|s| s.rect[1]).min().unwrap_or(0);
        let right = screens.iter().map(|s| s.rect[2]).max().unwrap_or(0);
        let bottom = screens.iter().map(|s| s.rect[3]).max().unwrap_or(0);
        let mut mode = DEVMODEW {
            dmSize: std::mem::size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        let mut found = false;
        for index in 0..1024 {
            if !EnumDisplaySettingsW(
                PCWSTR(name.as_ptr()),
                ENUM_DISPLAY_SETTINGS_MODE(index),
                &mut mode,
            )
            .as_bool()
            {
                break;
            }
            if mode.dmPelsWidth == spec.width
                && mode.dmPelsHeight == spec.height
                && mode.dmDisplayFrequency == spec.refresh_hz
            {
                found = true;
                break;
            }
        }
        if !found {
            bail!("virtual driver does not offer negotiated resolution/refresh");
        }
        mode.dmPelsWidth = spec.width;
        mode.dmPelsHeight = spec.height;
        mode.dmDisplayFrequency = spec.refresh_hz;
        mode.dmBitsPerPel = 32;
        mode.Anonymous1.Anonymous2.dmPosition = match spec.edge.as_str() {
            "left" => POINTL {
                x: left - spec.width as i32,
                y: top,
            },
            "top" => POINTL {
                x: left,
                y: top - spec.height as i32,
            },
            "bottom" => POINTL { x: left, y: bottom },
            _ => POINTL { x: right, y: top },
        };
        mode.dmFields =
            DM_POSITION | DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY | DM_BITSPERPEL;
        // The watchdog must see a claim before the first topology mutation.
        let lease = std::env::var_os("TUNAKVM_AUDIO_RECOVERY")
            .map(|audio| lease_path(std::path::Path::new(&audio), &text(&name)));
        if let Some(path) = &lease {
            use std::io::Write;
            let mut marker = std::fs::OpenOptions::new().create_new(true).write(true).open(path)?;
            marker.write_all(adapter_key.as_bytes())?;
            marker.sync_all()?;
        }
        let code = ChangeDisplaySettingsExW(
            PCWSTR(name.as_ptr()),
            Some(&mode),
            None,
            CDS_UPDATEREGISTRY | CDS_NORESET,
            None,
        );
        if code != DISP_CHANGE_SUCCESSFUL {
            if let Some(path) = &lease {
                let _ = std::fs::remove_file(path);
            }
            bail!("virtual display activation failed: {}", code.0);
        }
        let extension = Self { name, adapter_key, lease };
        let committed = ChangeDisplaySettingsExW(None, None, None, CDS_TYPE(0), None);
        if committed != DISP_CHANGE_SUCCESSFUL {
            bail!("virtual display topology commit failed: {}", committed.0);
        }
        let expected = text(&extension.name);
        for _ in 0..20 {
            if super::input::topology()?.iter().any(|m| {
                m.name == expected && !m.primary && m.physical == [spec.width, spec.height]
                    && screens.iter().all(|before| before.name != m.name && before.rect != m.rect)
            }) {
                return Ok(extension);
            }
            thread::sleep(Duration::from_millis(50));
        }
        bail!("independent extended desktop not confirmed")
    }
}
impl Drop for Extension {
    fn drop(&mut self) {
        if let Err(error) = detach_managed_display(&text(&self.name), &self.adapter_key) {
            tracing::error!(event = "restore_virtual_display", %error);
        } else if let Some(path) = &self.lease {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Independent XPRESS frames use the OS compressor; there is no temporal decoding state.
struct FrameCodec {
    encoder: COMPRESSOR_HANDLE,
    decoder: DECOMPRESSOR_HANDLE,
}
impl FrameCodec {
    unsafe fn new() -> Result<Self> {
        let mut encoder = COMPRESSOR_HANDLE::default();
        CreateCompressor(COMPRESS_ALGORITHM_XPRESS, None, &mut encoder)?;
        let mut decoder = DECOMPRESSOR_HANDLE::default();
        if let Err(e) = CreateDecompressor(COMPRESS_ALGORITHM_XPRESS, None, &mut decoder) {
            let _ = CloseCompressor(encoder);
            return Err(e.into());
        }
        Ok(Self { encoder, decoder })
    }
    unsafe fn encode(&self, raw: &[u8]) -> Result<Vec<u8>> {
        let rle = crate::video::encode(raw);
        if rle.len() < raw.len() / 16 {
            return Ok(rle);
        }
        let mut out = vec![2u8; raw.len() + 1];
        let mut written = 0;
        if Compress(
            self.encoder,
            Some(raw.as_ptr().cast()),
            raw.len(),
            Some(out.as_mut_ptr().add(1).cast()),
            raw.len(),
            &mut written,
        )
        .is_ok()
            && written + 1 < rle.len()
        {
            out.truncate(written + 1);
            Ok(out)
        } else {
            Ok(rle)
        }
    }
    unsafe fn decode(&self, encoded: &[u8], bytes: usize) -> Result<Vec<u8>> {
        if encoded.first() != Some(&2) {
            return crate::video::decode(encoded, bytes);
        }
        if bytes == 0 || bytes > 3840 * 2160 * 4 || encoded.len() > bytes + 1 {
            bail!("invalid compressed video size");
        }
        let mut raw = vec![0; bytes];
        let mut written = 0;
        Decompress(
            self.decoder,
            Some(encoded[1..].as_ptr().cast()),
            encoded.len() - 1,
            Some(raw.as_mut_ptr().cast()),
            bytes,
            Some(&mut written),
        )?;
        if written != bytes {
            bail!("compressed video frame size mismatch");
        }
        Ok(raw)
    }
}
impl Drop for FrameCodec {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseCompressor(self.encoder);
            let _ = CloseDecompressor(self.decoder);
        }
    }
}
#[cfg(test)]
mod compression_tests {
    use super::*;
    #[test]
    fn native_frame_codec_checks_exact_uncompressed_size() -> Result<()> {
        unsafe {
            let codec = FrameCodec::new()?;
            let raw: Vec<u8> = (0..1024 * 64).map(|i| (i % 255) as u8).collect();
            let encoded = codec.encode(&raw)?;
            assert_eq!(encoded[0], 2);
            assert!(encoded.len() < raw.len() / 2);
            assert_eq!(codec.decode(&encoded, raw.len())?, raw);
            assert!(codec.decode(&encoded, raw.len() - 4).is_err());
            Ok(())
        }
    }
}

pub(super) fn detach_managed_display(name: &str, key: &str) -> Result<()> {
    unsafe {
        let d = managed_outputs().into_iter()
            .find(|d| text(&d.DeviceName) == name && text(&d.DeviceKey) == key)
            .context("managed display identity changed")?;
        if (d.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP).0 == 0 {
            return Ok(());
        }
        if (d.StateFlags & DISPLAY_DEVICE_PRIMARY_DEVICE).0 != 0 {
            bail!("refusing to detach primary display");
        }
        let mut mode = DEVMODEW {
            dmSize: std::mem::size_of::<DEVMODEW>() as u16,
            dmFields: DM_POSITION | DM_PELSWIDTH | DM_PELSHEIGHT,
            ..Default::default()
        };
        let code = ChangeDisplaySettingsExW(
            PCWSTR(d.DeviceName.as_ptr()),
            Some(&mut mode),
            None,
            CDS_UPDATEREGISTRY | CDS_NORESET,
            None,
        );
        if code != DISP_CHANGE_SUCCESSFUL {
            bail!("watchdog detach failed {}", code.0);
        }
        let code = ChangeDisplaySettingsExW(None, None, None, CDS_TYPE(0), None);
        if code != DISP_CHANGE_SUCCESSFUL {
            bail!("watchdog commit failed {}", code.0);
        }
        Ok(())
    }
}

fn bgra_nv12(raw: &[u8], pitch: usize, w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0; w * h * 3 / 2];
    let workers = if w * h >= 1920 * 1080 {
        std::thread::available_parallelism()
            .map(|n| n.get().min(4))
            .unwrap_or(1)
    } else {
        1
    };
    let rows = (h / 2).div_ceil(workers) * 2;
    let (luma, chroma) = out.split_at_mut(w * h);
    // Each worker owns complete 2-row macroblocks and disjoint Y/UV slices.
    // Convert each BGRA pixel once instead of reading the whole picture twice.
    std::thread::scope(|scope| {
        for (index, (y_plane, uv_plane)) in luma
            .chunks_mut(rows * w)
            .zip(chroma.chunks_mut(rows * w / 2))
            .enumerate()
        {
            let start = index * rows;
            let mut convert =
                move || {
                    for y in (0..y_plane.len() / w).step_by(2) {
                        for x in (0..w).step_by(2) {
                            let (mut r, mut g, mut b) = (0i32, 0i32, 0i32);
                            for dy in 0..2 {
                                for dx in 0..2 {
                                    let i = (start + y + dy) * pitch + (x + dx) * 4;
                                    let (pb, pg, pr) =
                                        (raw[i] as i32, raw[i + 1] as i32, raw[i + 2] as i32);
                                    y_plane[(y + dy) * w + x + dx] =
                                        (((66 * pr + 129 * pg + 25 * pb + 128) >> 8) + 16)
                                            .clamp(0, 255)
                                            as u8;
                                    r += pr;
                                    g += pg;
                                    b += pb;
                                }
                            }
                            r /= 4;
                            g /= 4;
                            b /= 4;
                            let i = y / 2 * w + x;
                            uv_plane[i] = (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128)
                                .clamp(0, 255) as u8;
                            uv_plane[i + 1] = (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128)
                                .clamp(0, 255) as u8;
                        }
                    }
                };
            if workers == 1 {
                convert();
            } else {
                scope.spawn(convert);
            }
        }
    });
    out
}

#[cfg(test)]
mod nv12_tests {
    #[test]
    fn limited_range_color_bands_preserve_padded_stride_and_parallel_rows() {
        let (w, h) = (1920, 1080);
        let pitch = w * 4 + 32;
        let mut raw = vec![0u8; pitch * h];
        // BT.601 limited range: black, white, red, blue. Bands cross worker boundaries.
        let colors = [
            ([0, 0, 0, 255], [16, 128, 128]),
            ([255, 255, 255, 255], [235, 128, 128]),
            ([0, 0, 255, 255], [82, 90, 240]),
            ([255, 0, 0, 255], [41, 240, 110]),
        ];
        for y in 0..h {
            for x in 0..w {
                raw[y * pitch + x * 4..y * pitch + x * 4 + 4]
                    .copy_from_slice(&colors[(y / 2) % 4].0);
            }
        }
        let nv12 = super::bgra_nv12(&raw, pitch, w, h);
        for y in 0..h {
            assert!(nv12[y * w..(y + 1) * w]
                .iter()
                .all(|&v| v == colors[(y / 2) % 4].1[0]));
        }
        for y in 0..h / 2 {
            for x in (0..w).step_by(2) {
                assert_eq!(
                    &nv12[w * h + y * w + x..w * h + y * w + x + 2],
                    &colors[y % 4].1[1..]
                );
            }
        }
    }
}
