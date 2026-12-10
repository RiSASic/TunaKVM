//! Runtime loading keeps the optional signed/deployed libopus library explicit.
use crate::services::AudioCodec;
use anyhow::{bail, Context, Result};
use std::ffi::c_void;
use windows::{
    core::*,
    Win32::{Foundation::*, System::LibraryLoader::*},
};
type CreateEncoder = unsafe extern "C" fn(i32, i32, i32, *mut i32) -> *mut c_void;
type CreateDecoder = unsafe extern "C" fn(i32, i32, *mut i32) -> *mut c_void;
type Destroy = unsafe extern "C" fn(*mut c_void);
type Encode = unsafe extern "C" fn(*mut c_void, *const f32, i32, *mut u8, i32) -> i32;
type Decode = unsafe extern "C" fn(*mut c_void, *const u8, i32, *mut f32, i32, i32) -> i32;
pub struct Opus {
    library: HMODULE,
    encoder: *mut c_void,
    decoder: *mut c_void,
    destroy_encoder: Destroy,
    destroy_decoder: Destroy,
    encode: Encode,
    decode: Decode,
}
// Instances are moved between threads only under a Mutex; no concurrent codec calls.
unsafe impl Send for Opus {}
unsafe fn symbol<T: Copy>(library: HMODULE, name: &[u8]) -> Result<T> {
    let p = GetProcAddress(library, PCSTR(name.as_ptr())).context("libopus export missing")?;
    Ok(std::mem::transmute_copy(&p))
}
impl Opus {
    pub fn open() -> Result<Box<dyn AudioCodec>> {
        unsafe {
            let path = std::env::current_exe()?
                .parent()
                .context("executable directory")?
                .join("opus.dll");
            let library = LoadLibraryExW(
                &HSTRING::from(path.as_os_str()),
                None,
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
            .context("place a compatible x64 opus.dll beside tunakvm-daemon.exe")?;
            let result = (|| -> Result<Self> {
                let create: CreateEncoder = symbol(library, b"opus_encoder_create\0")?;
                let create_decoder: CreateDecoder = symbol(library, b"opus_decoder_create\0")?;
                let destroy_encoder: Destroy = symbol(library, b"opus_encoder_destroy\0")?;
                let destroy_decoder: Destroy = symbol(library, b"opus_decoder_destroy\0")?;
                let encode: Encode = symbol(library, b"opus_encode_float\0")?;
                let decode: Decode = symbol(library, b"opus_decode_float\0")?;
                let mut error = 0;
                let encoder = create(48000, 2, 2049, &mut error);
                if error != 0 || encoder.is_null() {
                    bail!("opus_encoder_create: {error}")
                };
                let decoder = create_decoder(48000, 2, &mut error);
                if error != 0 || decoder.is_null() {
                    destroy_encoder(encoder);
                    bail!("opus_decoder_create: {error}")
                };
                Ok(Self {
                    library,
                    encoder,
                    decoder,
                    destroy_encoder,
                    destroy_decoder,
                    encode,
                    decode,
                })
            })();
            match result {
                Ok(c) => Ok(Box::new(c)),
                Err(e) => {
                    let _ = FreeLibrary(library);
                    Err(e)
                }
            }
        }
    }
}
impl AudioCodec for Opus {
    fn encode(&mut self, samples: &[f32]) -> Result<Vec<u8>> {
        if ![240, 480, 960, 1920].contains(&samples.len()) {
            bail!("Opus requires 2.5/5/10/20ms stereo frames")
        };
        let mut bytes = vec![0; 1000];
        let n = unsafe {
            (self.encode)(
                self.encoder,
                samples.as_ptr(),
                (samples.len() / 2) as i32,
                bytes.as_mut_ptr(),
                1000,
            )
        };
        if n < 0 {
            bail!("opus_encode_float: {n}")
        };
        bytes.truncate(n as usize);
        Ok(bytes)
    }
    fn decode(&mut self, bytes: &[u8]) -> Result<Vec<f32>> {
        if bytes.len() > 1000 {
            bail!("oversized Opus packet")
        };
        let mut out = vec![0.; 5760 * 2];
        let n = unsafe {
            (self.decode)(
                self.decoder,
                if bytes.is_empty() {
                    std::ptr::null()
                } else {
                    bytes.as_ptr()
                },
                bytes.len() as i32,
                out.as_mut_ptr(),
                5760,
                0,
            )
        };
        if n < 0 {
            bail!("opus_decode_float: {n}")
        };
        out.truncate(n as usize * 2);
        Ok(out)
    }
}
impl Drop for Opus {
    fn drop(&mut self) {
        unsafe {
            (self.destroy_encoder)(self.encoder);
            (self.destroy_decoder)(self.decoder);
            let _ = FreeLibrary(self.library);
        }
    }
}
