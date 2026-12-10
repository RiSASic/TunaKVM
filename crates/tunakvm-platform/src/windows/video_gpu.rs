//! GPU video processing and Media Foundation DXVA decoding.
use super::media_foundation::Foundation;
use anyhow::{ensure, Context, Result};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::{Direct3D11::*, Dxgi::Common::*},
        Media::MediaFoundation::*,
        System::Com::*,
    },
};
pub struct Converter {
    device: ID3D11VideoDevice,
    context: ID3D11VideoContext,
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    w: u32,
    h: u32,
    out_w: u32,
    out_h: u32,
}
impl Converter {
    pub fn new(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        w: u32,
        h: u32,
    ) -> Result<Self> {
        Self::scaled(device, context, w, h, w, h)
    }
    pub fn scaled(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        w: u32,
        h: u32,
        out_w: u32,
        out_h: u32,
    ) -> Result<Self> {
        unsafe {
            let device: ID3D11VideoDevice = device.cast()?;
            let context: ID3D11VideoContext = context.cast()?;
            let enumerator =
                device.CreateVideoProcessorEnumerator(&D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                    InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                    InputFrameRate: DXGI_RATIONAL {
                        Numerator: 60,
                        Denominator: 1,
                    },
                    InputWidth: w,
                    InputHeight: h,
                    OutputFrameRate: DXGI_RATIONAL {
                        Numerator: 60,
                        Denominator: 1,
                    },
                    OutputWidth: out_w,
                    OutputHeight: out_h,
                    Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
                })?;
            let processor = device.CreateVideoProcessor(&enumerator, 0)?;
            Ok(Self {
                device,
                context,
                enumerator,
                processor,
                w,
                h,
                out_w,
                out_h,
            })
        }
    }
    pub fn blit(
        &self,
        input: &ID3D11Texture2D,
        index: u32,
        output: &ID3D11Texture2D,
    ) -> Result<()> {
        unsafe {
            let mut view = None;
            self.device.CreateVideoProcessorInputView(
                input,
                &self.enumerator,
                &D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                    FourCC: 0,
                    ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_VPIV {
                            MipSlice: 0,
                            ArraySlice: index,
                        },
                    },
                },
                Some(&mut view),
            )?;
            let mut target = None;
            self.device.CreateVideoProcessorOutputView(
                output,
                &self.enumerator,
                &D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                    ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
                    },
                },
                Some(&mut target),
            )?;
            let rect = RECT {
                left: 0,
                top: 0,
                right: self.w as i32,
                bottom: self.h as i32,
            };
            let scale = (self.out_w as f64 / self.w as f64).min(self.out_h as f64 / self.h as f64);
            let dw = (self.w as f64 * scale).round() as i32;
            let dh = (self.h as f64 * scale).round() as i32;
            let left = (self.out_w as i32 - dw) / 2;
            let top = (self.out_h as i32 - dh) / 2;
            let destination = RECT {
                left,
                top,
                right: left + dw,
                bottom: top + dh,
            };
            let output = RECT {
                left: 0,
                top: 0,
                right: self.out_w as i32,
                bottom: self.out_h as i32,
            };
            self.context.VideoProcessorSetOutputBackgroundColor(
                &self.processor,
                false,
                &D3D11_VIDEO_COLOR {
                    Anonymous: D3D11_VIDEO_COLOR_0 {
                        RGBA: D3D11_VIDEO_COLOR_RGBA {
                            R: 0.,
                            G: 0.,
                            B: 0.,
                            A: 1.,
                        },
                    },
                },
            );
            self.context.VideoProcessorSetStreamFrameFormat(
                &self.processor,
                0,
                D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            );
            self.context
                .VideoProcessorSetStreamSourceRect(&self.processor, 0, true, Some(&rect));
            self.context.VideoProcessorSetStreamDestRect(
                &self.processor,
                0,
                true,
                Some(&destination),
            );
            self.context
                .VideoProcessorSetOutputTargetRect(&self.processor, true, Some(&output));
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: BOOL(1),
                pInputSurface: std::mem::ManuallyDrop::new(view),
                ..Default::default()
            };
            let result = self.context.VideoProcessorBlt(
                &self.processor,
                target.as_ref().context("video target missing")?,
                0,
                std::slice::from_ref(&stream),
            );
            drop(std::mem::ManuallyDrop::take(&mut stream.pInputSurface));
            result?;
            Ok(())
        }
    }
}
pub struct Decoder {
    transform: IMFTransform,
    _manager: IMFDXGIDeviceManager,
    _foundation: Foundation,
    w: u32,
    h: u32,
    pub hardware: bool,
}
impl Decoder {
    pub fn new(device: &ID3D11Device, w: u32, h: u32, hevc: bool) -> Result<Self> {
        let foundation = Foundation::start()?;
        unsafe {
            let kind = MFT_REGISTER_TYPE_INFO {
                guidMajorType: MFMediaType_Video,
                guidSubtype: if hevc {
                    MFVideoFormat_HEVC
                } else {
                    MFVideoFormat_H264
                },
            };
            let mut pointer = std::ptr::null_mut();
            let mut count = 0;
            MFTEnumEx(
                MFT_CATEGORY_VIDEO_DECODER,
                MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
                Some(&kind),
                None,
                &mut pointer,
                &mut count,
            )?;
            let mut activations = Vec::new();
            if !pointer.is_null() {
                for i in 0..count as usize {
                    if let Some(a) = (*pointer.add(i)).take() {
                        activations.push(a);
                    }
                }
                CoTaskMemFree(Some(pointer.cast()));
            }
            let mut errors = Vec::new();
            for activation in activations {
                let result = (|| -> Result<(IMFTransform, IMFDXGIDeviceManager)> {
                    let transform: IMFTransform = activation.ActivateObject()?;
                    ensure!(
                        transform
                            .GetAttributes()?
                            .GetUINT32(&MF_SA_D3D11_AWARE)
                            .unwrap_or(0)
                            != 0,
                        "decoder is not D3D11 aware"
                    );
                    let mut token = 0;
                    let mut manager = None;
                    MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
                    let manager = manager.context("decoder device manager missing")?;
                    manager.ResetDevice(device, token)?;
                    transform
                        .ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)?;
                    let _ = transform.GetAttributes()?.SetUINT32(&MF_LOW_LATENCY, 1);
                    if let Ok(api) = transform.cast::<ICodecAPI>() {
                        let _ = api.SetValue(
                            &CODECAPI_AVDecVideoAcceleration_H264,
                            &windows::Win32::System::Variant::VARIANT::from(true),
                        );
                    }
                    let input = MFCreateMediaType()?;
                    input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                    input.SetGUID(&MF_MT_SUBTYPE, &kind.guidSubtype)?;
                    input.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64)?;
                    transform.SetInputType(0, &input, 0)?;
                    Self::output_type(&transform, w, h)?;
                    transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
                    transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
                    Ok((transform, manager))
                })();
                match result {
                    Ok((transform, manager)) => {
                        return Ok(Self {
                            transform,
                            _manager: manager,
                            _foundation: foundation,
                            w,
                            h,
                            hardware: false,
                        })
                    }
                    Err(e) => {
                        let _ = activation.ShutdownObject();
                        errors.push(format!("{e:#}"));
                    }
                }
            }
            anyhow::bail!("no DXVA decoder: {}", errors.join("; "))
        }
    }
    unsafe fn output_type(transform: &IMFTransform, _w: u32, _h: u32) -> Result<()> {
        for i in 0..64 {
            let Ok(kind) = transform.GetOutputAvailableType(0, i) else {
                break;
            };
            if kind.GetGUID(&MF_MT_SUBTYPE)? == MFVideoFormat_NV12 {
                // The decoder chooses coded/aligned dimensions and aperture.
                // Overwriting the advertised size rejects padded 1080p output.
                transform
                    .SetOutputType(0, &kind, 0)
                    .context("decoder negotiate NV12 output")?;
                return Ok(());
            }
        }
        anyhow::bail!("decoder has no NV12 output")
    }
    pub fn decode(&mut self, bytes: &[u8], pts: i64) -> Result<Vec<(ID3D11Texture2D, u32, i64)>> {
        unsafe {
            let buffer = MFCreateMemoryBuffer(bytes.len() as u32)?;
            let mut data = std::ptr::null_mut();
            buffer.Lock(&mut data, None, None)?;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(bytes.len() as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(pts)?;
            sample.SetSampleDuration(10_000_000 / 60)?;
            self.transform
                .ProcessInput(0, &sample, 0)
                .context("decoder ProcessInput")?;
            let mut frames = Vec::new();
            for _ in 0..8 {
                let mut output = MFT_OUTPUT_DATA_BUFFER::default();
                let mut status = 0;
                let result =
                    self.transform
                        .ProcessOutput(0, std::slice::from_mut(&mut output), &mut status);
                let sample = std::mem::ManuallyDrop::take(&mut output.pSample);
                drop(std::mem::ManuallyDrop::take(&mut output.pEvents));
                match result {
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => break,
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                        Self::output_type(&self.transform, self.w, self.h)?;
                        continue;
                    }
                    r => r.context("decoder ProcessOutput")?,
                };
                if let Some(sample) = sample {
                    let buffer = sample.GetBufferByIndex(0)?.cast::<IMFDXGIBuffer>()?;
                    let mut raw = std::ptr::null_mut();
                    buffer.GetResource(&ID3D11Texture2D::IID, &mut raw)?;
                    let texture = ID3D11Texture2D::from_raw(raw);
                    let mut desc = D3D11_TEXTURE2D_DESC::default();
                    texture.GetDesc(&mut desc);
                    self.hardware = (desc.BindFlags & D3D11_BIND_DECODER.0 as u32) != 0;
                    frames.push((
                        texture,
                        buffer.GetSubresourceIndex()?,
                        sample.GetSampleTime()?,
                    ));
                }
            }
            Ok(frames)
        }
    }
}
impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe {
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
        }
    }
}
