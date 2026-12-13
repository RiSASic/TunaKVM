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
        self.peer_edges
            .lock()
            .unwrap()
            .get(peer)
            .cloned()
            .unwrap_or(self.config.edge.clone())
    }
    pub async fn set_peer_edge(self: &std::sync::Arc<Self>, params: Value) -> Result<Value> {
        let _transaction = self.topology_transaction.lock().await;
        let _: EdgeOptions = serde_json::from_value(params.clone())?;
        if self.takeover_active() {
            bail!("exit takeover before moving its display");
        }
        let peer = params["peer_id"].as_str().context("peer_id required")?;
        let edge = params["edge"].as_str().context("edge required")?;
        if !["left", "right", "top", "bottom"].contains(&edge) {
            bail!("invalid edge");
        }
        // Validate local conflicts before changing the remote return edge.
        if self
            .peer_edges
            .lock()
            .unwrap()
            .iter()
            .any(|(id, e)| id != peer && e == edge)
        {
            bail!("edge already assigned");
        }
        self.module_call(
            peer,
            "topology.peer_edge",
            json!({"peer_id":self.node_id,"edge":opposite(edge)}),
        )
        .await?;
        self.apply_peer_edge(params)
    }
    pub fn apply_peer_edge(&self, params: Value) -> Result<Value> {
        if self.takeover_active() {
            bail!("exit takeover before updating topology");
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
