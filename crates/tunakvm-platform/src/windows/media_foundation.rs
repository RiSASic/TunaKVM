//! Native hardware MFT discovery. Registration is not claimed as active encoding.
use anyhow::{Context, Result};
use serde_json::{json, Value};
use windows::{
    core::*,
    Win32::{Media::MediaFoundation::*, System::Com::*},
};
pub struct Foundation;
impl Foundation {
    pub fn start() -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
                CoUninitialize();
                return Err(e.into());
            }
        }
        Ok(Self)
    }
}
impl Drop for Foundation {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}
unsafe fn enumerate(category: GUID, codec: GUID, encode: bool) -> Result<Vec<IMFActivate>> {
    let kind = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: codec,
    };
    let mut ptr = std::ptr::null_mut();
    let mut count = 0;
    MFTEnumEx(
        category,
        MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
        if encode { None } else { Some(&kind) },
        if encode { Some(&kind) } else { None },
        &mut ptr,
        &mut count,
    )?;
    let mut out = Vec::new();
    if !ptr.is_null() {
        for i in 0..count as usize {
            if let Some(a) = (*ptr.add(i)).take() {
                out.push(a);
            }
        }
        CoTaskMemFree(Some(ptr.cast()));
    }
    Ok(out)
}
unsafe fn name(a: &IMFActivate) -> Result<String> {
    let mut text = PWSTR::null();
    let mut count = 0;
    a.GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut text, &mut count)?;
    let value = text.to_string();
    CoTaskMemFree(Some(text.0.cast()));
    Ok(value?)
}
pub fn probe() -> Result<Value> {
    let _foundation = Foundation::start()?;
    let mut codecs = Vec::new();
    unsafe {
        for (label, subtype) in [("hevc", MFVideoFormat_HEVC), ("h264", MFVideoFormat_H264)] {
            for (direction, category, encode) in [
                ("encode", MFT_CATEGORY_VIDEO_ENCODER, true),
                ("decode", MFT_CATEGORY_VIDEO_DECODER, false),
            ] {
                let entries = enumerate(category, subtype, encode)?;
                for a in entries {
                    codecs.push(json!({"codec":label,"direction":direction,"hardware_registered":true,"name":name(&a)?}));
                }
            }
        }
    }
    Ok(json!({"hardware_mfts":codecs,"active_encoding":false,"transport_codec":"bgra_lossless"}))
}

