use crate::runtime::App;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, OnceLock},
};
use tokio::io::AsyncWriteExt;
use tunakvm_platform::services::*;
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Lease {
    pub owner: String,
    pub bus_id: String,
    pub state: String,
}
struct Imported {
    owner: String,
    port: u32,
    instance_id: String,
    tunnel: tokio::task::JoinHandle<()>,
}
pub struct UsbState {
    pub(crate) serial: Arc<Mutex<super::serial::Serial>>,
    pub tunnels: Arc<tokio::sync::Semaphore>,
    pub service: OnceLock<Arc<dyn UsbService>>,
    pub permissions: Mutex<BTreeMap<String, bool>>,
    pub leases: Mutex<BTreeMap<String, Lease>>,
    imports: Mutex<BTreeMap<String, Imported>>,
    pub transaction: tokio::sync::Mutex<()>,
    pub(crate) import_transaction: tokio::sync::Mutex<()>,
}
impl Default for UsbState {
    fn default() -> Self {
        Self {
            serial: Default::default(),
            tunnels: Arc::new(tokio::sync::Semaphore::new(4)),
            service: OnceLock::new(),
            permissions: Mutex::new(BTreeMap::new()),
            leases: Mutex::new(BTreeMap::new()),
            imports: Mutex::new(BTreeMap::new()),
            transaction: tokio::sync::Mutex::new(()),
            import_transaction: tokio::sync::Mutex::new(()),
        }
    }
}
impl UsbState {
    pub fn load(&self, path: &std::path::Path) -> Result<()> {
        if path.exists() {
            *self.permissions.lock().unwrap() = serde_json::from_slice(&std::fs::read(path)?)?;
        }
        Ok(())
    }
    pub fn status(&self) -> Value {
        json!({"authorizations":*self.permissions.lock().unwrap(),"leases":*self.leases.lock().unwrap(),"imports":self.imports.lock().unwrap().iter().map(|(id,v)|json!({"fingerprint":id,"owner":v.owner,"port":v.port,"instance_id":v.instance_id})).collect::<Vec<_>>()})
    }
    pub async fn execute(&self, o: UsbOperation) -> Result<Value> {
        let service = self.service.get().context("USB service disabled")?.clone();
        tokio::task::spawn_blocking(move || service.execute(o)).await?
    }
    pub async fn devices(&self) -> Result<Vec<UsbDevice>> {
        let service = self.service.get().context("USB service disabled")?.clone();
        tokio::task::spawn_blocking(move || service.devices()).await?
    }
}
impl App {
    pub async fn usb_rpc(self: &Arc<Self>, method: &str, p: Value) -> Result<Value> {
        if method.starts_with("usb.serial.") {return self.serial_rpc(method,p);}
        match method {
            "usb.status" => Ok(self.usb.status()),
            "usb.list" => {
                #[derive(Deserialize, Default)]
                #[serde(default, deny_unknown_fields)]
                struct List {
                    include_system: bool,
                }
                let options: List = serde_json::from_value(p)?;
                #[cfg(unix)]
                if self.usb.service.get().is_none() {
                    let ports = self.serial_rpc("usb.serial.ports", json!({}))?;
                    return Ok(json!({"devices":[],"state":self.usb.status(),
                        "environment":{"usb_ip":false,"serial_ports":ports,"serial_bridge":true}}));
                }
                let devices: Vec<_> = self
                    .usb
                    .devices()
                    .await?
                    .into_iter()
                    .filter(|d| {
                        options.include_system
                            || (d.category.shareable() && d.protected_reason.is_none())
                    })
                    .collect();
                Ok(
                    json!({"devices":devices,"state":self.usb.status(),"environment":self.usb.execute(UsbOperation::Readiness).await?}),
                )
            }
            "usb.authorize" => {
                let id = p["fingerprint"].as_str().context("fingerprint required")?;
                let allow = p["allow"].as_bool().context("allow bool required")?;
                let d = self
                    .usb
                    .devices()
                    .await?
                    .into_iter()
                    .find(|d| d.fingerprint == id)
                    .context("USB device not present")?;
                if allow {
                    if let Some(reason) = d.protected_reason {
                        bail!("protected USB device: {reason}")
                    };
                }
                if !allow && self.usb.leases.lock().unwrap().contains_key(id) {
                    self.usb_assign(id,"local").await.context("请安全归还外设后再撤权")?;
                }
                let _guard = self.usb.transaction.lock().await;
                anyhow::ensure!(allow || !self.usb.leases.lock().unwrap().contains_key(id),"请先归还外设");
                let mut permissions = self.usb.permissions.lock().unwrap();
                let mut next = permissions.clone();
                next.insert(id.into(), allow);
                let file = self.config.identity_dir.join("usb_authorizations.json");
                let tmp = file.with_extension("json.new");
                std::fs::write(&tmp, serde_json::to_vec_pretty(&next)?)?;
                std::fs::rename(tmp, file)?;
                *permissions = next;
                Ok(json!({"fingerprint":id,"authorized":allow}))
            }
            "usb.assign" => {
                self.usb_assign(
                    p["fingerprint"].as_str().context("fingerprint required")?,
                    p["target"].as_str().context("target required")?,
                )
                .await?;
                Ok(self.usb.status())
            }
            "usb.import" => self.usb_import(p).await,
            "usb.release-import" => {
                let id = p["fingerprint"].as_str().context("fingerprint required")?;
                self.usb_release_import(id).await?;
                Ok(json!({"released":true}))
            }
            _ => bail!("unknown USB method"),
        }
    }
    pub async fn usb_assign(self: &Arc<Self>, id: &str, target: &str) -> Result<()> {
        let target = if target == self.node_id {
            "local"
        } else {
            target
        };
        let _transaction = self.usb.transaction.lock().await;
        anyhow::ensure!(target=="local" || self.sharing.allows(target,"usb"), "USB disabled locally");
        let old = self.usb.leases.lock().unwrap().get(id).cloned();
        if old
            .as_ref()
            .is_some_and(|l| l.owner == target && l.state == "active")
        {
            return Ok(());
        };
        if let Some(old) = old {
            self.module_call(&old.owner, "usb.release-import", json!({"fingerprint":id}))
                .await
                .context("current holder refused safe eject; lease unchanged")?;
            if let Some(lease) = self.usb.leases.lock().unwrap().get_mut(id) {
                lease.state = "releasing".into();
            }
            self.usb
                .execute(UsbOperation::Unbind {
                    fingerprint: id.into(),
                })
                .await?;
            self.usb.leases.lock().unwrap().remove(id);
        }
        if target == "local" {
            return Ok(());
        };
        self.peer_connection(target)?;
        if self.usb.permissions.lock().unwrap().get(id) != Some(&true) {
            bail!("USB device not authorized; default deny")
        };
        let device = self
            .usb
            .devices()
            .await?
            .into_iter()
            .find(|d| d.fingerprint == id)
            .context("USB device not present")?;
        if let Some(reason) = &device.protected_reason {
            bail!("protected USB device: {reason}")
        };
        let result = self
            .usb
            .execute(UsbOperation::Bind {
                fingerprint: id.into(),
            })
            .await?;
        let bus = result["bus_id"]
            .as_str()
            .context("helper did not return USB bus")?
            .to_owned();
        self.usb.leases.lock().unwrap().insert(
            id.into(),
            Lease {
                owner: target.into(),
                bus_id: bus.clone(),
                state: "preparing".into(),
            },
        );
        match self
            .module_call(
                target,
                "usb.import",
                json!({"fingerprint":id,"owner":self.node_id,"bus_id":bus,"device":device}),
            )
            .await
        {
            Ok(_) => {
                self.usb
                    .execute(UsbOperation::CommitExport {
                        fingerprint: id.into(),
                    })
                    .await?;
                self.usb
                    .leases
                    .lock()
                    .unwrap()
                    .get_mut(id)
                    .context("lease disappeared")?
                    .state = "active".into();
                Ok(())
            }
            Err(e) => {
                let cleanup = self
                    .usb
                    .execute(UsbOperation::Unbind {
                        fingerprint: id.into(),
                    })
                    .await;
                if cleanup.is_ok() {
                    self.usb.leases.lock().unwrap().remove(id);
                } else if let Some(l) = self.usb.leases.lock().unwrap().get_mut(id) {
                    l.state = "cleanup_failed".into()
                };
                bail!("USB import failed: {e:#}; export cleanup: {cleanup:?}")
            }
        }
    }
    async fn usb_import(self: &Arc<Self>, p: Value) -> Result<Value> {
        let _transaction = self.usb.import_transaction.lock().await;
        let id = p["fingerprint"]
            .as_str()
            .context("fingerprint required")?
            .to_owned();
        let owner = p["owner"].as_str().context("owner required")?.to_owned();
        anyhow::ensure!(self.sharing.allows(&owner,"usb"), "USB disabled locally");
        if self.usb.imports.lock().unwrap().contains_key(&id) {
            bail!("USB already imported")
        };
        let connection = self.peer_connection(&owner)?;
        let bus_id = p["bus_id"].as_str().context("bus required")?.to_owned();
        let device: UsbDevice = serde_json::from_value(p["device"].clone())?;
        if device.fingerprint != id || device.protected_reason.is_some() {
            bail!("invalid/protected USB import identity")
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let fingerprint = id.clone();
        let tunnel = tokio::spawn(async move {
            while let Ok((mut tcp, _)) = listener.accept().await {
                let connection = connection.clone();
                let id = fingerprint.clone();
                tokio::spawn(async move {
                    let r:Result<()>=async{let(mut tx,mut rx)=connection.open_bi().await?;tx.set_priority(100)?;tunakvm_protocol::transport::write_frame(&mut tx,&json!({"channel":"usb","fingerprint":id})).await?;let(mut read,mut write)=tcp.split();tokio::select!{r=tokio::io::copy(&mut read,&mut tx)=>{r?;},r=tokio::io::copy(&mut rx,&mut write)=>{r?;}}Ok(())}.await;
                    if let Err(e) = r {
                        tracing::warn!(event="usb_tunnel_client",error=%e);
                    }
                });
            }
        });
        match self
            .usb
            .execute(UsbOperation::Attach {
                port,
                bus_id,
                device,
            })
            .await
        {
            Ok(v) => {
                let port = v["port"].as_u64().context("import port missing")? as u32;
                let instance_id = v["instance_id"]
                    .as_str()
                    .context("import identity missing")?
                    .to_owned();
                self.usb.imports.lock().unwrap().insert(
                    id,
                    Imported {
                        owner,
                        port,
                        instance_id,
                        tunnel,
                    },
                );
                Ok(v)
            }
            Err(e) => {
                tunnel.abort();
                Err(e)
            }
        }
    }
    pub async fn usb_release_import(&self, id: &str) -> Result<()> {
        let item = self
            .usb
            .imports
            .lock()
            .unwrap()
            .get(id)
            .map(|i| (i.port, i.instance_id.clone()));
        let Some((port, instance_id)) = item else {
            return Ok(());
        };
        self.usb
            .execute(UsbOperation::Detach { port, instance_id })
            .await?;
        if let Some(item) = self.usb.imports.lock().unwrap().remove(id) {
            item.tunnel.abort();
        }
        Ok(())
    }
    pub async fn serve_usb_tunnel(
        &self,
        peer: &str,
        id: &str,
        mut tx: quinn::SendStream,
        mut rx: quinn::RecvStream,
    ) -> Result<()> {
        let lease = self
            .usb
            .leases
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .context("USB device has no lease")?;
        if lease.owner != peer || !["active", "preparing"].contains(&lease.state.as_str()) {
            bail!("USB tunnel lease denied")
        };
        tx.set_priority(100)?;
        let mut header = [0u8; 40];
        tokio::time::timeout(
            std::time::Duration::from_secs(2),
            rx.read_exact(&mut header),
        )
        .await??;
        // USB/IP OP_REQ_IMPORT only. Prevent a leased tunnel from reaching other bus IDs or DEVLIST.
        if header[..8] != [1, 17, 128, 3, 0, 0, 0, 0] {
            bail!("unsupported USB/IP operation")
        };
        let end = header[8..].iter().position(|x| *x == 0).unwrap_or(32);
        if std::str::from_utf8(&header[8..8 + end])? != lease.bus_id {
            bail!("USB/IP bus does not match lease")
        };
        self.usb
            .execute(UsbOperation::BeginImport {
                fingerprint: id.into(),
            })
            .await?;
        let mut tcp = tokio::net::TcpStream::connect("127.0.0.1:3240").await?;
        tcp.write_all(&header).await?;
        let (mut read, mut write) = tcp.split();
        tokio::select! {r=tokio::io::copy(&mut rx,&mut write)=>{r?;},r=tokio::io::copy(&mut read,&mut tx)=>{r?;}}
        Ok(())
    }
    pub(crate) fn check_usb_rules(&self, rules:&crate::modules::sharing::Rules) -> Result<()> {
        anyhow::ensure!(self.usb.leases.lock().unwrap().values().all(|l| rules.allows(&l.owner,"usb"))
            && self.usb.imports.lock().unwrap().values().all(|i|rules.allows(&i.owner,"usb")),
            "仍有外设在使用，需先安全归还，权限未更改");
        Ok(())
    }

    pub async fn usb_shutdown(self: &Arc<Self>) -> Result<()> {
        let ids: Vec<_> = self.usb.leases.lock().unwrap().keys().cloned().collect();
        let mut errors = vec![];
        for id in ids {
            if let Err(e) = self.usb_assign(&id, "local").await {
                errors.push(e.to_string())
            }
        }
        let ids: Vec<_> = self.usb.imports.lock().unwrap().keys().cloned().collect();
        for id in ids {
            if let Err(e) = self.usb_release_import(&id).await {
                errors.push(e.to_string())
            }
        }
        if let Err(e) = self.usb.execute(UsbOperation::Shutdown).await {
            errors.push(e.to_string());
        }
        if !errors.is_empty() {
            bail!("USB shutdown refused unsafe detach: {}", errors.join("; "))
        };
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unknown_devices_start_denied() {
        let s = UsbState::default();
        assert_ne!(s.permissions.lock().unwrap().get("unknown"), Some(&true));
        assert!(s.leases.lock().unwrap().is_empty());
    }
}
impl App {
    pub async fn usb_reconcile(self: &Arc<Self>) {
        let leases = self.usb.leases.lock().unwrap().clone();
        for (id, lease) in leases {
            if ["disconnected", "device_missing"].contains(&lease.state.as_str())
                && self.peer_connection(&lease.owner).is_ok()
            {
                match self.usb_assign(&id, &lease.owner).await {
                    Ok(()) => tracing::info!(event = "usb_lease_restored", fingerprint = id),
                    Err(e) => tracing::warn!(event="usb_restore_deferred",fingerprint=id,error=%e),
                }
            }
        }
    }
}
