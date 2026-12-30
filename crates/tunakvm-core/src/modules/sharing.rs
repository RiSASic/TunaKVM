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
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub input: bool,
    pub clipboard: bool,
    pub audio: bool,
    pub usb: bool,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            input: true,
            clipboard: true,
            audio: true,
            usb: true,
        }
    }
}
impl Limits {
    pub fn rules(&self) -> Rules {
        Rules {
            allow_input: self.input,
            allow_clipboard: self.clipboard,
            allow_audio: self.audio,
            allow_usb: self.usb,
            input_blacklist: vec![],
            audio_blacklist: vec![],
            clipboard_blacklist: vec![],
            usb_blacklist: vec![],
        }
    }
    fn allows(&self, grant: &str) -> bool {
        match grant {
            "allow_input" | "allow_pen" => self.input,
            "allow_file" => self.clipboard,
            "allow_audio" => self.audio,
            "usb" => self.usb,
            _ => true,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delegation {
    pub owner: String,
    pub edge: String,
    pub limits: Limits,
}
impl Delegation {
    pub fn follows(&self, local: &str) -> bool {
        !self.owner.is_empty() && self.owner != local
    }
}

#[derive(Default)]
pub struct Sharing {
    controller: RwLock<Delegation>,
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
        let controller = match std::fs::read(dir.join("controller.json")) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Delegation::default(),
            bytes => bytes
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_else(|| {
                    tracing::error!(event = "controller_policy_unreadable");
                    Delegation {
                        limits: Limits {
                            input: false,
                            clipboard: false,
                            audio: false,
                            usb: false,
                        },
                        ..Default::default()
                    }
                }),
        };
        Self {
            controller: RwLock::new(controller),
            current: RwLock::new(current),
            writer: Mutex::new(()),
        }
    }
    pub fn allows(&self, id: &str, grant: &str) -> bool {
        self.controller.read().unwrap().limits.allows(grant)
            && self
                .current
                .read()
                .unwrap()
                .as_ref()
                .is_none_or(|r| r.allows(id, grant))
    }
    pub fn controller(&self) -> Delegation {
        self.controller.read().unwrap().clone()
    }
    pub fn save_controller(&self, dir: &Path, next: &Delegation) -> Result<()> {
        let mut current = self.controller.write().unwrap();
        let tmp = dir.join("controller.json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(next)?)?;
        std::fs::rename(tmp, dir.join("controller.json"))?;
        *current = next.clone();
        Ok(())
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
