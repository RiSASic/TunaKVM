#![allow(non_snake_case)]
//! STA-owned OLE clipboard and seekable, bounded-memory virtual file streams.
use crate::services::*;
use anyhow::{bail, Context, Result};
use std::{
    ffi::c_void,
    mem::ManuallyDrop,
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        System::{Com::*, DataExchange::*, LibraryLoader::*, Memory::*, Ole::*},
        UI::{
            Shell::{DragQueryFileW, HDROP},
            WindowsAndMessaging::*,
        },
    },
};
fn err(code: HRESULT) -> Error {
    Error::from_hresult(code)
}
fn format(name: &str) -> u16 {
    unsafe { RegisterClipboardFormatW(&HSTRING::from(name)) as u16 }
}
fn known(name: &str) -> u16 {
    match name {
        "CF_UNICODETEXT" => 13,
        "CF_DIB" => 8,
        "CF_DIBV5" | "TunaKVM.DibPng" => 17,
        _ => format(name),
    }
}
const READONLY: HRESULT = HRESULT(0x80030005u32 as i32);
#[implement(IStream)]
struct VirtualStream {
    reader: Arc<dyn ReadAt>,
    id: u32,
    size: u64,
    position: Mutex<u64>,
}
impl ISequentialStream_Impl for VirtualStream_Impl {
    fn Read(&self, pv: *mut c_void, cb: u32, read: *mut u32) -> HRESULT {
        unsafe {
            if !read.is_null() {
                *read = 0
            };
            if pv.is_null() && cb != 0 {
                return E_POINTER;
            };
        }
        let mut pos = self.position.lock().unwrap();
        let mut done = 0;
        while done < cb && *pos < self.size {
            let n = (cb - done)
                .min(65536)
                .min((self.size - *pos).min(u32::MAX as u64) as u32);
            match self.reader.read_at(self.id, *pos, n) {
                Ok(bytes) => {
                    if bytes.is_empty() || bytes.len() > n as usize {
                        return E_FAIL;
                    };
                    unsafe {
                        std::ptr::copy_nonoverlapping(
                            bytes.as_ptr(),
                            (pv as *mut u8).add(done as usize),
                            bytes.len(),
                        )
                    };
                    *pos += bytes.len() as u64;
                    done += bytes.len() as u32;
                }
                Err(e) => {
                    tracing::warn!(event="virtual_stream_read",id=self.id,offset=*pos,error=%e);
                    unsafe {
                        if !read.is_null() {
                            *read = done
                        }
                    };
                    return E_FAIL;
                }
            }
        }
        unsafe {
            if !read.is_null() {
                *read = done
            }
        };
        if done == cb {
            S_OK
        } else {
            S_FALSE
        }
    }
    fn Write(&self, _: *const c_void, _: u32, w: *mut u32) -> HRESULT {
        unsafe {
            if !w.is_null() {
                *w = 0
            }
        };
        READONLY
    }
}
impl IStream_Impl for VirtualStream_Impl {
    fn Seek(&self, delta: i64, origin: STREAM_SEEK, new: *mut u64) -> windows::core::Result<()> {
        let mut p = self.position.lock().unwrap();
        let base = match origin {
            STREAM_SEEK_SET => 0,
            STREAM_SEEK_CUR => *p,
            STREAM_SEEK_END => self.size,
            _ => return Err(err(E_INVALIDARG)),
        };
        let n = base as i128 + delta as i128;
        if n < 0 || n > u64::MAX as i128 {
            return Err(err(E_INVALIDARG));
        };
        *p = n as u64;
        unsafe {
            if !new.is_null() {
                *new = *p
            }
        };
        Ok(())
    }
    fn SetSize(&self, _: u64) -> windows::core::Result<()> {
        Err(err(READONLY))
    }
    fn CopyTo(
        &self,
        target: Ref<IStream>,
        count: u64,
        read: *mut u64,
        written: *mut u64,
    ) -> windows::core::Result<()> {
        let target = target.as_ref().ok_or_else(|| err(E_POINTER))?;
        let mut total = 0;
        let mut output = 0;
        let mut buffer = vec![0u8; 65536];
        while total < count {
            let mut n = 0;
            let hr = ISequentialStream_Impl::Read(
                self,
                buffer.as_mut_ptr().cast(),
                ((count - total).min(65536)) as u32,
                &mut n,
            );
            hr.ok()?;
            if n == 0 {
                break;
            };
            let mut w = 0;
            unsafe { target.Write(buffer.as_ptr().cast(), n, Some(&mut w)).ok()? };
            total += n as u64;
            output += w as u64;
            if w != n {
                return Err(err(HRESULT(0x8003001du32 as i32)));
            };
        }
        unsafe {
            if !read.is_null() {
                *read = total
            };
            if !written.is_null() {
                *written = output
            }
        };
        Ok(())
    }
    fn Commit(&self, _: &STGC) -> windows::core::Result<()> {
        Ok(())
    }
    fn Revert(&self) -> windows::core::Result<()> {
        Err(err(READONLY))
    }
    fn LockRegion(&self, _: u64, _: u64, _: &LOCKTYPE) -> windows::core::Result<()> {
        Err(err(HRESULT(0x80030001u32 as i32)))
    }
    fn UnlockRegion(&self, _: u64, _: u64, _: u32) -> windows::core::Result<()> {
        Err(err(HRESULT(0x80030001u32 as i32)))
    }
    fn Stat(&self, out: *mut STATSTG, _: &STATFLAG) -> windows::core::Result<()> {
        if out.is_null() {
            return Err(err(E_POINTER));
        };
        unsafe {
            *out = STATSTG {
                r#type: STGTY_STREAM.0 as u32,
                cbSize: self.size,
                grfMode: STGM_READ,
                ..Default::default()
            }
        };
        Ok(())
    }
    fn Clone(&self) -> windows::core::Result<IStream> {
        Ok(VirtualStream {
            reader: self.reader.clone(),
            id: self.id,
            size: self.size,
            position: Mutex::new(*self.position.lock().unwrap()),
        }
        .into())
    }
}
#[implement(IEnumFORMATETC)]
struct Formats {
    values: Vec<(u16, u32, i32)>,
    pos: Mutex<usize>,
}
fn fmt(v: (u16, u32, i32)) -> FORMATETC {
    FORMATETC {
        cfFormat: v.0,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: v.2,
        tymed: v.1,
        ..Default::default()
    }
}
impl IEnumFORMATETC_Impl for Formats_Impl {
    fn Next(&self, n: u32, out: *mut FORMATETC, fetched: *mut u32) -> HRESULT {
        if out.is_null() || (n != 1 && fetched.is_null()) {
            return E_POINTER;
        };
        let mut pos = self.pos.lock().unwrap();
        let mut done = 0;
        while done < n && *pos < self.values.len() {
            unsafe { out.add(done as usize).write(fmt(self.values[*pos])) };
            *pos += 1;
            done += 1;
        }
        unsafe {
            if !fetched.is_null() {
                *fetched = done
            }
        };
        if done == n {
            S_OK
        } else {
            S_FALSE
        }
    }
    fn Skip(&self, n: u32) -> windows::core::Result<()> {
        let mut p = self.pos.lock().unwrap();
        *p = (*p + n as usize).min(self.values.len());
        Ok(())
    }
    fn Reset(&self) -> windows::core::Result<()> {
        *self.pos.lock().unwrap() = 0;
        Ok(())
    }
    fn Clone(&self) -> windows::core::Result<IEnumFORMATETC> {
        Ok(Formats {
            values: self.values.clone(),
            pos: Mutex::new(*self.pos.lock().unwrap()),
        }
        .into())
    }
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Descriptor {
    flags: u32,
    clsid: [u8; 16],
    size: [i32; 2],
    point: [i32; 2],
    attributes: u32,
    created: FILETIME,
    accessed: FILETIME,
    written: FILETIME,
    size_high: u32,
    size_low: u32,
    name: [u16; 260],
}
unsafe fn global(bytes: &[u8]) -> windows::core::Result<STGMEDIUM> {
    let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1))?;
    let p = GlobalLock(h);
    if p.is_null() {
        let _ = GlobalFree(Some(h));
        return Err(Error::from_thread());
    };
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), p.cast(), bytes.len());
    let _ = GlobalUnlock(h);
    Ok(STGMEDIUM {
        tymed: TYMED_HGLOBAL.0 as u32,
        u: STGMEDIUM_0 { hGlobal: h },
        ..Default::default()
    })
}
#[implement(IDataObject)]
struct VirtualData {
    offer: ClipboardOffer,
    reader: Arc<dyn ReadAt>,
    cache: bool,
    prepared: std::collections::HashMap<u32, Vec<u8>>,
    drop_bytes: Option<Vec<u8>>,
}
impl VirtualData {
    fn values(&self) -> Vec<(u16, u32, i32)> {
        let mut v = vec![(format("TunaKVM.Origin"), TYMED_HGLOBAL.0 as u32, -1)];
        for name in [
            "ExcludeClipboardContentFromMonitorProcessing",
            "CanIncludeInClipboardHistory",
            "CanUploadToCloudClipboard",
        ] {
            v.push((format(name), TYMED_HGLOBAL.0 as u32, -1));
        }
        if !self.offer.files.is_empty() {
            v.push((format("FileGroupDescriptorW"), TYMED_HGLOBAL.0 as u32, -1));
            for (i, f) in self.offer.files.iter().enumerate() {
                if !f.directory {
                    v.push((format("FileContents"), TYMED_ISTREAM.0 as u32, i as i32));
                }
            }
            if self.cache {
                v.push((15, TYMED_HGLOBAL.0 as u32, -1));
            }
        }
        for f in &self.offer.formats {
            v.push((known(&f.name), TYMED_HGLOBAL.0 as u32, -1))
        }
        v
    }
    fn all(&self, id: u32, size: u64) -> Result<Vec<u8>> {
        if size > 32 * 1024 * 1024 {
            bail!("clipboard format exceeds 32 MiB")
        };
        let mut b = Vec::with_capacity(size as usize);
        while (b.len() as u64) < size {
            let c = self.reader.read_at(
                id,
                b.len() as u64,
                (size - b.len() as u64).min(65536) as u32,
            )?;
            if c.is_empty() {
                bail!("truncated clipboard format")
            };
            b.extend(c)
        }
        Ok(b)
    }
    fn cache_drop(&self) -> Result<Vec<u8>> {
        let base = cache_dir().join(
            blake3::hash(self.offer.generation.as_bytes())
                .to_hex()
                .to_string(),
        );
        std::fs::create_dir_all(&base)?;
        for f in &self.offer.files {
            let p = base.join(f.path.replace('/', "\\"));
            if f.directory {
                std::fs::create_dir_all(&p)?;
                continue;
            };
            if let Some(p) = p.parent() {
                std::fs::create_dir_all(p)?
            };
            use std::io::Write;
            let mut out = std::fs::File::create(&p)?;
            let mut pos = 0;
            while pos < f.size {
                let bytes = self
                    .reader
                    .read_at(f.id, pos, (f.size - pos).min(65536) as u32)?;
                if bytes.is_empty() {
                    bail!("truncated cache file")
                };
                out.write_all(&bytes)?;
                pos += bytes.len() as u64;
            }
            out.sync_all()?;
        }
        let mut names: Vec<u16> = Vec::new();
        for f in &self.offer.files {
            if !f.path.contains('/') {
                names.extend(
                    base.join(&f.path)
                        .as_os_str()
                        .to_string_lossy()
                        .encode_utf16(),
                );
                names.push(0)
            }
        }
        names.push(0);
        // DROPFILES: pFiles, POINT, fNC, fWide.
        let mut bytes = Vec::new();
        for x in [20u32, 0, 0, 0, 1] {
            bytes.extend(x.to_le_bytes())
        }
        for x in names {
            bytes.extend(x.to_le_bytes())
        }
        Ok(bytes)
    }
}
impl IDataObject_Impl for VirtualData_Impl {
    fn GetData(&self, p: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
        if p.is_null() {
            return Err(err(E_POINTER));
        };
        let f = unsafe { &*p };
        self.QueryGetData(p).ok()?;
        if [
            "ExcludeClipboardContentFromMonitorProcessing",
            "CanIncludeInClipboardHistory",
            "CanUploadToCloudClipboard",
        ]
        .iter()
        .any(|name| f.cfFormat == format(name))
        {
            return unsafe { global(&0u32.to_le_bytes()) };
        }
        if f.cfFormat == format("TunaKVM.Origin") {
            return unsafe { global(self.offer.generation.as_bytes()) };
        };
        if f.cfFormat == format("FileGroupDescriptorW") {
            let mut bytes = (self.offer.files.len() as u32).to_le_bytes().to_vec();
            for file in &self.offer.files {
                let mut d: Descriptor = unsafe { std::mem::zeroed() };
                d.flags = 4 | 0x20 | 0x40 | 0x4000;
                d.attributes = file.attributes;
                d.size_high = (file.size >> 32) as u32;
                d.size_low = file.size as u32;
                let t = (file.modified + 11644473600) * 10_000_000;
                d.written = FILETIME {
                    dwLowDateTime: t as u32,
                    dwHighDateTime: (t >> 32) as u32,
                };
                let n: Vec<_> = file.path.replace('/', "\\").encode_utf16().collect();
                if n.len() >= 260 {
                    return Err(err(E_INVALIDARG));
                };
                d.name[..n.len()].copy_from_slice(&n);
                bytes.extend(unsafe {
                    std::slice::from_raw_parts(
                        (&d as *const Descriptor).cast::<u8>(),
                        std::mem::size_of::<Descriptor>(),
                    )
                });
            }
            return unsafe { global(&bytes) };
        }
        if f.cfFormat == format("FileContents") {
            let file = self
                .offer
                .files
                .get(f.lindex as usize)
                .ok_or_else(|| err(DV_E_LINDEX))?;
            if file.directory {
                return Err(err(DV_E_LINDEX));
            };
            let stream: IStream = VirtualStream {
                reader: self.reader.clone(),
                id: file.id,
                size: file.size,
                position: Mutex::new(0),
            }
            .into();
            return Ok(STGMEDIUM {
                tymed: TYMED_ISTREAM.0 as u32,
                u: STGMEDIUM_0 {
                    pstm: ManuallyDrop::new(Some(stream)),
                },
                ..Default::default()
            });
        }
        if f.cfFormat == 15 && self.cache {
            return unsafe {
                global(
                    self.drop_bytes
                        .as_deref()
                        .ok_or_else(|| err(DV_E_FORMATETC))?,
                )
            };
        };
        let entry = self
            .offer
            .formats
            .iter()
            .find(|x| known(&x.name) == f.cfFormat)
            .ok_or_else(|| err(DV_E_FORMATETC))?;
        let bytes = self
            .prepared
            .get(&entry.id)
            .ok_or_else(|| err(DV_E_FORMATETC))?;
        unsafe { global(bytes) }
    }
    fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> windows::core::Result<()> {
        Err(err(DV_E_TYMED))
    }
    fn QueryGetData(&self, p: *const FORMATETC) -> HRESULT {
        if p.is_null() {
            return E_POINTER;
        };
        let p = unsafe { &*p };
        if p.dwAspect != DVASPECT_CONTENT.0 {
            return DV_E_DVASPECT;
        };
        if self
            .values()
            .iter()
            .any(|v| v.0 == p.cfFormat && v.1 & p.tymed != 0 && (v.2 == -1 || v.2 == p.lindex))
        {
            S_OK
        } else {
            DV_E_FORMATETC
        }
    }
    fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, out: *mut FORMATETC) -> HRESULT {
        unsafe {
            if !out.is_null() {
                (*out).ptd = std::ptr::null_mut()
            }
        };
        DATA_S_SAMEFORMATETC
    }
    fn SetData(
        &self,
        _: *const FORMATETC,
        _: *const STGMEDIUM,
        _: BOOL,
    ) -> windows::core::Result<()> {
        Err(err(READONLY))
    }
    fn EnumFormatEtc(&self, d: u32) -> windows::core::Result<IEnumFORMATETC> {
        if d != DATADIR_GET.0 as u32 {
            return Err(err(E_NOTIMPL));
        };
        Ok(Formats {
            values: self.values(),
            pos: Mutex::new(0),
        }
        .into())
    }
    fn DAdvise(
        &self,
        _: *const FORMATETC,
        _: u32,
        _: Ref<IAdviseSink>,
    ) -> windows::core::Result<u32> {
        Err(err(OLE_E_ADVISENOTSUPPORTED))
    }
    fn DUnadvise(&self, _: u32) -> windows::core::Result<()> {
        Err(err(OLE_E_ADVISENOTSUPPORTED))
    }
    fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
        Err(err(OLE_E_ADVISENOTSUPPORTED))
    }
}
pub fn cache_dir() -> PathBuf {
    std::env::temp_dir().join("TunaKVM").join("ClipboardCache")
}
pub fn clear_cache() -> Result<()> {
    let p = cache_dir();
    if p.exists() {
        std::fs::remove_dir_all(p)?
    };
    Ok(())
}
unsafe fn snapshot((expected, origin): (u32, Option<String>)) -> Result<ClipboardSnapshot> {
    OpenClipboard(None).context("OpenClipboard")?;
    struct Close;
    impl Drop for Close {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }
    let _close = Close;
    anyhow::ensure!(
        GetClipboardSequenceNumber() == expected,
        "clipboard changed before snapshot"
    );
    // Delayed OLE rendering can advance the sequence. Never trust format presence alone.
    if let Some(origin) = origin {
        let token = format("TunaKVM.Origin") as u32;
        if IsClipboardFormatAvailable(token).is_ok() {
            if let Ok(h) = GetClipboardData(token) {
                let mem = HGLOBAL(h.0);
                let len = GlobalSize(mem);
                if len >= origin.len() && len < 4096 {
                    let ptr = GlobalLock(mem);
                    if !ptr.is_null() {
                        let matches = std::slice::from_raw_parts(ptr.cast::<u8>(), len)
                            .split(|v| *v == 0)
                            .next()
                            == Some(origin.as_bytes());
                        let _ = GlobalUnlock(mem);
                        if matches {
                            return Ok(ClipboardSnapshot {
                                roots: vec![],
                                formats: vec![],
                            });
                        }
                    }
                }
            }
        }
    }
    let mut roots = vec![];
    let mut formats = vec![];
    let mut transient = false;
    if IsClipboardFormatAvailable(15).is_ok() {
        let h = GetClipboardData(15)?;
        let drop = HDROP(h.0);
        let n = DragQueryFileW(drop, u32::MAX, None);
        for i in 0..n {
            let size = DragQueryFileW(drop, i, None);
            let mut name = vec![0; size as usize + 1];
            if DragQueryFileW(drop, i, Some(&mut name)) != size {
                bail!("DragQueryFileW incomplete")
            };
            roots.push(PathBuf::from(String::from_utf16(&name[..size as usize])?));
        }
    }
    for name in ["CF_UNICODETEXT", "HTML Format", "CF_DIBV5", "CF_DIB", "PNG"] {
        let id = known(name);
        if IsClipboardFormatAvailable(id as u32).is_err() {
            continue;
        };
        let h = match GetClipboardData(id as u32) {
            Ok(h) => h,
            Err(error) => {
                transient = true;
                tracing::warn!(event = "clipboard_format_read", name, code = error.code().0);
                continue;
            }
        };
        let h = HGLOBAL(h.0);
        let n = GlobalSize(h);
        if n == 0 || n > 32 * 1024 * 1024 {
            tracing::warn!(event = "clipboard_size_skipped", name, n);
            continue;
        };
        let p = GlobalLock(h);
        if p.is_null() {
            tracing::warn!(
                event = "clipboard_lock",
                name,
                code = Error::from_thread().code().0
            );
            continue;
        }
        let mut bytes = std::slice::from_raw_parts(p.cast::<u8>(), n).to_vec();
        let _ = GlobalUnlock(h);
        if name == "CF_UNICODETEXT" {
            crate::services::normalize_unicode(&mut bytes);
        }
        formats.push((name.to_owned(), bytes));
    }
    drop(_close);
    anyhow::ensure!(
        !transient || !formats.is_empty() || !roots.is_empty(),
        "clipboard delayed render"
    );
    Ok(ClipboardSnapshot { roots, formats })
}
enum Command {
    Publish(VirtualData, u32, mpsc::Sender<Result<()>>),
    Stop,
}
pub struct NativeClipboard {
    cache: bool,
    tx: mpsc::SyncSender<Command>,
    hwnd: Arc<AtomicUsize>,
    join: Mutex<Option<thread::JoinHandle<()>>>,
}
impl ClipboardService for NativeClipboard {
    fn clear_cache(&self) -> Result<()> {
        clear_cache()
    }
    fn publish(&self, o: ClipboardOffer, r: Arc<dyn ReadAt>) -> Result<()> {
        // The caller is a blocking worker. Never perform network reads in STA GetData.
        let start = unsafe { GetClipboardSequenceNumber() };
        let mut data = VirtualData {
            offer: o,
            reader: r,
            cache: self.cache,
            prepared: Default::default(),
            drop_bytes: None,
        };
        let mut budget = 64 * 1024 * 1024u64;
        for entry in &data.offer.formats {
            budget = budget
                .checked_sub(entry.size)
                .context("clipboard byte budget")?;
            anyhow::ensure!(data.reader.current(), "clipboard superseded");
            let mut bytes = data.all(entry.id, entry.size)?;
            anyhow::ensure!(
                clipboard_format_hash(&bytes) == entry.hash,
                "clipboard format hash mismatch"
            );
            if entry.name == "TunaKVM.DibPng" {
                bytes = crate::bitmap::png_to_dib(&bytes)?;
            }
            if entry.name == "CF_UNICODETEXT" {
                normalize_unicode(&mut bytes);
            }
            anyhow::ensure!(
                data.prepared.insert(entry.id, bytes).is_none(),
                "duplicate format"
            );
        }
        if data.cache && !data.offer.files.is_empty() {
            data.drop_bytes = Some(data.cache_drop()?);
        }
        anyhow::ensure!(data.reader.current(), "clipboard superseded");
        let (done, wait) = mpsc::channel();
        self.tx
            .try_send(Command::Publish(data, start, done))
            .context("clipboard command queue")?;
        unsafe {
            PostMessageW(
                Some(HWND(self.hwnd.load(Ordering::Acquire) as *mut c_void)),
                WM_APP + 10,
                WPARAM(0),
                LPARAM(0),
            )?
        };
        wait.recv_timeout(std::time::Duration::from_secs(3))
            .context("STA publish deadline")?
    }
    fn stop(&self) -> Result<()> {
        let _ = self.tx.send(Command::Stop);
        let hwnd = self.hwnd.load(Ordering::Acquire);
        if hwnd != 0 {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd as *mut c_void)),
                    WM_APP + 10,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
        if let Some(j) = self.join.lock().unwrap().take() {
            j.join()
                .map_err(|_| anyhow::anyhow!("clipboard STA panic"))?
        };
        Ok(())
    }
}
impl Drop for NativeClipboard {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
impl NativeClipboard {
    pub fn start(
        events: tokio::sync::mpsc::Sender<ClipboardSnapshot>,
        cache: bool,
    ) -> Result<Arc<Self>> {
        let (tx, rx) = mpsc::sync_channel(64);
        let hwnd = Arc::new(AtomicUsize::new(0));
        let h = hwnd.clone();
        let (ready, wait) = mpsc::sync_channel(1);
        let join = thread::Builder::new()
            .name("tunakvm-clipboard-sta".into())
            .spawn(move || unsafe {
                let result: Result<()> = (|| {
                    OleInitialize(None).context("OleInitialize")?;
                    struct Ole;
                    impl Drop for Ole {
                        fn drop(&mut self) {
                            unsafe { OleUninitialize() }
                        }
                    }
                    let _ole = Ole;
                    let instance = GetModuleHandleW(None)?;
                    let class = w!("TunaKVM.Clipboard.STA");
                    let wc = WNDCLASSW {
                        hInstance: instance.into(),
                        lpfnWndProc: Some(window_proc),
                        lpszClassName: class,
                        ..Default::default()
                    };
                    if RegisterClassW(&wc) == 0 {
                        return Err(Error::from_thread().into());
                    };
                    let window = CreateWindowExW(
                        WINDOW_EX_STYLE(0),
                        class,
                        w!("TunaKVM Clipboard"),
                        WINDOW_STYLE(0),
                        0,
                        0,
                        0,
                        0,
                        Some(HWND_MESSAGE),
                        None,
                        Some(instance.into()),
                        None,
                    )?;
                    h.store(window.0 as usize, Ordering::Release);
                    AddClipboardFormatListener(window)?;
                    let mut own: Option<IDataObject> = None;
                    let mut sequence = GetClipboardSequenceNumber();
                    let mut ownseq = 0;
                    let mut origin = None;
                    let mut pending: Option<(
                        (IDataObject, Arc<dyn ReadAt>, String),
                        u32,
                        mpsc::Sender<Result<()>>,
                        u32,
                        std::time::Instant,
                    )> = None;
                    let mut retries = 0u32;
                    let mut next_read = std::time::Instant::now();
                    let (jobs, work) = mpsc::sync_channel::<(u32, Option<String>)>(1);
                    let (results, complete) = mpsc::channel();
                    thread::Builder::new()
                        .name("tunakvm-clipboard-read".into())
                        .spawn(move || {
                            while let Ok((seq, origin)) = work.recv() {
                                if results.send((seq, snapshot((seq, origin)))).is_err() {
                                    break;
                                }
                            }
                        })?;
                    let mut reading = false;
                    anyhow::ensure!(
                        SetTimer(Some(window), 1, 25, None) != 0,
                        "clipboard timer failed"
                    );
                    let _ = ready.send(Ok(()));
                    let run: Result<()> = (|| {
                        let mut msg = MSG::default();
                        loop {
                            let result = GetMessageW(&mut msg, None, 0, 0).0;
                            if result == -1 {
                                return Err(Error::from_thread().into());
                            };
                            if result == 0 {
                                break;
                            };
                            if msg.message == WM_APP + 10
                                || msg.message == WM_CLIPBOARDUPDATE
                                || (msg.message == WM_TIMER && msg.wParam.0 == 1)
                            {
                                let now = std::time::Instant::now();
                                while let Ok(cmd) = rx.try_recv() {
                                    match cmd {
                                        Command::Stop => return Ok(()),
                                        Command::Publish(data, base, done) => {
                                            if let Some((_, _, old, _, _)) = pending.take() {
                                                let _ =
                                                    old.send(Err(anyhow::anyhow!("superseded")));
                                            }
                                            let generation = data.offer.generation.clone();
                                            let reader = data.reader.clone();
                                            pending = Some((
                                                (data.into(), reader, generation),
                                                base,
                                                done,
                                                0,
                                                now,
                                            ));
                                        }
                                    }
                                }
                                if pending.as_ref().is_some_and(|p| now >= p.4) {
                                    let (data, base, done, attempt, _) = pending.take().unwrap();
                                    if base != GetClipboardSequenceNumber() || !data.1.current() {
                                        let _ = done
                                            .send(Err(anyhow::anyhow!("newer local clipboard")));
                                    } else {
                                        match OleSetClipboard(&data.0) {
                                            Ok(()) => {
                                                ownseq = GetClipboardSequenceNumber();
                                                sequence = ownseq;
                                                own = Some(data.0);
                                                origin = Some(data.2);
                                                tracing::info!(
                                                    event = "clipboard_applied",
                                                    sequence,
                                                    attempt
                                                );
                                                let _ = done.send(Ok(()));
                                            }
                                            Err(error) => {
                                                tracing::warn!(
                                                    event = "clipboard_ole_retry",
                                                    attempt,
                                                    code = error.code().0
                                                );
                                                if attempt < 6 {
                                                    pending = Some((
                                                        data,
                                                        base,
                                                        done,
                                                        attempt + 1,
                                                        now + std::time::Duration::from_millis(
                                                            15 << attempt,
                                                        ),
                                                    ));
                                                } else {
                                                    let _ = done.send(Err(error.into()));
                                                }
                                            }
                                        }
                                    }
                                }
                                let n = GetClipboardSequenceNumber();
                                if let Ok((seq, result)) = complete.try_recv() {
                                    reading = false;
                                    if seq == n && n != ownseq {
                                        let applied = match result {
                                            Ok(snap)
                                                if snap.roots.is_empty()
                                                    && snap.formats.is_empty() =>
                                            {
                                                true
                                            }
                                            Ok(snap) => events.try_send(snap).is_ok(),
                                            Err(error) => {
                                                let code = error
                                                    .downcast_ref::<Error>()
                                                    .map(|e| e.code().0);
                                                if retries.is_power_of_two() || retries == 0 {
                                                    tracing::warn!(
                                                        event = "clipboard_read_retry",
                                                        seq,
                                                        retries,
                                                        code = code.unwrap_or_default()
                                                    );
                                                }
                                                false
                                            }
                                        };
                                        if applied {
                                            sequence = seq;
                                            own = None;
                                            retries = 0;
                                        } else {
                                            next_read = now
                                                + std::time::Duration::from_millis(
                                                    15 << retries.min(5),
                                                );
                                            retries = retries.saturating_add(1);
                                        }
                                    }
                                }
                                if n != sequence && n != ownseq && !reading && now >= next_read {
                                    reading = jobs.try_send((n, origin.clone())).is_ok();
                                }
                            } else {
                                let _ = TranslateMessage(&msg);
                                DispatchMessageW(&msg);
                            }
                        }
                        Ok(())
                    })();
                    let mut owner_pid = 0;
                    let owner = GetClipboardOwner().ok();
                    if let Some(owner) = owner {
                        GetWindowThreadProcessId(owner, Some(&mut owner_pid));
                    }
                    let owned = own.is_some()
                        && (GetClipboardSequenceNumber() == ownseq
                            || owner_pid
                                == windows::Win32::System::Threading::GetCurrentProcessId());
                    if owned {
                        if let Err(e) = OleSetClipboard(None::<&IDataObject>) {
                            tracing::warn!(event="clipboard_release",error=%e);
                        }
                    }
                    drop(own);
                    let _ = RemoveClipboardFormatListener(window);
                    let _ = DestroyWindow(window);
                    h.store(0, Ordering::Release);
                    run
                })();
                if let Err(e) = result {
                    let _ = ready.send(Err(e.to_string()));
                    tracing::error!(event="clipboard_sta_end",error=%e);
                }
            })?;
        wait.recv_timeout(std::time::Duration::from_secs(5))?
            .map_err(anyhow::Error::msg)?;
        Ok(Arc::new(Self {
            cache,
            tx,
            hwnd,
            join: Mutex::new(Some(join)),
        }))
    }
}
/// Integration utility: uses the actual system clipboard, without pre-reading any file data.
pub fn offer_paths(paths: &[PathBuf]) -> Result<()> {
    unsafe {
        OleInitialize(None)?;
        let result = (|| -> Result<()> {
            let mut names = Vec::new();
            for p in paths {
                let p = std::fs::canonicalize(p)?;
                names.extend(p.to_string_lossy().encode_utf16());
                names.push(0u16)
            }
            names.push(0);
            let mut bytes = Vec::new();
            for x in [20u32, 0, 0, 0, 1] {
                bytes.extend(x.to_le_bytes())
            }
            for x in names {
                bytes.extend(x.to_le_bytes())
            }
            let medium = global(&bytes)?;
            let window = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("TunaKVM Copy Test"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )?;
            struct Window(HWND);
            impl Drop for Window {
                fn drop(&mut self) {
                    unsafe {
                        let _ = DestroyWindow(self.0);
                    }
                }
            }
            let _window = Window(window);
            OpenClipboard(Some(window))?;
            let result = (|| -> Result<()> {
                EmptyClipboard()?;
                SetClipboardData(15, Some(HANDLE(medium.u.hGlobal.0)))?;
                Ok(())
            })();
            let _ = CloseClipboard();
            if result.is_err() {
                let _ = GlobalFree(Some(medium.u.hGlobal));
            }
            result
        })();
        OleUninitialize();
        result
    }
}
/// Integration utility: exercises IDataObject::GetData and IStream::Read, as Explorer does.
pub fn pull_to(destination: &std::path::Path) -> Result<serde_json::Value> {
    unsafe {
        OleInitialize(None)?;
        let result = (|| -> Result<serde_json::Value> {
            let data = OleGetClipboard()?;
            let descriptor_format =
                fmt((format("FileGroupDescriptorW"), TYMED_HGLOBAL.0 as u32, -1));
            let mut desc = data.GetData(&descriptor_format)?;
            let handle = desc.u.hGlobal;
            let size = GlobalSize(handle);
            let p = GlobalLock(handle);
            if p.is_null() {
                ReleaseStgMedium(&mut desc);
                return Err(Error::from_thread().into());
            };
            let bytes = std::slice::from_raw_parts(p.cast::<u8>(), size);
            if size < 4 {
                bail!("invalid file group")
            };
            let count = u32::from_le_bytes(bytes[..4].try_into()?) as usize;
            if count > 10000 || 4 + count * std::mem::size_of::<Descriptor>() > size {
                bail!("invalid descriptor count")
            };
            let mut entries = Vec::new();
            for i in 0..count {
                entries.push(std::ptr::read_unaligned(
                    bytes
                        .as_ptr()
                        .add(4 + i * std::mem::size_of::<Descriptor>())
                        .cast::<Descriptor>(),
                ));
            }
            let _ = GlobalUnlock(handle);
            ReleaseStgMedium(&mut desc);
            std::fs::create_dir_all(destination)?;
            let mut report = Vec::new();
            for (i, d) in entries.iter().enumerate() {
                let n = d.name.iter().position(|x| *x == 0).unwrap_or(260);
                let name = String::from_utf16(&d.name[..n])?;
                if name.starts_with(['\\', '/'])
                    || name
                        .split(['\\', '/'])
                        .any(|x| x == ".." || x.contains(':'))
                {
                    bail!("unsafe virtual path")
                };
                let path = destination.join(&name);
                if d.attributes & 0x10 != 0 {
                    std::fs::create_dir_all(path)?;
                    continue;
                };
                if let Some(p) = path.parent() {
                    std::fs::create_dir_all(p)?
                };
                let fmt = fmt((format("FileContents"), TYMED_ISTREAM.0 as u32, i as i32));
                let mut medium = data.GetData(&fmt)?;
                let stream = medium.u.pstm.as_ref().context("missing IStream")?;
                let outcome = (|| -> Result<_> {
                    use std::io::Write;
                    let mut file = std::fs::File::create(path)?;
                    let mut hash = blake3::Hasher::new();
                    let mut total = 0u64;
                    let mut buffer = vec![0u8; 65536];
                    loop {
                        let mut n = 0;
                        let hr = stream.Read(
                            buffer.as_mut_ptr().cast(),
                            buffer.len() as u32,
                            Some(&mut n),
                        );
                        hr.ok()?;
                        if n == 0 {
                            break;
                        };
                        file.write_all(&buffer[..n as usize])?;
                        hash.update(&buffer[..n as usize]);
                        total += n as u64;
                    }
                    file.sync_all()?;
                    let expected = ((d.size_high as u64) << 32) | d.size_low as u64;
                    if total != expected {
                        bail!("virtual file size mismatch")
                    };
                    Ok(
                        serde_json::json!({"path":name,"bytes":total,"blake3":hash.finalize().to_hex().to_string()}),
                    )
                })();
                ReleaseStgMedium(&mut medium);
                report.push(outcome?);
            }
            Ok(serde_json::json!({"files":report}))
        })();
        OleUninitialize();
        result
    }
}

unsafe extern "system" fn window_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    DefWindowProcW(h, m, w, l)
}
/// Publish multiple real Win32 formats for integration tests.
pub fn offer_formats(label: &str) -> Result<serde_json::Value> {
    unsafe {
        OleInitialize(None)?;
        let result = (|| -> Result<serde_json::Value> {
            let text = format!("TunaKVM 剪贴板 {label}");
            let unicode: Vec<u8> = text
                .encode_utf16()
                .chain(Some(0))
                .flat_map(|x| x.to_le_bytes())
                .collect();
            let prefix = "<html><body><!--StartFragment-->";
            let fragment = format!("<b>TunaKVM 富文本 {label}</b>");
            let tail = "<!--EndFragment--></body></html>";
            let header = |a, b, c, d| {
                format!("Version:1.0\r\nStartHTML:{a:010}\r\nEndHTML:{b:010}\r\nStartFragment:{c:010}\r\nEndFragment:{d:010}\r\n")
            };
            let start = header(0, 0, 0, 0).len();
            let end = start + prefix.len() + fragment.len() + tail.len();
            let html = format!(
                "{}{}{}{}\0",
                header(
                    start,
                    end,
                    start + prefix.len(),
                    start + prefix.len() + fragment.len()
                ),
                prefix,
                fragment,
                tail
            )
            .into_bytes();
            let mut seed = vec![0; 124 + 16];
            seed[..4].copy_from_slice(&124u32.to_le_bytes());
            seed[4..8].copy_from_slice(&2u32.to_le_bytes());
            seed[8..12].copy_from_slice(&(-2i32).to_le_bytes());
            seed[12..14].copy_from_slice(&1u16.to_le_bytes());
            seed[14..16].copy_from_slice(&32u16.to_le_bytes());
            seed[124..].copy_from_slice(&[
                10, 20, 30, 255, 40, 50, 60, 128, 70, 80, 90, 255, 100, 110, 120, 255,
            ]);
            let png = crate::bitmap::dib_to_png(&seed)?;
            let dib = crate::bitmap::png_to_dib(&png)?;
            let expected = serde_json::json!({"text":text,"html_blake3":blake3::hash(html.strip_suffix(&[0]).unwrap_or(&html)).to_hex().to_string(),"pixels_blake3":blake3::hash(&dib[124..]).to_hex().to_string(),"png_blake3":blake3::hash(&png).to_hex().to_string()});
            let window = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("TunaKVM Format Test"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )?;
            OpenClipboard(Some(window))?;
            let result = (|| -> Result<()> {
                EmptyClipboard()?;
                let marker = global(&0u32.to_le_bytes())?;
                SetClipboardData(
                    format("ExcludeClipboardContentFromMonitorProcessing") as u32,
                    Some(HANDLE(marker.u.hGlobal.0)),
                )?;
                for (name, bytes) in [
                    ("CF_UNICODETEXT", unicode),
                    ("HTML Format", html),
                    ("CF_DIBV5", dib),
                    ("PNG", png),
                ] {
                    let medium = global(&bytes)?;
                    if let Err(e) =
                        SetClipboardData(known(name) as u32, Some(HANDLE(medium.u.hGlobal.0)))
                    {
                        let _ = GlobalFree(Some(medium.u.hGlobal));
                        return Err(e.into());
                    };
                }
                Ok(())
            })();
            let _ = CloseClipboard();
            let _ = DestroyWindow(window);
            result?;
            Ok(expected)
        })();
        OleUninitialize();
        result
    }
}
pub fn inspect_formats() -> Result<serde_json::Value> {
    unsafe {
        OleInitialize(None)?;
        let result = (|| -> Result<serde_json::Value> {
            let data = OleGetClipboard()?;
            let mut report = serde_json::json!({});
            for name in ["CF_UNICODETEXT", "HTML Format", "CF_DIBV5", "PNG"] {
                let f = fmt((known(name), TYMED_HGLOBAL.0 as u32, -1));
                let mut medium = data
                    .GetData(&f)
                    .with_context(|| format!("IDataObject::GetData {name}"))?;
                let h = medium.u.hGlobal;
                let p = GlobalLock(h);
                if p.is_null() {
                    ReleaseStgMedium(&mut medium);
                    return Err(Error::from_thread().into());
                };
                let n = GlobalSize(h);
                let bytes = std::slice::from_raw_parts(p.cast::<u8>(), n);
                if name == "CF_UNICODETEXT" {
                    let wide: Vec<_> = bytes
                        .chunks_exact(2)
                        .map(|b| u16::from_le_bytes([b[0], b[1]]))
                        .take_while(|x| *x != 0)
                        .collect();
                    report["text"] = serde_json::json!(String::from_utf16(&wide)?);
                } else if name == "CF_DIBV5" {
                    if n < 124 {
                        bail!("invalid DIBV5")
                    };
                    report["pixels_blake3"] = serde_json::json!(blake3::hash(
                        &bytes[124..124 + u32::from_le_bytes(bytes[20..24].try_into()?) as usize]
                    )
                    .to_hex()
                    .to_string());
                } else {
                    let key = if name == "HTML Format" {
                        "html_blake3"
                    } else {
                        "png_blake3"
                    };
                    report[key] = serde_json::json!(blake3::hash(
                        &bytes[..bytes
                            .iter()
                            .rposition(|x| *x != 0)
                            .map(|i| i + 1)
                            .unwrap_or(0)]
                    )
                    .to_hex()
                    .to_string());
                }
                let _ = GlobalUnlock(h);
                ReleaseStgMedium(&mut medium);
            }
            Ok(report)
        })();
        OleUninitialize();
        result
    }
}

