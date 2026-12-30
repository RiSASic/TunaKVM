//! Local opt-in is the only way to delegate. A remote request can narrow
//! sharing but cannot select a controller or replace the local deny lists.
use super::*;
use crate::modules::mode::opposite;
use crate::modules::sharing::{Delegation, Limits};

impl App {
    fn require_desktop(&self, peer: &str) -> Result<()> {
        anyhow::ensure!(
            self.is_trusted_peer(peer)
                && matches!(
                    self.peer_capabilities(peer)?.platform.as_str(),
                    "windows" | "macos" | "linux"
                ),
            "请选择在线且已配对的电脑"
        );
        Ok(())
    }

    pub(super) fn controller_layout(&self, peer: &str) -> Result<Value> {
        self.require_desktop(peer)?;
        anyhow::ensure!(
            self.sharing.controller().owner == self.node_id,
            "对方尚未设为操作主机"
        );
        Ok(json!({"edge":opposite(&self.peer_edge(peer))}))
    }

    // Selecting a follower and refreshing its layout use the same transaction.
    // No layout received from a third party is ever applied.
    pub(super) async fn select_controller(&self, owner: String, refresh: bool) -> Result<Value> {
        let _tx = self.topology_transaction.lock().await;
        let current = self.sharing.controller();
        if refresh && current.owner != owner {
            bail!("操作主机已变更")
        }
        let mut next = if current.owner == owner {
            current
        } else {
            Delegation {
                owner: owner.clone(),
                ..Default::default()
            }
        };
        if next.follows(&self.node_id) {
            self.require_desktop(&owner)?;
            let layout = self
                .module_call(&owner, "controller.layout", json!({}))
                .await?;
            let edge = layout["edge"].as_str().context("操作主机布局无效")?;
            anyhow::ensure!(
                matches!(edge, "left" | "right" | "top" | "bottom"),
                "invalid side"
            );
            next.edge = edge.into();
        }
        let mut s = self.state.lock().unwrap();
        if !refresh
            && (s.focus.is_some()
                || s.pending_focus.is_some()
                || s.peers.values().any(|p| p.receive_epoch.is_some()))
        {
            self.release_locked(&mut s, "controller_changed", true)?;
        }
        self.sharing
            .save_controller(&self.config.identity_dir, &next)?;
        self.update_routes(&s);
        if !self.takeover_active() && !s.peers.values().any(|p| p.receive_epoch.is_some()) {
            self.restore_desktop_edges()?;
        }
        Ok(json!(next))
    }

    pub(super) fn refresh_controller(self: &Arc<Self>, peer: &str) {
        if self.sharing.controller().owner != peer {
            return;
        }
        let app = self.clone();
        let owner = peer.to_owned();
        tokio::spawn(async move {
            if let Err(e) = app.select_controller(owner, true).await {
                tracing::warn!(event="controller_sync_failed", error=%e);
            }
        });
    }

    pub(super) async fn delegated_policy(&self, peer: &str, params: Value) -> Result<Value> {
        let _tx = self.topology_transaction.lock().await;
        self.require_desktop(peer)?;
        let mut next = self.sharing.controller();
        anyhow::ensure!(next.owner == peer, "对方尚未授权本机为操作主机");
        if let Some(value) = params.get("limits") {
            let limits: Limits = serde_json::from_value(value.clone())?;
            let _export = self.usb.transaction.lock().await;
            let _import = self.usb.import_transaction.lock().await;
            if !limits.usb {
                self.check_usb_rules(&limits.rules())?;
            }
            next.limits = limits;
            self.sharing
                .save_controller(&self.config.identity_dir, &next)?;
            let mut s = self.state.lock().unwrap();
            self.update_routes(&s);
            if !next.limits.input && s.peers.keys().any(|id| s.owns_input(id)) {
                self.release_locked(&mut s, "controller_revoked", true)?;
            }
        }
        Ok(json!({"limits":next.limits, "effective":{
            "input":self.server_allows(peer,"allow_input"),
            "clipboard":self.server_allows(peer,"allow_file"),
            "audio":self.server_allows(peer,"allow_audio"),
            "usb":self.sharing.allows(peer,"usb") && self.server_allows(peer,"local_only")
        }}))
    }

    pub(super) async fn manage_peer(&self, params: Value) -> Result<Value> {
        let peer = params["peer"].as_str().context("请选择受管电脑")?;
        self.require_desktop(peer)?;
        anyhow::ensure!(
            self.sharing.controller().owner == self.node_id,
            "请先将本机设为操作主机"
        );
        let request = match params.get("limits") {
            Some(value) => json!({"limits":serde_json::from_value::<Limits>(value.clone())?}),
            None => json!({}),
        };
        self.module_call(peer, "controller.policy", request).await
    }
}
