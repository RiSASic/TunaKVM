//! Serialized scene transactions with explicit, observable rollback failures.
use crate::runtime::App;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, OnceLock},
};
use tunakvm_platform::services::*;
fn yes() -> bool {
    true
}
fn local() -> String {
    "local".into()
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DisplayAction {
    #[serde(default = "local")]
    pub node: String,
    pub monitor: String,
    pub input: Option<u32>,
    pub brightness: Option<u32>,
    pub power: Option<u32>,
    pub rollback_input: Option<u32>,
    pub rollback_brightness: Option<u32>,
    pub rollback_power: Option<u32>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AudioAction {
    #[serde(default = "local")]
    pub node: String,
    pub route: String,
    #[serde(default)]
    pub peers: BTreeMap<String, PeerAudio>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsbAction {
    #[serde(default = "local")]
    pub node: String,
    pub fingerprint: String,
    pub target: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsbTrigger {
    pub fingerprint: String,
    pub connected: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scene {
    #[serde(default = "yes")]
    pub rollback: bool,
    pub input: Option<String>,
    #[serde(default)]
    pub display: Vec<DisplayAction>,
    #[serde(default)]
    pub audio: Vec<AudioAction>,
    #[serde(default)]
    pub usb: Vec<UsbAction>,
    pub hotkey: Option<SceneHotkey>,
    pub usb_trigger: Option<UsbTrigger>,
}
pub struct SceneState {
    pub display: OnceLock<Arc<dyn DisplayService>>,
    pub transaction: tokio::sync::Mutex<()>,
    pub active: Mutex<Option<String>>,
    pub last: Mutex<Value>,
}
impl Default for SceneState {
    fn default() -> Self {
        Self {
            display: OnceLock::new(),
            transaction: tokio::sync::Mutex::new(()),
            active: Mutex::new(None),
            last: Mutex::new(Value::Null),
        }
    }
}
#[derive(Debug, Clone)]
enum Action {
    Input(String),
    Rpc {
        node: String,
        method: String,
        params: Value,
    },
    Usb {
        node: String,
        fingerprint: String,
        target: String,
    },
}
#[derive(Debug, Clone)]
struct Step {
    apply: Action,
    undo: Action,
}
impl App {
    async fn scene_action(self: &Arc<Self>, action: Action) -> Result<Value> {
        match action {
            Action::Input(target) => {
                self.switch(&target)?;
                Ok(json!({"focus":target}))
            }
            Action::Usb {
                node,
                fingerprint,
                target,
            } => {
                if node == "local" || node == self.node_id {
                    self.usb_assign(&fingerprint, &target).await?;
                    Ok(self.usb.status())
                } else {
                    self.module_call(
                        &node,
                        "usb.assign",
                        json!({"fingerprint":fingerprint,"target":target}),
                    )
                    .await
                }
            }
            Action::Rpc {
                node,
                method,
                params,
            } => {
                if node == "local" || node == self.node_id {
                    self.rpc(&method, params).await
                } else {
                    self.module_call(&node, &method, params).await
                }
            }
        }
    }
    async fn scene_query(self: &Arc<Self>, node: &str, method: &str, p: Value) -> Result<Value> {
        if node == "local" || node == self.node_id {
            self.rpc(method, p).await
        } else {
            self.module_call(node, method, p).await
        }
    }
    pub async fn scene_apply(self: &Arc<Self>, name: &str) -> Result<Value> {
        let _transaction = self.scene.transaction.lock().await;
        let scene = self
            .config
            .scenes
            .get(name)
            .context("unknown scene")?
            .clone();
        let old_active = self.scene.active.lock().unwrap().clone();
        let mut steps = vec![];
        if let Some(target) = scene.input {
            steps.push(Step {
                apply: Action::Input(target),
                undo: Action::Input(self.focus_target()),
            });
        }
        for d in scene.display {
            for (code, value, explicit) in [
                (0x60, d.input, d.rollback_input),
                (0x10, d.brightness, d.rollback_brightness),
                (0xd6, d.power, d.rollback_power),
            ] {
                if let Some(value) = value {
                    if code == 0x10 && value > 100 {
                        bail!("scene brightness outside 0..100")
                    };
                    let old = if scene.rollback {
                        match explicit {
                            Some(v) => v,
                            None => {
                                let read=self.scene_query(&d.node,"display.read",json!({"monitor":d.monitor,"code":code})).await.context("cannot snapshot monitor; supply rollback value for write-only hardware")?;
                                let old =
                                    read["current"].as_u64().context("VCP snapshot missing")?
                                        as u32;
                                if code == 0x60 && old == 0 {
                                    bail!("input readback 0x00 is not a rollback snapshot; configure rollback_input")
                                };
                                old
                            }
                        }
                    } else {
                        value
                    };
                    steps.push(Step {
                        apply: Action::Rpc {
                            node: d.node.clone(),
                            method: "display.set-vcp".into(),
                            params: json!({"monitor":d.monitor,"code":code,"value":value}),
                        },
                        undo: Action::Rpc {
                            node: d.node.clone(),
                            method: "display.set-vcp".into(),
                            params: json!({"monitor":d.monitor,"code":code,"value":old}),
                        },
                    });
                }
            }
        }
        for a in scene.audio {
            let status = self.scene_query(&a.node, "audio.status", json!({})).await?;
            let old = status["settings"].clone();
            let mut new: AudioSettings = serde_json::from_value(old.clone())?;
            new.receive_enabled = a.route != "local";
            new.route = a.route;
            new.peers.extend(a.peers);
            steps.push(Step {
                apply: Action::Rpc {
                    node: a.node.clone(),
                    method: "audio.configure".into(),
                    params: json!(new),
                },
                undo: Action::Rpc {
                    node: a.node,
                    method: "audio.configure".into(),
                    params: old,
                },
            });
        }
        for u in scene.usb {
            if u.target == "keep" {
                continue;
            };
            let state = self.scene_query(&u.node, "usb.status", json!({})).await?;
            let old = state["leases"][&u.fingerprint]["owner"]
                .as_str()
                .unwrap_or("local")
                .to_owned();
            let target = if u.node != "local" && u.node != self.node_id && u.target == "local" {
                self.node_id.clone()
            } else {
                u.target
            };
            steps.push(Step {
                apply: Action::Usb {
                    node: u.node.clone(),
                    fingerprint: u.fingerprint.clone(),
                    target,
                },
                undo: Action::Usb {
                    node: u.node,
                    fingerprint: u.fingerprint,
                    target: old,
                },
            });
        }
        let mut undo = vec![];
        let mut completed = vec![];
        for step in steps {
            // Include a possibly partially applied hardware action in recovery attempts.
            undo.push(step.undo);
            match self.scene_action(step.apply.clone()).await {
                Ok(value) => {
                    completed.push(json!({"action":format!("{:?}",step.apply),"result":value}))
                }
                Err(error) => {
                    let mut rollback_errors = vec![];
                    if scene.rollback {
                        for action in undo.into_iter().rev() {
                            if let Err(e) = self.scene_action(action.clone()).await {
                                rollback_errors.push(
                                    json!({"action":format!("{action:?}"),"error":e.to_string()}),
                                );
                            }
                        }
                    }
                    let report = json!({"scene":name,"applied":false,"error":format!("{error:#}"),"completed":completed,"rollback_requested":scene.rollback,"rollback_succeeded":scene.rollback&&rollback_errors.is_empty(),"rollback_errors":rollback_errors});
                    *self.scene.last.lock().unwrap() = report.clone();
                    *self.scene.active.lock().unwrap() =
                        if scene.rollback && rollback_errors.is_empty() {
                            old_active
                        } else {
                            None
                        };
                    bail!("scene transaction failed: {report}")
                }
            }
        }
        *self.scene.active.lock().unwrap() = Some(name.into());
        let report = json!({"scene":name,"applied":true,"completed":completed});
        *self.scene.last.lock().unwrap() = report.clone();
        Ok(report)
    }
    pub fn scene_status(&self) -> Value {
        json!({"active":*self.scene.active.lock().unwrap(),"last_transaction":*self.scene.last.lock().unwrap()})
    }
    pub async fn usb_device_events(self: Arc<Self>, mut rx: tokio::sync::mpsc::Receiver<()>) {
        let mut previous = std::collections::BTreeSet::new();
        if let Ok(devices) = self.usb.devices().await {
            previous.extend(devices.into_iter().map(|d| d.fingerprint));
        }
        while rx.recv().await.is_some() {
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            while rx.try_recv().is_ok() {}
            let Ok(devices) = self.usb.devices().await else {
                continue;
            };
            let current: std::collections::BTreeSet<_> =
                devices.into_iter().map(|d| d.fingerprint).collect();
            for (name, scene) in &self.config.scenes {
                if let Some(t) = &scene.usb_trigger {
                    if current.contains(&t.fingerprint) == t.connected
                        && previous.contains(&t.fingerprint) != t.connected
                    {
                        if let Err(e) = self.scene_apply(name).await {
                            tracing::warn!(event="usb_scene_trigger",scene=name,error=%e);
                        }
                    }
                }
            }
            previous = current;
            self.usb_reconcile().await;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_unknown_scene_fields() {
        assert!(toml::from_str::<Scene>("rollback=true\nunsafe_force=true").is_err());
    }
    #[test]
    fn parses_nested_transaction_configuration() {
        let scene:Scene=toml::from_str("rollback=true\ninput='local'\n[[usb]]\nfingerprint='id'\ntarget='keep'\n[[audio]]\nroute='mix'").unwrap();
        assert!(scene.rollback);
        assert_eq!(scene.usb[0].target, "keep");
        assert_eq!(scene.audio[0].node, "local");
    }
}
