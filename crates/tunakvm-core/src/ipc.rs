use crate::runtime::App;
use anyhow::Result;
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};
use tunakvm_platform::traits::*;
use tunakvm_protocol::transport::{read_frame, write_frame};
pub async fn serve<L: LocalListener>(mut listener: L, app: Arc<App>) -> Result<()> {
    let mut stop = app.shutdown.subscribe();
    let permits = Arc::new(tokio::sync::Semaphore::new(16));
    loop {
        let io = tokio::select! {r=listener.accept()=>r?,_=stop.changed()=>break};
        let Ok(permit) = permits.clone().try_acquire_owned() else {
            continue;
        };
        let a = app.clone();
        tokio::spawn(async move {
            let _permit = permit;
            match tokio::time::timeout(Duration::from_secs(30), request(io, a)).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => tracing::debug!(event="ipc_error",error=%e),
                Err(e) => tracing::warn!(event="ipc_deadline",error=%e),
            }
        });
    }
    Ok(())
}
fn error(id: Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}
fn valid_request(v: &Value) -> bool {
    v.is_object()
        && v["jsonrpc"] == "2.0"
        && v["method"].is_string()
        && !v
            .get("id")
            .is_some_and(|x| !x.is_null() && !x.is_number() && !x.is_string())
        && !v
            .get("params")
            .is_some_and(|x| !x.is_object() && !x.is_array())
}
pub(crate) async fn dispatch(v: Value, app: &Arc<App>) -> Option<Value> {
    if !valid_request(&v) {
        return Some(error(Value::Null, -32600, "Invalid Request"));
    }
    let id = v.get("id").cloned();
    let method = v["method"].as_str().unwrap_or_default();
    let known = matches!(
        method,
        "permissions.get"
            | "keyboard.mapping.get"
            | "keyboard.mapping.set"
            | "discovery.list"
            | "discovery.diagnose"
            | "group.status"
            | "group.server.join" | "group.server.status" | "group.server.disconnect"
            | "group.request_join"
            | "group.approve_join"
            | "group.rotate_key"
            | "group.create"
            | "group.invite"
            | "group.import_roster"
            | "group.remove_member"
            | "group.set_permissions"
            | "group.leave"
            | "group.sync"
            | "capabilities.get"
            | "status"
            | "node.status"
            | "input.set_auto_edge"
            | "mode.get"
            | "mode.set"
            | "video.status"
            | "topology"
            | "topology.set_peer_edge"
            | "topology.set_entry_monitor"
            | "switch"
            | "release"
            | "sharing.init" | "sharing.set"
            | "controller.select" | "controller.manage"
            | "camera.take"
            | "clipboard.status"
            | "clipboard.resume"
            | "clipboard.cancel"
            | "clipboard.clear-cache"
    ) || matches!(
        method,
        "display.enumerate"
            | "display.create"
            | "display.assign"
            | "display.resize"
            | "display.destroy"
            | "display.stream.start"
            | "display.stream.stop"
            | "display.list"
            | "display.read"
            | "display.probe"
            | "display.set-input"
            | "display.set-brightness"
            | "display.set-vcp"
            | "scene.list"
            | "scene.status"
            | "scene.apply"
    ) || matches!(
        method,
        "usb.serial.ports" | "usb.serial.share" | "usb.serial.connect" | "usb.serial.write" | "usb.serial.status" | "usb.serial.stop" | "usb.list" | "usb.status" | "usb.authorize" | "usb.assign"
    ) || matches!(
        method,
        "audio.list-devices"
            | "audio.status"
            | "audio.set_transceiver"
            | "audio.route"
            | "audio.configure"
            | "audio.set-peer"
    ) || (app.test_rpc
        && matches!(
            method,
            "inject-test"
                | "cursor"
                | "emergency"
                | "stop"
                | "test-hotkey"
                | "test-heartbeat-pause"
        ));
    if !known {
        return id.map(|id| error(id, -32601, "Method not found or disabled"));
    }
    let params = v.get("params").cloned().unwrap_or(json!({}));
    if !params.is_object() || (method == "switch" && !params["target"].is_string()) {
        return id.map(|id| {
            error(
                id,
                -32602,
                "Invalid params: expected method parameter object",
            )
        });
    }
    let result = if matches!(method, "audio.set_transceiver" | "audio.configure" | "audio.route" | "audio.set-peer") {
        let app = app.clone();
        let name = method.to_owned();
        tokio::task::spawn_blocking(move || app.audio_request(&name, params, true))
            .await.unwrap_or_else(|err| Err(err.into()))
    } else if method == "group.request_join" && params["admin_device_id"].is_string() {
        // Only local IPC may choose a destination. Remote requests terminate here.
        let admin = params["admin_device_id"].as_str().unwrap().to_owned();
        if admin == app.node_id {
            app.rpc(method, params).await
        } else if params["device_id"] == app.node_id {
            app.module_call(&admin, method, params).await
        } else {
            Err(anyhow::anyhow!("join identity mismatch"))
        }
    } else {
        app.rpc(method, params).await
    };
    id.map(|id| match result {
        Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
        Err(e) => {
            tracing::warn!(event="rpc_method_failed",method,error=%format!("{e:#}"));
            error(id, -32000, &format!("{e:#}"))
        }
    })
}
async fn request(mut io: Box<dyn LocalIo>, app: Arc<App>) -> Result<()> {
    let raw: Value = match read_frame(&mut io).await {
        Ok(v) => v,
        Err(e) => {
            write_frame(&mut io, &error(Value::Null, -32700, "Parse error")).await?;
            return Err(e);
        }
    };
    // Strictly local, never forwarded through the peer RPC dispatcher.
    if valid_request(&raw) && raw["method"] == "daemon.shutdown"
        && !raw["id"].is_null() && raw["params"] == json!({}) {
        app.shutdown.send_replace(true);
        write_frame(&mut io, &json!({"jsonrpc":"2.0","id":raw["id"],"result":{"stopping":true}})).await?;

        return Ok(());
    }
    let response = if let Value::Array(items) = raw {
        if items.is_empty() {
            Some(error(Value::Null, -32600, "Invalid Request"))
        } else if items.len() > 32 {
            Some(error(Value::Null, -32000, "Batch exceeds 32 requests"))
        } else {
            let mut replies = Vec::new();
            for item in items {
                if let Some(reply) = dispatch(item, &app).await {
                    replies.push(reply);
                }
            }
            if replies.is_empty() {
                None
            } else {
                Some(Value::Array(replies))
            }
        }
    } else {
        dispatch(raw, &app).await
    };
    if let Some(response) = response {
        write_frame(&mut io, &response).await?;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_json_rpc_shape_and_notification() {
        assert!(valid_request(&json!({"jsonrpc":"2.0","method":"status"})));
        assert!(valid_request(
            &json!({"jsonrpc":"2.0","method":"status","id":null})
        ));
        for v in [
            json!([]),
            json!({"jsonrpc":"1.0","method":"status","id":1}),
            json!({"jsonrpc":"2.0","method":"status","id":true}),
            json!({"jsonrpc":"2.0","method":"status","params":"bad"}),
        ] {
            assert!(!valid_request(&v));
        }
    }
}