/// Asynchronous hardware encoder. CPU NV12 is supported for diagnostics; callers
/// may submit NV12 D3D11 textures after attaching the capture device manager.
pub struct HardwareEncoder {
    transform: IMFTransform,
    events: IMFMediaEventGenerator,
    info: MFT_OUTPUT_STREAM_INFO,
    manager: Option<IMFDXGIDeviceManager>,
    pub codec: String,
    pub name: String,
    width: u32,
    height: u32,
    parameters: std::collections::BTreeMap<u8, Vec<u8>>,
    credits: u32,
    _foundation: Foundation,
}
pub struct EncodedSample {
    pub keyframe: bool,
    pub bytes: Vec<u8>,
    pub pts_100ns: i64,
}
impl HardwareEncoder {
    pub fn new(width: u32, height: u32, hevc: bool) -> Result<Self> {
        Self::new_internal(width, height, hevc, None)
    }
    pub fn with_device(
        width: u32,
        height: u32,
        hevc: bool,
        device: &windows::Win32::Graphics::Direct3D11::ID3D11Device,
    ) -> Result<Self> {
        Self::new_internal(width, height, hevc, Some(device))
    }
    fn new_internal(
        width: u32,
        height: u32,
        hevc: bool,
        device: Option<&windows::Win32::Graphics::Direct3D11::ID3D11Device>,
    ) -> Result<Self> {
        anyhow::ensure!(
            width > 0
                && height > 0
                && width <= 8192
                && height <= 8192
                && width % 2 == 0
                && height % 2 == 0,
            "NV12 requires bounded even dimensions"
        );
        let foundation = Foundation::start()?;
        unsafe {
            let subtype = if hevc {
                MFVideoFormat_HEVC
            } else {
                MFVideoFormat_H264
            };
            // Determine target vendor from capture D3D11 adapter so multi-GPU hosts (e.g. Intel iGPU + NVIDIA RTX)
            // always prefer the matching discrete GPU encoder (NVENC / AMF) instead of cross-GPU fallback.
            let preferred_vendor: u32 = device
                .and_then(|d| {
                    let dxgi: windows::Win32::Graphics::Dxgi::IDXGIDevice = d.cast().ok()?;
                    let adapter = dxgi.GetAdapter().ok()?;
                    let desc = adapter.GetDesc().ok()?;
                    Some(desc.VendorId)
                })
                .unwrap_or(0);
            let mut activations = enumerate(MFT_CATEGORY_VIDEO_ENCODER, subtype, true)?;
            activations.sort_by_key(|a| {
                let n = name(a).unwrap_or_default().to_ascii_lowercase();
                let is_nv = n.contains("nvidia") || n.contains("nvenc");
                let is_amd = n.contains("amd") || n.contains("amf");
                let is_intel = n.contains("intel") || n.contains("quick sync") || n.contains("qsv");
                let vendor_match = match preferred_vendor {
                    0x10DE => is_nv,
                    0x1002 => is_amd,
                    0x8086 => is_intel,
                    _ => false,
                };
                let tier = if vendor_match {
                    0
                } else if is_nv {
                    1
                } else if is_amd {
                    2
                } else if is_intel {
                    3
                } else {
                    4
                };
                tier
            });
            // Dynamic resolution-aware bitrate: avoid starving 1440p/4K text clarity.
            let pixels = u64::from(width) * u64::from(height);
            let target_bitrate: u32 = if pixels > 2560 * 1440 {
                55_000_000
            } else if pixels > 1920 * 1080 {
                35_000_000
            } else {
                20_000_000
            };
            let mut failures = Vec::new();
            for activation in activations {
                let friendly = name(&activation)?;
                let result=(||->Result<(IMFTransform,IMFMediaEventGenerator,MFT_OUTPUT_STREAM_INFO,Option<IMFDXGIDeviceManager>)>{
                    let transform:IMFTransform=activation.ActivateObject()?;
                    let attrs=transform.GetAttributes()?;attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK,1)?;
                    attrs.SetUINT32(&MF_LOW_LATENCY,1)?;
                    // The manager belongs to format negotiation, before BEGIN_STREAMING.
                    let manager = if let Some(device) = device {
                        anyhow::ensure!(attrs.GetUINT32(&MF_SA_D3D11_AWARE).unwrap_or(0) != 0, "encoder is not D3D11 aware");
                        let mut token=0;let mut manager=None;
                        MFCreateDXGIDeviceManager(&mut token,&mut manager)?;
                        let manager=manager.context("DXGI device manager missing")?;
                        manager.ResetDevice(device,token)?;
                        transform.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER,manager.as_raw() as usize)?;
                        Some(manager)
                    } else {None};
                    let output=MFCreateMediaType()?;
                    output.SetGUID(&MF_MT_MAJOR_TYPE,&MFMediaType_Video)?;output.SetGUID(&MF_MT_SUBTYPE,&subtype)?;
                    output.SetUINT32(&MF_MT_AVG_BITRATE,target_bitrate)?;output.SetUINT32(&MF_MT_INTERLACE_MODE,2)?;
                    output.SetUINT64(&MF_MT_FRAME_SIZE,((width as u64)<<32)|height as u64)?;
                    output.SetUINT64(&MF_MT_FRAME_RATE,(60u64<<32)|1)?;output.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO,(1u64<<32)|1)?;
                    transform.SetOutputType(0,&output,0)?;
                    let input=MFCreateMediaType()?;
                    input.SetGUID(&MF_MT_MAJOR_TYPE,&MFMediaType_Video)?;input.SetGUID(&MF_MT_SUBTYPE,&MFVideoFormat_NV12)?;
                    input.SetUINT32(&MF_MT_INTERLACE_MODE,2)?;
                    input.SetUINT64(&MF_MT_FRAME_SIZE,((width as u64)<<32)|height as u64)?;
                    input.SetUINT64(&MF_MT_FRAME_RATE,(60u64<<32)|1)?;input.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO,(1u64<<32)|1)?;
                    transform.SetInputType(0,&input,0)?;
                    {
                        let api=transform.cast::<ICodecAPI>()?;
                        // A hardware transform refusing zero B frames is not suitable here.
                        api.SetValue(&CODECAPI_AVEncMPVDefaultBPictureCount,&windows::Win32::System::Variant::VARIANT::from(0u32))?;
                        let _=api.SetValue(&CODECAPI_AVLowLatencyMode,&windows::Win32::System::Variant::VARIANT::from(true));
                        let _=api.SetValue(&CODECAPI_AVEncMPVGOPSize,&windows::Win32::System::Variant::VARIANT::from(60u32));
                        let _=api.SetValue(&CODECAPI_AVEncCommonQuality,&windows::Win32::System::Variant::VARIANT::from(85u32));
                    }

                    let events=transform.cast::<IMFMediaEventGenerator>()?;
                    let info=transform.GetOutputStreamInfo(0)?;
                    transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,0)?;
                    transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM,0)?;
                    Ok((transform,events,info,manager))
                })();
                match result {
                    Ok((transform, events, info, manager)) => {
                        return Ok(Self {
                            transform,
                            events,
                            info,
                            manager,
                            codec: if hevc { "hevc" } else { "h264" }.into(),
                            name: friendly,
                            width,
                            height,
                            parameters: Default::default(),
                            credits: 0,
                            _foundation: foundation,
                        })
                    }
                    Err(e) => {
                        let _ = activation.ShutdownObject();
                        failures.push(format!("{friendly}: {e:#}"));
                    }
                }
            }
            anyhow::bail!(
                "no usable low latency hardware encoder: {}",
                failures.join("; ")
            )
        }
    }
    pub fn set_bitrate(&self, bits_per_second: u32) -> Result<()> {
        anyhow::ensure!(
            (100_000..=200_000_000).contains(&bits_per_second),
            "invalid bitrate"
        );
        unsafe {
            self.transform.cast::<ICodecAPI>()?.SetValue(
                &CODECAPI_AVEncCommonMeanBitRate,
                &windows::Win32::System::Variant::VARIANT::from(bits_per_second),
            )?;
        }
        Ok(())
    }
    pub fn force_keyframe(&self) -> Result<()> {
        unsafe {
            self.transform.cast::<ICodecAPI>()?.SetValue(
                &CODECAPI_AVEncVideoForceKeyFrame,
                &windows::Win32::System::Variant::VARIANT::from(1u32),
            )?;
        }
        Ok(())
    }
    fn submit(&mut self, sample: &IMFSample) -> Result<Vec<EncodedSample>> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(100);
        let mut output = Vec::new();
        while self.credits == 0 {
            self.poll(&mut output)?;
            anyhow::ensure!(
                std::time::Instant::now() < deadline,
                "hardware encoder input deadline"
            );
            if self.credits == 0 {
                std::thread::sleep(std::time::Duration::from_micros(100));
            }
        }
        unsafe {
            self.transform.ProcessInput(0, sample, 0)?;
        }
        self.credits -= 1;
        self.poll(&mut output)?;
        Ok(output)
    }
    pub fn encode_nv12(&mut self, bytes: &[u8], pts_100ns: i64) -> Result<Vec<EncodedSample>> {
        anyhow::ensure!(
            bytes.len() == self.width as usize * self.height as usize * 3 / 2,
            "NV12 byte length mismatch"
        );
        unsafe {
            let buffer = MFCreateMemoryBuffer(bytes.len() as u32)?;
            let mut pointer = std::ptr::null_mut();
            buffer.Lock(&mut pointer, None, None)?;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer, bytes.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(bytes.len() as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(pts_100ns)?;
            sample.SetSampleDuration(10_000_000 / 60)?;
            self.submit(&sample)
        }
    }
    pub fn encode_texture(
        &mut self,
        texture: &windows::Win32::Graphics::Direct3D11::ID3D11Texture2D,
        pts_100ns: i64,
    ) -> Result<Vec<EncodedSample>> {
        anyhow::ensure!(
            self.manager.is_some(),
            "attach device manager before texture submission"
        );
        unsafe {
            use windows::Win32::Graphics::{Direct3D11::*, Dxgi::Common::DXGI_FORMAT_NV12};
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut desc);
            anyhow::ensure!(
                desc.Width == self.width
                    && desc.Height == self.height
                    && desc.Format == DXGI_FORMAT_NV12,
                "encoder texture format mismatch"
            );
            let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, texture, 0, false)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(pts_100ns)?;
            sample.SetSampleDuration(10_000_000 / 60)?;
            self.submit(&sample)
        }
    }
    fn read_output(&mut self) -> Result<Option<EncodedSample>> {
        unsafe {
            for _ in 0..3 {
                let mut data = MFT_OUTPUT_DATA_BUFFER::default();
                if self.info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 == 0 {
                    anyhow::ensure!(
                        self.info.cbSize <= 32 * 1024 * 1024,
                        "encoder output buffer too large"
                    );
                    let sample = MFCreateSample()?;
                    sample.AddBuffer(&MFCreateMemoryBuffer(self.info.cbSize.max(1024 * 1024))?)?;
                    data.pSample = std::mem::ManuallyDrop::new(Some(sample));
                }
                let mut status = 0;
                let result =
                    self.transform
                        .ProcessOutput(0, std::slice::from_mut(&mut data), &mut status);
                let sample = std::mem::ManuallyDrop::take(&mut data.pSample);
                drop(std::mem::ManuallyDrop::take(&mut data.pEvents));
                if result
                    .as_ref()
                    .is_err_and(|e| e.code() == MF_E_TRANSFORM_STREAM_CHANGE)
                {
                    drop(sample);
                    let kind = self.transform.GetOutputAvailableType(0, 0)?;
                    self.transform.SetOutputType(0, &kind, 0)?;
                    self.info = self.transform.GetOutputStreamInfo(0)?;
                    // Async output credit belongs to the consumed HaveOutput event.
                    // A new event must arrive before ProcessOutput is called again.
                    return Ok(None);
                }
                result?;
                let Some(sample) = sample else {
                    return Ok(None);
                };
                let buffer = sample.ConvertToContiguousBuffer()?;
                let mut pointer = std::ptr::null_mut();
                let mut len = 0;
                buffer.Lock(&mut pointer, None, Some(&mut len))?;
                let mut bytes = std::slice::from_raw_parts(pointer, len as usize).to_vec();
                buffer.Unlock()?;
                let hevc = self.codec == "hevc";
                let units = tunakvm_protocol::media::annex_b_units(&bytes, hevc);
                let present: std::collections::BTreeSet<_> = units.iter().map(|u| u.0).collect();
                for (kind, unit) in units {
                    if (hevc && (32..=34).contains(&kind)) || (!hevc && [7, 8].contains(&kind)) {
                        self.parameters.insert(kind, unit.to_vec());
                    }
                }
                let keyframe = tunakvm_protocol::media::is_random_access(&bytes, hevc);
                if keyframe {
                    let mut missing = Vec::new();
                    for (kind, data) in &self.parameters {
                        if !present.contains(kind) {
                            missing.extend(data);
                        }
                    }
                    if !missing.is_empty() {
                        missing.extend(bytes);
                        bytes = missing;
                    }
                }
                return Ok(Some(EncodedSample {
                    keyframe,
                    bytes,
                    pts_100ns: sample.GetSampleTime()?,
                }));
            }
        }
        anyhow::bail!("encoder repeatedly changed output format")
    }
    pub fn poll(&mut self, out: &mut Vec<EncodedSample>) -> Result<()> {
        unsafe {
            for _ in 0..128 {
                let event = match self.events.GetEvent(MF_EVENT_FLAG_NO_WAIT) {
                    Ok(e) => e,
                    Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => break,
                    Err(e) => return Err(e.into()),
                };
                event.GetStatus()?.ok()?;
                match event.GetType()? as i32 {
                    x if x == METransformNeedInput.0 => {
                        self.credits = self.credits.saturating_add(1)
                    }
                    x if x == METransformHaveOutput.0 => {
                        if let Some(sample) = self.read_output()? {
                            out.push(sample);
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }
}
impl Drop for HardwareEncoder {
    fn drop(&mut self) {
        unsafe {
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            if let Ok(shutdown) = self.transform.cast::<IMFShutdown>() {
                let _ = shutdown.Shutdown();
            }
        }
    }
}

/// Hardware component test with explicitly synthetic NV12; not desktop latency.
pub fn encode_test(seconds: u64) -> Result<Value> {
    anyhow::ensure!(
        (1..=60).contains(&seconds),
        "encoder diagnostic requires --auto-exit-secs 1..60"
    );
    let mut failures = Vec::new();
    let mut results = Vec::new();
    for hevc in [true, false] {
        let result = (|| -> Result<Value> {
            let mut encoder = HardwareEncoder::new(1280, 720, hevc)?;
            encoder.set_bitrate(8_000_000)?;
            encoder.force_keyframe()?;
            let deadline =
                std::time::Instant::now() + std::time::Duration::from_secs(seconds.min(5));
            let mut pending = std::collections::BTreeMap::new();
            let mut latency = Vec::new();
            let mut bytes = 0;
            let mut submitted = 0;
            let mut raw = vec![128u8; 1280 * 720 * 3 / 2];
            while std::time::Instant::now() < deadline && submitted < 120 {
                let pts = submitted * 10_000_000 / 60;
                pending.insert(pts, std::time::Instant::now());
                for (i, y) in raw[..1280 * 720].iter_mut().enumerate() {
                    *y = ((i / 1280 + i % 1280 + submitted as usize * 7) % 220 + 16) as u8;
                }
                for sample in encoder.encode_nv12(&raw, pts)? {
                    bytes += sample.bytes.len();
                    if let Some(start) = pending.remove(&sample.pts_100ns) {
                        latency.push(start.elapsed().as_micros() as u64);
                    }
                }
                submitted += 1;
                std::thread::sleep(std::time::Duration::from_millis(16));
            }
            let drain_until = std::time::Instant::now() + std::time::Duration::from_millis(250);
            while std::time::Instant::now() < drain_until && !pending.is_empty() {
                let mut out = Vec::new();
                encoder.poll(&mut out)?;
                for sample in out {
                    bytes += sample.bytes.len();
                    if let Some(start) = pending.remove(&sample.pts_100ns) {
                        latency.push(start.elapsed().as_micros() as u64);
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            anyhow::ensure!(
                !latency.is_empty() && bytes > 0,
                "hardware produced no samples"
            );
            latency.sort_unstable();
            Ok(
                json!({"codec":encoder.codec,"encoder":encoder.name,"submitted":submitted,"encoded":latency.len(),"bytes":bytes,"input_to_poll_us_p50":latency[latency.len()/2],"input_to_poll_us_p95":latency[(latency.len()-1)*95/100],"source":"synthetic_nv12","cpu_upload":true,"desktop_pipeline_integrated":false}),
            )
        })();
        match result {
            Ok(v) => results.push(v),
            Err(e) => {
                failures.push(json!({"codec":if hevc{"hevc"}else{"h264"},"error":format!("{e:#}")}))
            }
        }
    }
    Ok(json!({"results":results,"failures":failures}))
}
