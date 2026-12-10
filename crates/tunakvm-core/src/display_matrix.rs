//! Ownership ledger. OS operations must succeed before committing changes here.
use anyhow::{ensure, Context, Result};
use std::collections::BTreeMap;
use tunakvm_protocol::display::{DisplayResource, DisplaySpec};
#[derive(Debug)]
pub struct DisplayMatrix {
    displays: BTreeMap<String, DisplayResource>,
    revision: u64,
}
impl Default for DisplayMatrix {
    fn default() -> Self {
        let revision = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_micros() as u64)
            .unwrap_or(0)
            & ((1u64 << 52) - 1);
        Self {
            displays: BTreeMap::new(),
            revision,
        }
    }
}
impl DisplayMatrix {
    pub fn list(&self) -> Vec<DisplayResource> {
        self.displays.values().cloned().collect()
    }
    pub fn register(
        &mut self,
        id: String,
        virtual_display: bool,
        spec: DisplaySpec,
    ) -> Result<DisplayResource> {
        spec.validate()?;
        ensure!(
            !id.is_empty() && id.len() <= 256 && !self.displays.contains_key(&id),
            "invalid or duplicate display ID"
        );
        self.revision = self
            .revision
            .checked_add(1)
            .context("generation exhausted")?;
        let item = DisplayResource {
            display_id: id.clone(),
            virtual_display,
            spec,
            sink_peer_id: None,
            streaming: false,
            generation: self.revision,
        };
        self.displays.insert(id, item.clone());
        Ok(item)
    }
    pub fn synchronize(&mut self, discovered: Vec<DisplayResource>) -> Result<()> {
        let present: std::collections::BTreeSet<_> =
            discovered.iter().map(|d| d.display_id.clone()).collect();
        self.displays
            .retain(|id, d| d.streaming || present.contains(id));
        for native in discovered {
            if let Some(current) = self.displays.get_mut(&native.display_id) {
                if !current.streaming {
                    current.spec = native.spec;
                    current.virtual_display = native.virtual_display;
                }
            } else {
                self.register(native.display_id, native.virtual_display, native.spec)?;
            }
        }
        Ok(())
    }
    fn current(&mut self, id: &str, generation: u64) -> Result<&mut DisplayResource> {
        let item = self.displays.get_mut(id).context("unknown display")?;
        ensure!(item.generation == generation, "stale display generation");
        Ok(item)
    }
    pub fn assign(&mut self, id: &str, generation: u64, peer: &str) -> Result<()> {
        ensure!(!peer.is_empty() && peer.len() <= 256, "invalid sink peer");
        let item = self.current(id, generation)?;
        ensure!(!item.streaming, "stop stream before reassignment");
        item.sink_peer_id = Some(peer.into());
        Ok(())
    }
    pub fn stream(&mut self, id: &str, generation: u64, active: bool) -> Result<()> {
        let item = self.current(id, generation)?;
        ensure!(
            !active || item.sink_peer_id.is_some(),
            "display has no sink"
        );
        item.streaming = active;
        Ok(())
    }
    pub fn resize(&mut self, id: &str, generation: u64, spec: DisplaySpec) -> Result<()> {
        spec.validate()?;
        let item = self.current(id, generation)?;
        ensure!(
            item.virtual_display && !item.streaming,
            "resize requires stopped owned virtual display"
        );
        item.spec = spec;
        Ok(())
    }
    pub fn destroy(&mut self, id: &str, generation: u64) -> Result<DisplayResource> {
        let item = self.current(id, generation)?;
        ensure!(
            item.virtual_display && !item.streaming,
            "cannot destroy physical or streaming display"
        );
        self.displays.remove(id).context("unknown display")
    }
    /// Called after OS cleanup. Physical resources remain available on the Host.
    pub fn reclaim_peer(&mut self, peer: &str) -> Vec<DisplayResource> {
        let ids: Vec<_> = self
            .displays
            .iter()
            .filter(|(_, d)| d.sink_peer_id.as_deref() == Some(peer))
            .map(|(id, _)| id.clone())
            .collect();
        let mut removed = Vec::new();
        for id in ids {
            if self.displays[&id].virtual_display {
                if let Some(d) = self.displays.remove(&id) {
                    removed.push(d);
                }
            } else if let Some(d) = self.displays.get_mut(&id) {
                d.streaming = false;
                d.sink_peer_id = None;
            }
        }
        removed
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use tunakvm_protocol::display::Rotation;
    fn spec() -> DisplaySpec {
        DisplaySpec {
            width: 1920,
            height: 1080,
            refresh_millihz: 60000,
            dpi: 96,
            rotation: Rotation::Landscape,
        }
    }
    #[test]
    fn disconnect_isolates_sinks_and_preserves_physical_displays() {
        let mut m = DisplayMatrix::default();
        let p = m.register("physical".into(), false, spec()).unwrap();
        let a = m.register("a".into(), true, spec()).unwrap();
        let b = m.register("b".into(), true, spec()).unwrap();
        m.assign("physical", p.generation, "one").unwrap();
        m.assign("a", a.generation, "one").unwrap();
        m.assign("b", b.generation, "two").unwrap();
        m.stream("b", b.generation, true).unwrap();
        assert_eq!(m.reclaim_peer("one").len(), 1);
        let list = m.list();
        assert_eq!(list.len(), 2);
        assert!(list.iter().any(|d| d.display_id == "b" && d.streaming));
        assert!(list
            .iter()
            .any(|d| d.display_id == "physical" && d.sink_peer_id.is_none()));
        assert!(m.destroy("physical", p.generation).is_err());
    }
    #[test]
    fn stale_generation_cannot_destroy_recreated_resource() {
        let mut m = DisplayMatrix::default();
        let a = m.register("a".into(), true, spec()).unwrap();
        m.destroy("a", a.generation).unwrap();
        let b = m.register("a".into(), true, spec()).unwrap();
        assert!(m.destroy("a", a.generation).is_err());
        m.assign("a", b.generation, "peer").unwrap();
        m.stream("a", b.generation, true).unwrap();
        assert!(m.destroy("a", b.generation).is_err());
        assert!(m.assign("a", b.generation, "other").is_err());
    }
}
