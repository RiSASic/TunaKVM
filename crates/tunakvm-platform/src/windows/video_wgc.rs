//! Native monitor capture on an encoder-compatible GPU, without CPU pixel mapping.
use anyhow::{ensure, Context, Result};
use windows::{
    core::*,
    Foundation::TimeSpan,
    Graphics::{
        Capture::*,
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Foundation::RECT,
        Graphics::{Direct3D11::*, Dxgi::IDXGIDevice, Gdi::*},
        System::WinRT::{Direct3D11::*, Graphics::Capture::IGraphicsCaptureItemInterop, *},
    },
};
struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            RoUninitialize();
        }
    }
}
pub struct Frame {
    inner: Direct3D11CaptureFrame,
    pub texture: ID3D11Texture2D,
}
impl Frame {
    pub fn age(&self) -> Result<std::time::Duration> {
        unsafe {
            let (mut now, mut hz) = (0i64, 0i64);
            windows::Win32::System::Performance::QueryPerformanceCounter(&mut now)?;
            windows::Win32::System::Performance::QueryPerformanceFrequency(&mut hz)?;
            ensure!(hz > 0, "QPC frequency unavailable");
            let captured = self.inner.SystemRelativeTime()?.Duration;
            ensure!(captured > 0, "compositor timestamp missing");
            let ticks =
                (i128::from(now) * 10_000_000 / i128::from(hz) - i128::from(captured)).max(0);
            Ok(std::time::Duration::from_nanos(
                (ticks * 100).min(u64::MAX as i128) as u64,
            ))
        }
    }
}
impl Drop for Frame {
    fn drop(&mut self) {
        let _ = self.inner.Close();
    }
}
pub struct Capture {
    session: GraphicsCaptureSession,
    pool: Direct3D11CaptureFramePool,
    size: SizeInt32,
    _apartment: Apartment,
}
impl Capture {
    pub unsafe fn new(
        device: &ID3D11Device,
        name: &[u16],
        width: u32,
        height: u32,
        hz: u32,
    ) -> Result<Self> {
        RoInitialize(RO_INIT_MULTITHREADED)?;
        let apartment = Apartment;
        ensure!(
            GraphicsCaptureSession::IsSupported()?,
            "Windows graphics capture unavailable"
        );
        let name = String::from_utf16_lossy(
            &name[..name.iter().position(|&c| c == 0).unwrap_or(name.len())],
        );
        let rect = super::input::topology()?
            .into_iter()
            .find(|m| m.name == name)
            .context("capture monitor inactive")?
            .rect;
        let monitor = MonitorFromRect(
            &RECT {
                left: rect[0],
                top: rect[1],
                right: rect[2],
                bottom: rect[3],
            },
            MONITOR_DEFAULTTONULL,
        );
        ensure!(!monitor.is_invalid(), "capture monitor unavailable");
        let interop: IGraphicsCaptureItemInterop =
            windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        let item: GraphicsCaptureItem = interop.CreateForMonitor(monitor)?;
        let size = item.Size()?;
        ensure!(
            size.Width == width as i32 && size.Height == height as i32,
            "graphics capture size differs from negotiated display"
        );
        let dxgi: IDXGIDevice = device.cast()?;
        let runtime: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?.cast()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &runtime,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            size,
        )?;
        let session = pool.CreateCaptureSession(&item)?;
        let _ = session.SetIsCursorCaptureEnabled(true);
        let _ = session.SetMinUpdateInterval(TimeSpan {
            Duration: 10_000_000 / i64::from(hz),
        });
        // Retain the system capture indicator; do not request border-removal permission.
        Ok(Self {
            session,
            pool,
            size,
            _apartment: apartment,
        })
    }
    pub fn start(&self) -> Result<()> {
        self.session.StartCapture()?;
        Ok(())
    }
    pub fn next(&self) -> Result<Option<Frame>> {
        let mut latest = None;
        // A pool has two slots. Drain only that bounded number to avoid starving the encoder.
        for _ in 0..2 {
            let frame = match self.pool.TryGetNextFrame() {
                Ok(frame) => frame,
                // A null WinRT interface is projected as Error::empty() (S_OK).
                Err(e) if e.code().is_ok() || e.code() == windows::Win32::Foundation::E_POINTER => {
                    break
                }
                Err(e) => return Err(e.into()),
            };
            let size = frame.ContentSize()?;
            if size.Width != self.size.Width || size.Height != self.size.Height {
                let _ = frame.Close();
                anyhow::bail!("captured monitor resized; renegotiation required");
            }
            let texture = (|| -> Result<ID3D11Texture2D> {
                unsafe {
                    Ok(frame
                        .Surface()?
                        .cast::<IDirect3DDxgiInterfaceAccess>()?
                        .GetInterface()?)
                }
            })();
            let texture = match texture {
                Ok(t) => t,
                Err(e) => {
                    let _ = frame.Close();
                    return Err(e);
                }
            };
            latest = Some(Frame {
                inner: frame,
                texture,
            });
        }
        Ok(latest)
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}
