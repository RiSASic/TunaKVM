use crate::runtime::App;
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct EdgeOptions {
    peer_id: String,
    edge: String,
}
impl App {
    pub fn peer_edge(&self, peer: &str) -> String {
        let role = self.sharing.controller();
        if role.owner == peer { return role.edge; }
        self.peer_edges
            .lock()
            .unwrap()
            .get(peer)
            .cloned()
            .unwrap_or(self.config.edge.clone())
    }
    pub async fn set_peer_edge(self: &std::sync::Arc<Self>, params: Value) -> Result<Value> {
        let _transaction = self.topology_transaction.lock().await;
        let role = self.sharing.controller();
        if role.follows(&self.node_id) { bail!("请在操作主机上调整布局") }
        let primary = role.owner == self.node_id;
        let _: EdgeOptions = serde_json::from_value(params.clone())?;
        if self.takeover_active() {
            bail!("exit takeover before moving its display");
        }
        let peer = params["peer_id"].as_str().context("peer_id required")?;
        let edge = params["edge"].as_str().context("edge required")?;
        if !["left", "right", "top", "bottom"].contains(&edge) {
            bail!("invalid edge");
        }
        if primary {
            if !self.is_trusted_peer(peer) { bail!("请先配对目标电脑"); }
        } else {
            self.peer_connection(peer).context("topology peer must be online")?;
        }

        // Best-effort sync of the opposite return edge on the target peer.
        // In 3+ device topologies, the peer's opposite edge may already belong to a 3rd peer;
        // do not block local placement because Control::Focus dynamically carries return_edge.
        let mut remote_synced = true;
        let mut remote_conflict = false;
        if !primary && self.peer_capabilities(peer)?.platform != "android" {
            if let Err(err) = self
                .module_call(
                    peer,
                    "topology.peer_edge",
                    json!({"peer_id":self.node_id,"edge":opposite(edge)}),
                )
                .await
            {
                let msg = format!("{err:#}");
                if msg.contains("edge already assigned") {
                    remote_synced = false;
                    remote_conflict = true;
                } else {
                    return Err(err);
                }
            }
        }

        // Compute any local swap AND commit atomically under lock so concurrent remote updates cannot race.
        let swapped: Option<(String, String)> = {
            let mut edges = self.peer_edges.lock().unwrap();
            let mut next = edges.clone();
            let swap_entry = if let Some((other_id, _)) = edges.iter().find(|(id, e)| id.as_str() != peer && e.as_str() == edge) {
                let other_id = other_id.clone();
                let current_peer_edge = edges.get(peer).cloned().filter(|e| e != edge);
                let new_edge = current_peer_edge.unwrap_or_else(|| {
                    ["left", "right", "top", "bottom"]
                        .iter()
                        .find(|&&cand| {
                            cand != edge
                                && !edges
                                    .iter()
                                    .any(|(id, e)| id != &other_id && id != peer && e == cand)
                        })
                        .copied()
                        .unwrap_or_else(|| opposite(edge))
                        .to_string()
                });
                next.insert(other_id.clone(), new_edge.clone());
                Some((other_id, new_edge))
            } else {
                None
            };
            next.insert(peer.to_string(), edge.to_string());
            self.platform.set_edges(next.values().cloned().collect())?;
            *edges = next;
            swap_entry
        };

        // Followers always pull from an authenticated controller. The notification
        // contains no topology and cannot overwrite an independent peer's settings.
        if primary {
            remote_synced = self.peer_capabilities(peer).is_ok_and(|caps| caps.platform != "android")
                && self.module_call(peer, "controller.changed", json!({})).await.is_ok();
            if let Some((id, _)) = &swapped {
                if self.peer_capabilities(id).is_ok_and(|caps| caps.platform != "android") {
                    let _ = self.module_call(id, "controller.changed", json!({})).await;
                }
            }
        } else if let Some((ref other_id, ref other_edge)) = swapped {
            if self.peer_capabilities(other_id).is_ok_and(|caps| caps.platform != "android") {
                let _ = self
                    .module_call(
                        other_id,
                        "topology.peer_edge",
                        json!({"peer_id":self.node_id,"edge":opposite(other_edge)}),
                    )
                    .await;
            }
        }

        Ok(json!({
            "peer_id": peer,
            "edge": edge,
            "remote_synced": remote_synced,
            "remote_conflict": remote_conflict,
            "swapped": swapped.map(|(id, e)| json!({"peer_id": id, "edge": e})),
        }))
    }
    pub fn apply_peer_edge(&self, params: Value) -> Result<Value> {
        if self.takeover_active() {
            bail!("exit takeover before updating topology");
        }
        if !self.sharing.controller().owner.is_empty() {
            bail!("布局由操作主机管理");
        }
        let p: EdgeOptions = serde_json::from_value(params)?;
        if !["left", "right", "top", "bottom"].contains(&p.edge.as_str()) {
            bail!("invalid edge");
        }
        self.peer_connection(&p.peer_id)
            .context("topology peer must be online")?;
        let mut edges = self.peer_edges.lock().unwrap();
        if edges.iter().any(|(id, e)| id != &p.peer_id && e == &p.edge) {
            bail!("edge already assigned to another peer");
        }
        let mut next = edges.clone();
        next.insert(p.peer_id.clone(), p.edge.clone());
        self.platform.set_edges(next.values().cloned().collect())?;
        *edges = next;
        Ok(json!({"peer_id":p.peer_id,"edge":p.edge}))
    }
}
pub fn opposite(edge: &str) -> &str {
    match edge {
        "left" => "right",
        "right" => "left",
        "top" => "bottom",
        _ => "top",
    }
}
/// Map the travel fraction along the shared edge; entry uses the opposite side.
pub fn edge_point(r: [i32; 4], edge: &str, fraction: f64, enter: bool) -> (i32, i32) {
    let edge = if enter { opposite(edge) } else { edge };
    let f = fraction.clamp(0., 1.);
    let x = r[0] + ((r[2] - r[0] - 1) as f64 * f) as i32;
    let y = r[1] + ((r[3] - r[1] - 1) as f64 * f) as i32;
    inset(
        r,
        match edge {
            "left" => (r[0], y),
            "right" => (r[2] - 1, y),
            "top" => (x, r[1]),
            _ => (x, r[3] - 1),
        },
    )
}
pub fn inset(r: [i32; 4], (x, y): (i32, i32)) -> (i32, i32) {
    fn axis(v: i32, lo: i32, hi: i32) -> i32 {
        let pad = ((hi - lo - 1) / 2).min(8);
        v.clamp(lo + pad, hi - 1 - pad)
    }
    (axis(x, r[0], r[2]), axis(y, r[1], r[3]))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn return_uses_outer_edge_of_staggered_multi_monitor_desktop() {
        use tunakvm_platform::traits::Monitor;
        let make = |rect, primary| Monitor {
            name: String::new(),
            rect,
            physical: [1, 1],
            dpi: [96, 96],
            primary,
            refresh_hz: 60,
        };
        let screens = [
            make([0, 0, 2560, 1440], true),
            make([2560, 0, 4000, 2560], false),
        ];
        assert_eq!(
            desktop_edge_point(&screens, "right", 0.5).unwrap(),
            (3991, 1279)
        );
        assert_eq!(
            desktop_edge_point(&screens, "bottom", 0.).unwrap(),
            (2568, 2551)
        );
    }
    #[test]
    fn maps_all_four_edges_including_negative_coordinates() {
        let r = [-1920, -1080, 0, 0];
        assert_eq!(edge_point(r, "left", 0.5, true), (-9, -541));
        assert_eq!(edge_point(r, "right", 0.5, true), (-1912, -541));
        assert_eq!(edge_point(r, "top", 0., true), (-1912, -9));
        assert_eq!(edge_point(r, "bottom", 1., true), (-9, -1072));
    }
}