/// Run only from a disposable noninteractive window station.
#[test]
#[ignore = "requires a private, empty Windows clipboard"]
fn isolated_ole_roundtrip() -> Result<()> {
    anyhow::ensure!(
        std::env::var("TUNA_PRIVATE_CLIPBOARD").as_deref() == Ok("1"),
        "private clipboard required"
    );
    anyhow::ensure!(
        unsafe { CountClipboardFormats() } == 0,
        "refuse to overwrite a populated clipboard"
    );
    struct Memory(Vec<u8>);
    impl ReadAt for Memory {
        fn read_at(&self, _: u32, offset: u64, length: u32) -> Result<Vec<u8>> {
            Ok(
                self.0[offset as usize..(offset as usize + length as usize).min(self.0.len())]
                    .to_vec(),
            )
        }
    }
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let service = NativeClipboard::start(tx, false)?;
    let (ready, go) = mpsc::channel();
    let busy = thread::spawn(move || unsafe {
        OpenClipboard(None).unwrap();
        ready.send(()).unwrap();
        thread::sleep(std::time::Duration::from_millis(180));
        CloseClipboard().unwrap();
    });
    go.recv_timeout(std::time::Duration::from_secs(2))?;
    let bytes: Vec<_> = "甲🎵\r\n"
        .repeat(32000)
        .encode_utf16()
        .chain(Some(0))
        .flat_map(u16::to_le_bytes)
        .collect();
    service.publish(
        ClipboardOffer {
            generation: "synthetic-1".into(),
            files: vec![],
            formats: vec![FormatEntry {
                name: "CF_UNICODETEXT".into(),
                id: 0,
                hash: clipboard_format_hash(&bytes),
                size: bytes.len() as u64,
            }],
        },
        Arc::new(Memory(bytes.clone())),
    )?;
    busy.join().unwrap();
    let local = unsafe { snapshot((GetClipboardSequenceNumber(), None))? };
    assert!(local
        .formats
        .iter()
        .any(|(name, b)| name == "CF_UNICODETEXT" && b == &bytes));
    thread::sleep(std::time::Duration::from_millis(200));
    assert!(rx.try_recv().is_err(), "remote write echoed");
    offer_formats("乙🖥")?;
    for _ in 0..100 {
        if let Ok(s) = rx.try_recv() {
            assert!(s.formats.iter().any(|(name, _)| name == "HTML Format"));
            assert!(s.formats.iter().any(|(name, _)| name == "CF_UNICODETEXT"));
            assert!(s.formats.iter().any(|(name, _)| name == "PNG"));
            service.stop()?;
            return Ok(());
        }
        thread::sleep(std::time::Duration::from_millis(25));
    }
    bail!("missed local change")
}
