//! GTK owns the X11 selection and serves image/text targets through the desktop event loop.
use crate::services::*;
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};
struct Helper {
    input: std::process::ChildStdin,
    output: std::process::ChildStdout,
}
impl Helper {
    fn rpc(&mut self, mut request: Value, bytes: &[u8]) -> Result<(Value, Vec<u8>)> {
        request["bytes"] = json!(bytes.len());
        let data = serde_json::to_vec(&request)?;
        self.input.write_all(&(data.len() as u32).to_le_bytes())?;
        self.input.write_all(&data)?;
        self.input.write_all(bytes)?;
        self.input.flush()?;
        let mut n = [0; 4];
        self.output.read_exact(&mut n)?;
        let n = u32::from_le_bytes(n) as usize;
        ensure!(n <= 65536, "clipboard response header");
        let mut data = vec![0; n];
        self.output.read_exact(&mut data)?;
        let v: Value = serde_json::from_slice(&data)?;
        ensure!(v["error"].is_null(), "clipboard helper: {}", v["error"]);
        let size = v["bytes"].as_u64().context("clipboard response length")? as usize;
        ensure!(size <= 16 * 1024 * 1024, "clipboard size limit");
        let mut body = vec![0; size];
        self.output.read_exact(&mut body)?;
        Ok((v, body))
    }
}
pub struct Clipboard {
    child: Mutex<std::process::Child>,
    helper: Mutex<Helper>,
    last: Mutex<String>,
    stopped: AtomicBool,
}
impl Clipboard {
    pub fn start(tx: tokio::sync::mpsc::Sender<ClipboardSnapshot>) -> Result<Arc<Self>> {
        let mut child = std::process::Command::new("/usr/bin/python3")
            .args(["-c", include_str!("clipboard_helper.py")])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()?;
        let input = child.stdin.take().context("clipboard stdin")?;
        let output = child.stdout.take().context("clipboard stdout")?;
        let this = Arc::new(Self {
            child: Mutex::new(child),
            helper: Mutex::new(Helper { input, output }),
            last: Mutex::new(String::new()),
            stopped: false.into(),
        });
        let weak = Arc::downgrade(&this);
        std::thread::spawn(move || loop {
            let Some(this) = weak.upgrade() else { break };
            if this.stopped.load(Ordering::Acquire) {
                break;
            }
            let result = this
                .helper
                .lock()
                .unwrap()
                .rpc(json!({"method":"snapshot"}), &[]);
            match result {
                Ok((metadata, bytes)) => {
                    let digest = blake3::hash(&bytes).to_hex().to_string();
                    let mut last = this.last.lock().unwrap();
                    if *last != digest {
                        *last = digest;
                        if !bytes.is_empty() {
                            let format = if metadata["mime"] == "text/plain" {
                                (
                                    "CF_UNICODETEXT".to_string(),
                                    String::from_utf8_lossy(&bytes)
                                        .encode_utf16()
                                        .chain(Some(0))
                                        .flat_map(u16::to_le_bytes)
                                        .collect(),
                                )
                            } else {
                                ("PNG".to_string(), bytes)
                            };
                            let _ = tx.try_send(ClipboardSnapshot {
                                roots: vec![],
                                formats: vec![format],
                            });
                        }
                    }
                }
                Err(e) => {
                    tracing::warn!(event="clipboard_native",error=%e);
                    break;
                }
            }
            drop(this);
            std::thread::sleep(std::time::Duration::from_millis(400));
        });
        Ok(this)
    }
}
impl ClipboardService for Clipboard {
    fn publish(&self, offer: ClipboardOffer, reader: Arc<dyn ReadAt>) -> Result<()> {
        ensure!(
            offer.files.is_empty(),
            "Linux virtual-file promises unavailable"
        );
        let format = offer
            .formats
            .iter()
            .find(|f| ["PNG", "TunaKVM.DibPng"].contains(&f.name.as_str()))
            .or_else(|| offer.formats.iter().find(|f| f.name == "CF_UNICODETEXT"))
            .context("no supported clipboard format")?;
        ensure!(format.size <= 16 * 1024 * 1024, "clipboard size limit");
        let mut bytes = Vec::new();
        while bytes.len() < (format.size as usize) {
            let block = reader.read_at(
                format.id,
                bytes.len() as u64,
                ((format.size as usize - bytes.len()).min(262144)) as u32,
            )?;
            ensure!(!block.is_empty(), "clipboard truncated");
            bytes.extend(block);
        }
        let (mime, bytes) = if format.name == "CF_UNICODETEXT" {
            ensure!(bytes.len() % 2 == 0, "UTF16 alignment");
            let units: Vec<_> = bytes
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes(c.try_into().unwrap()))
                .take_while(|u| *u != 0)
                .collect();
            ("text/plain", String::from_utf16(&units)?.into_bytes())
        } else {
            ("image/png", bytes)
        };
        self.helper
            .lock()
            .unwrap()
            .rpc(json!({"method":"publish","mime":mime}), &bytes)?;
        *self.last.lock().unwrap() = blake3::hash(&bytes).to_hex().to_string();
        Ok(())
    }
    fn stop(&self) -> Result<()> {
        self.stopped.store(true, Ordering::Release);
        let mut child = self.child.lock().unwrap();
        let _ = child.kill();
        let _ = child.wait();
        Ok(())
    }
    fn clear_cache(&self) -> Result<()> {
        Ok(())
    }
}
impl Drop for Clipboard {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
