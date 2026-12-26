//! The controlling desktop owns this preference. Peers still receive a
//! protocol-v2 Place in absolute desktop coordinates.
use anyhow::{ensure, Context, Result};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Mutex, RwLock},
};
use tunakvm_platform::traits::Monitor;

const FILE: &str = "entry-monitors.json";
type Choices = BTreeMap<String, String>;

#[derive(Default)]
pub struct Entries {
    choices: RwLock<Choices>,
    writer: Mutex<()>,
}

impl Entries {
    pub fn load(dir: &Path) -> Self {
        let choices = match std::fs::read(dir.join(FILE)) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                tracing::warn!(event="monitor_preferences_invalid", %e);
                Choices::new()
            }),
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!(event="monitor_preferences_unreadable", %e);
                }
                Choices::new()
            }
        };
        Self {
            choices: RwLock::new(choices),
            writer: Mutex::new(()),
        }
    }

    pub fn selected(&self, peer: &str) -> Option<String> {
        self.choices.read().unwrap().get(peer).cloned()
    }

    pub fn save(&self, dir: &Path, peer: &str, name: Option<String>) -> Result<()> {
        let _write = self.writer.lock().unwrap();
        let mut next = self.choices.read().unwrap().clone();
        if let Some(name) = name {
            next.insert(peer.to_owned(), name);
        } else {
            next.remove(peer);
        }
        let tmp = dir.join("entry-monitors.json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(&next)?)?;
        std::fs::rename(tmp, dir.join(FILE))?;
        *self.choices.write().unwrap() = next;
        Ok(())
    }
}

pub fn resolve(screens: &[Monitor], name: Option<&str>) -> Result<Option<[i32; 4]>> {
    let m = if let Some(name) = name {
        ensure!(
            !name.is_empty() && name.len() <= 512,
            "invalid monitor name"
        );
        let mut matches = screens.iter().filter(|m| m.name == name);
        let screen = matches
            .next()
            .context("指定屏幕已离线，请重新选择入口屏幕")?;
        ensure!(matches.next().is_none(), "入口屏幕名称重复，请选择跟随主屏");
        screen
    } else if let Some(screen) = screens
        .iter()
        .find(|m| m.primary)
        .or_else(|| screens.first())
    {
        screen
    } else {
        // Headless and mobile peers may not advertise a desktop.
        return Ok(None);
    };
    let [l, t, r, b] = m.rect;
    ensure!(
        r.checked_sub(l).is_some_and(|w| w > 0) && b.checked_sub(t).is_some_and(|h| h > 0),
        "invalid desktop geometry"
    );
    Ok(Some(m.rect))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::mode::edge_point;
    #[test]
    fn dual_screen_entry_is_persistent_and_independent_of_enumeration() -> Result<()> {
        let screen = |name: &str, rect, primary| Monitor {
            name: name.into(),
            rect,
            primary,
            physical: [1, 1],
            dpi: [96, 96],
            refresh_hz: 60,
        };
        let mut monitors = [
            screen("DISPLAY5", [2560, 0, 4000, 2560], false),
            screen("DISPLAY1", [0, 0, 2560, 1440], true),
        ];
        let dir = std::env::temp_dir().join(format!("tuna-monitor-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        Entries::default().save(&dir, "pc1", Some("DISPLAY5".into()))?;
        let entries = Entries::load(&dir);
        for _ in 0..2 {
            let point = |peer| -> Result<_> {
                let rect = resolve(&monitors, entries.selected(peer).as_deref())?.unwrap();
                Ok(edge_point(rect, "top", 0.5, true))
            };
            assert_eq!(point("pc1")?, (3279, 2551));
            assert_eq!(point("pc2")?, (1279, 1431));
            monitors.reverse();
        }
        assert!(resolve(&monitors[1..], Some("DISPLAY5")).is_err());
        assert!(resolve(
            &[monitors[0].clone(), monitors[0].clone()],
            Some("DISPLAY5")
        )
        .is_err());
        entries.save(&dir, "pc1", None)?;
        assert!(Entries::load(&dir).selected("pc1").is_none());
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }
}
