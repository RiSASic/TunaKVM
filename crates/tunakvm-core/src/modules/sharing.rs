//! Local restrictions only narrow the grants of paired or centrally managed peers.
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::{
    path::Path,
    sync::{Mutex, RwLock},
};
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Rules {
    allow_input: bool,
    input_blacklist: Vec<String>,
    allow_audio: bool,
    audio_blacklist: Vec<String>,
    allow_clipboard: bool,
    clipboard_blacklist: Vec<String>,
    allow_usb: bool,
    usb_blacklist: Vec<String>,
}
impl Rules {
    pub fn allows(&self, id: &str, grant: &str) -> bool {
        let (enabled, blocked) = match grant {
            "allow_input" | "allow_pen" => (self.allow_input, &self.input_blacklist),
            "allow_audio" => (self.allow_audio, &self.audio_blacklist),
            "allow_file" => (self.allow_clipboard, &self.clipboard_blacklist),
            "usb" => (self.allow_usb, &self.usb_blacklist),
            _ => return true,
        };
        enabled && !blocked.iter().any(|p| p.eq_ignore_ascii_case(id))
    }
}
#[derive(Default)]
pub struct Sharing {
    current: RwLock<Option<Rules>>,
    writer: Mutex<()>,
}
const NAME: &str = "local-sharing.json";
impl Sharing {
    pub fn load(dir: &Path) -> Self {
        let current = match std::fs::read(dir.join(NAME)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            data => Some(
                data.ok()
                    .and_then(|b| serde_json::from_slice(&b).ok())
                    .unwrap_or_else(|| {
                        tracing::error!(event = "sharing_policy_unreadable");
                        Rules {
                            allow_input: false,
                            allow_audio: false,
                            allow_clipboard: false,
                            allow_usb: false,
                            input_blacklist: vec![],
                            audio_blacklist: vec![],
                            clipboard_blacklist: vec![],
                            usb_blacklist: vec![],
                        }
                    }),
            ),
        };
        Self {
            current: RwLock::new(current),
            writer: Mutex::new(()),
        }
    }
    pub fn allows(&self, id: &str, grant: &str) -> bool {
        self.current
            .read()
            .unwrap()
            .as_ref()
            .is_none_or(|r| r.allows(id, grant))
    }
    pub fn save(&self, dir: &Path, rules: Rules, init: bool) -> Result<Rules> {
        let _guard = self.writer.lock().unwrap();
        if init {
            if let Some(old) = self.current.read().unwrap().as_ref() {
                return Ok(old.clone());
            }
        }
        let bytes = serde_json::to_vec(&rules)?;
        ensure!(bytes.len() < 200000, "too many exclusions");
        let tmp = dir.join("local-sharing.json.tmp");
        std::fs::write(&tmp, bytes)?;
        std::fs::rename(tmp, dir.join(NAME))?;
        *self.current.write().unwrap() = Some(rules.clone());
        Ok(rules)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rules_survive_restart_and_stale_ui() -> Result<()> {
        let d = std::env::temp_dir().join(format!("tunakvm-policy-{}", std::process::id()));
        std::fs::create_dir_all(&d)?;
        let mut r = Rules {
            allow_input: true,
            allow_audio: true,
            allow_clipboard: false,
            allow_usb: true,
            input_blacklist: vec!["ABC".into()],
            audio_blacklist: vec![],
            clipboard_blacklist: vec![],
            usb_blacklist: vec!["def".into()],
        };
        Sharing::default().save(&d, r.clone(), false)?;
        let p = Sharing::load(&d);
        r.allow_clipboard = true;
        p.save(&d, r, true)?;
        assert!(!p.allows("abc", "allow_pen"));
        assert!(p.allows("def", "allow_input"));
        assert!(!p.allows("def", "usb"));
        assert!(!p.allows("abc", "allow_file"));
        assert!(p.allows("abc", "allow_audio"));
        std::fs::write(d.join(NAME), b"{")?;
        assert!(!Sharing::load(&d).allows("abc", "allow_audio"));
        std::fs::remove_dir_all(d)?;
        Ok(())
    }
}
