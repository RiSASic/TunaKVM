//! Bounded, offset-based file transfer. The peer can read only explicitly offered objects.
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Mutex,
    },
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use tunakvm_platform::services::*;
pub const CHUNK: u32 = 256 * 1024;
#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    pub generation: String,
    pub id: u32,
    pub offset: u64,
    pub length: u32,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Reply {
    pub length: u32,
    pub hash: String,
    pub error: Option<String>,
}
#[derive(Debug)]
enum Object {
    File {
        path: PathBuf,
        size: u64,
        modified: SystemTime,
    },
    Bytes(Vec<u8>),
}
#[derive(Debug)]
pub struct Source {
    generation: String,
    objects: HashMap<u32, Object>,
    pub offer: ClipboardOffer,
}
fn relative(path: &Path) -> Result<String> {
    let s = path
        .to_str()
        .context("non-Unicode file name cannot be offered")?
        .replace('\\', "/");
    if s.is_empty()
        || s.starts_with('/')
        || s.split('/')
            .any(|s| s == ".." || s == "." || s.contains(':') || s.is_empty())
    {
        bail!("unsafe relative clipboard path")
    };
    tunakvm_platform::services::validate_virtual_path(&s)?;
    Ok(s)
}
impl Source {
    pub fn snapshot(generation: String, snapshot: ClipboardSnapshot) -> Result<Self> {
        let mut s = Self {
            generation: generation.clone(),
            objects: HashMap::new(),
            offer: ClipboardOffer {
                generation,
                files: vec![],
                formats: vec![],
            },
        };
        for root in snapshot.roots {
            let name = root.file_name().context("cannot offer filesystem root")?;
            s.walk(&root, Path::new(name))?;
        }
        for (mut name, mut bytes) in snapshot.formats {
            if matches!(name.as_str(),"CF_DIBV5"|"CF_DIB"){
                if s.offer.formats.iter().any(|f|f.name=="TunaKVM.DibPng"){continue}
                if let Ok(png)=tunakvm_platform::bitmap::dib_to_png(&bytes){
                    name="TunaKVM.DibPng".into();bytes=png;
                }
            }
            let id = s.objects.len() as u32;
            s.offer.formats.push(FormatEntry {
                hash: clipboard_format_hash(&bytes),
                id,
                name,
                size: bytes.len() as u64,
            });
            s.objects.insert(id, Object::Bytes(bytes));
        }
        // Metadata is bounded independently of file sizes. Reject rather than truncate a tree.
        if serde_json::to_vec(&s.offer)?.len() > 200 * 1024 {
            bail!("clipboard metadata exceeds 200 KiB; split the selection")
        };
        Ok(s)
    }
    fn walk(&mut self, path: &Path, rel: &Path) -> Result<()> {
        if self.offer.files.len() >= 10000 {
            bail!("too many clipboard entries")
        };
        let m = std::fs::symlink_metadata(path)
            .with_context(|| format!("inspect {}", path.display()))?;
        if m.file_type().is_symlink() {
            bail!("symlinks/reparse points are not exported")
        };
        let attributes = file_attributes(&m)?;
        let id = self.objects.len() as u32;
        let modified = m.modified()?;
        self.objects.insert(
            id,
            Object::File {
                path: path.to_owned(),
                size: m.len(),
                modified,
            },
        );
        self.offer.files.push(FileEntry {
            id,
            path: relative(rel)?,
            size: if m.is_dir() { 0 } else { m.len() },
            modified: modified.duration_since(UNIX_EPOCH)?.as_secs(),
            attributes,
            directory: m.is_dir(),
        });
        if m.is_dir() {
            let mut entries = std::fs::read_dir(path)?.collect::<std::io::Result<Vec<_>>>()?;
            entries.sort_by_key(|e| e.file_name());
            for e in entries {
                self.walk(&e.path(), &rel.join(e.file_name()))?;
            }
        }
        Ok(())
    }
    pub fn read(&self, r: &Request) -> Result<Vec<u8>> {
        if r.generation != self.generation {
            bail!("clipboard offer expired")
        };
        if r.length == 0 || r.length > CHUNK {
            bail!("chunk length outside 1..256 KiB")
        };
        match self.objects.get(&r.id).context("object was not offered")? {
            Object::Bytes(b) => {
                if r.offset > b.len() as u64 {
                    bail!("offset beyond end")
                };
                Ok(
                    b[r.offset as usize..(r.offset as usize + r.length as usize).min(b.len())]
                        .to_vec(),
                )
            }
            Object::File {
                path,
                size,
                modified,
            } => {
                let mut f = std::fs::File::open(path)?;
                let m = f.metadata()?;
                if m.is_dir() || m.len() != *size || m.modified()? != *modified {
                    bail!("source changed since copy; copy again")
                };
                if r.offset > *size {
                    bail!("offset beyond end")
                };
                f.seek(SeekFrom::Start(r.offset))?;
                let mut data = vec![0; (r.length as u64).min(*size - r.offset) as usize];
                f.read_exact(&mut data)?;
                let after=f.metadata()?;
                if after.len()!=*size || after.modified()?!=*modified {
                    bail!("source changed during read; copy again")
                }
                Ok(data)
            }
        }
    }
}
#[derive(Default)]
pub struct Progress {
    pub cancel_notify: tokio::sync::Notify,
    pub bytes: AtomicU64,
    pub requests: AtomicU64,
    pub cancelled: AtomicBool,
}
impl Progress {
    pub fn status(&self) -> serde_json::Value {
        serde_json::json!({"bytes":self.bytes.load(Ordering::Relaxed),"requests":self.requests.load(Ordering::Relaxed),"cancelled":self.cancelled.load(Ordering::Relaxed)})
    }
}
/// A single bucket shared by all file streams prevents concurrency multiplying bandwidth.
pub struct Limiter {
    state: Mutex<(Instant, f64)>,
    rate: AtomicU64,
}
impl Default for Limiter {
    fn default() -> Self {
        Self {
            state: Mutex::new((Instant::now(), CHUNK as f64)),
            rate: AtomicU64::new(32 * 1024 * 1024),
        }
    }
}
impl Limiter {
    pub async fn acquire(&self, n: u32, rtt: std::time::Duration) -> Result<()> {
        // Under congestion back off aggressively; let control and datagrams consume capacity first.
        let rate = if rtt.as_millis() > 3 {
            16 * 1024 * 1024
        } else {
            32 * 1024 * 1024
        };
        self.rate.store(rate, Ordering::Relaxed);
        loop {
            let wait = {
                let mut s = self.state.lock().unwrap();
                let now = Instant::now();
                s.1 = (s.1 + now.duration_since(s.0).as_secs_f64() * rate as f64)
                    .min(CHUNK as f64 * 4.);
                s.0 = now;
                if s.1 >= n as f64 {
                    s.1 -= n as f64;
                    None
                } else {
                    Some(std::time::Duration::from_secs_f64(
                        (n as f64 - s.1) / rate as f64,
                    ))
                }
            };
            match wait {
                None => return Ok(()),
                Some(d) => tokio::time::sleep(d).await,
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn path_traversal_rejected() {
        for p in ["../a", "/root", "a/../b", "C:/windows", "a//b"] {
            assert!(relative(Path::new(p)).is_err(), "{p}");
        }
        assert_eq!(relative(Path::new("folder/file")).unwrap(), "folder/file");
    }
    #[test]
    fn lazy_large_file_and_resume() {
        let path = std::env::temp_dir().join(format!("tunakvm-file-test-{}", std::process::id()));
        let f = std::fs::File::create(&path).unwrap();
        f.set_len(1_300_000_000).unwrap();
        let s = Source::snapshot(
            "test".into(),
            ClipboardSnapshot {
                roots: vec![path.clone()],
                formats: vec![],
            },
        )
        .unwrap();
        assert_eq!(s.offer.files[0].size, 1_300_000_000);
        let r = Request {
            generation: "test".into(),
            id: 0,
            offset: 1_299_999_990,
            length: CHUNK,
        };
        assert_eq!(s.read(&r).unwrap(), vec![0; 10]);
        assert!(s
            .read(&Request {
                generation: "old".into(),
                ..r
            })
            .is_err());
        std::fs::remove_file(path).unwrap();
    }
}