/// Return focus to an exposed monitor edge, including staggered and multi-monitor desktops.
pub fn desktop_edge_point(
    monitors: &[tunakvm_platform::traits::Monitor],
    edge: &str,
    fraction: f64,
) -> Result<(i32, i32)> {
    let left = monitors
        .iter()
        .map(|m| m.rect[0])
        .min()
        .context("desktop empty")?;
    let top = monitors.iter().map(|m| m.rect[1]).min().unwrap();
    let right = monitors.iter().map(|m| m.rect[2]).max().unwrap();
    let bottom = monitors.iter().map(|m| m.rect[3]).max().unwrap();
    let horizontal = matches!(edge, "top" | "bottom");
    let (start, end) = if horizontal {
        (left, right)
    } else {
        (top, bottom)
    };
    let coordinate = start + ((end - start - 1) as f64 * fraction.clamp(0., 1.)) as i32;
    let index = if horizontal { 0 } else { 1 };
    let m = monitors
        .iter()
        .filter(|m| match edge {
            "left" => m.rect[0] == left,
            "right" => m.rect[2] == right,
            "top" => m.rect[1] == top,
            _ => m.rect[3] == bottom,
        })
        .min_by_key(|m| {
            let lo = m.rect[index];
            let hi = m.rect[index + 2] - 1;
            if coordinate < lo {
                lo - coordinate
            } else if coordinate > hi {
                coordinate - hi
            } else {
                0
            }
        })
        .context("no exposed monitor")?;
    let local_fraction =
        (coordinate - m.rect[index]) as f64 / (m.rect[index + 2] - m.rect[index] - 1).max(1) as f64;
    Ok(edge_point(m.rect, edge, local_fraction, false))
}
