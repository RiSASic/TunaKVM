use super::*;
use std::{path::PathBuf, sync::Arc};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
struct Fixture {
    dir: PathBuf,
    s: Arc<Server>,
    group: Value,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
impl Fixture {
    fn new(approval: bool) -> Self {
        let dir = std::env::temp_dir().join(random().unwrap());
        let s = Arc::new(Server::open(&dir, true, "localhost:24881".into()).unwrap());
        let group = s
            .rpc(
                "admin.group.create",
                &json!({"admin_token":s.admin,"group_name":"test","require_approval":approval}),
                "local",
            )
            .unwrap();
        Self { dir, s, group }
    }
    fn device(&self, n: u8) -> Value {
        json!({"device_id":digest([n;32]),"pubkey_hex":hex::encode([n;32]),"device_name":"pc","platform":"linux","join_key":self.group["join_key"],"lan_addrs":["192.168.1.2"]})
    }
    fn call(&self, m: &str, p: &Value) -> Result<Value> {
        self.s.rpc(m, p, "127.0.0.1")
    }
    fn admin(&self, n: u8) -> Value {
        json!({"admin_token":self.s.admin,"group_id":self.group["group_id"],"device_id":self.device(n)["device_id"]})
    }
}
#[test]
fn persistent_identity_and_secrets() {
    let f = Fixture::new(false);
    let reopened = Server::open(&f.dir, true, String::new()).unwrap();
    assert_eq!(reopened.fingerprint, f.s.fingerprint);
    assert_eq!(reopened.admin, f.s.admin);
    let joined = reopened
        .rpc("group.join", &f.device(1), "localhost")
        .unwrap();
    let state = std::fs::read_to_string(f.dir.join("state.json")).unwrap();
    for secret in [&joined["session_token"], &f.group["join_key"]] {
        assert!(!state.contains(secret.as_str().unwrap()));
    }
    #[cfg(unix)]
    for path in ["server_identity.json", "admin.token", "state.json"] {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(f.dir.join(path))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
}
#[test]
fn auth_rotation_and_isolation() {
    let f = Fixture::new(false);
    let mut p = f.device(2);
    p["join_key"] = json!("bad");
    assert!(f.call("group.join", &p).is_err());
    for m in [
        "group.members",
        "server.health",
        "admin.group.list",
        "group.heartbeat",
    ] {
        assert!(f.call(m, &json!({})).is_err());
    }
    let rotated = f.call("admin.group.rotate_key", &f.admin(2)).unwrap();
    assert_eq!(rotated["key_version"], 2);
    assert!(f.call("group.join", &f.device(2)).is_err());
    p["join_key"] = rotated["join_key"].clone();
    let mut a = f.call("group.join", &p).unwrap();
    assert!(f.call("group.join", &p).is_err());
    let group = f
        .call(
            "admin.group.create",
            &json!({"admin_token":f.s.admin,"group_name":"b","require_approval":false}),
        )
        .unwrap();
    let mut b = f.device(3);
    b["join_key"] = group["join_key"].clone();
    f.call("group.join", &b).unwrap();
    a["target_device_id"] = b["device_id"].clone();
    assert!(f.call("session.coordinate", &a).is_err());
    assert_eq!(
        f.call("group.members", &a).unwrap()["members"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}
#[test]
fn approval_heartbeat_expiry_and_revocation() {
    let f = Fixture::new(true);
    let mut a = f.call("group.join", &f.device(1)).unwrap();
    assert_eq!(a["status"], "pending");
    assert_eq!(a["members"], json!([]));
    assert!(f.call("group.heartbeat", &a).is_err());
    f.call("admin.member.approve", &f.admin(1)).unwrap();
    a["active_path"] = json!("lan");
    assert_eq!(
        f.call("group.heartbeat", &a).unwrap()["members"][0]["online"],
        true
    );
    f.s.transaction(true, |s| {
        s.groups[0].devices[0].info.last_seen_unix -= 16;
        Ok(())
    })
    .unwrap();
    let list = f.call("group.members", &a).unwrap();
    assert_eq!(list["members"][0]["online"], false);
    assert_eq!(list["members"][0]["active_path"], "offline");
    f.call("group.join", &f.device(2)).unwrap();
    f.call("admin.member.reject", &f.admin(2)).unwrap();
    f.call("group.join", &f.device(2)).unwrap();
    f.call("admin.member.approve", &f.admin(2)).unwrap();
    a["target_device_id"] = f.device(2)["device_id"].clone();
    f.call("session.coordinate", &a).unwrap();
    f.call("admin.member.revoke", &f.admin(1)).unwrap();
    for method in ["group.heartbeat", "session.coordinate"] {
        assert!(f.call(method, &a).is_err());
    }
}
async fn connect(listener: &TcpListener, s: Arc<Server>, request: &Value, ok: bool) -> TcpStream {
    let mut client = TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    tokio::spawn(relay::handle(s, listener.accept().await.unwrap().0));
    client
        .write_all(format!("{request}\n").as_bytes())
        .await
        .unwrap();
    let mut line = vec![];
    loop {
        let b = client.read_u8().await.unwrap();
        if b == 10 {
            break;
        }
        line.push(b);
    }
    assert_eq!(serde_json::from_slice::<Value>(&line).unwrap()["ok"], ok);
    client
}
#[tokio::test]
async fn relay_pair_and_replay() {
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        let f = Fixture::new(false);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut a = f.call("group.join", &f.device(1)).unwrap();
        f.call("group.join", &f.device(2)).unwrap();
        a["target_device_id"] = f.device(2)["device_id"].clone();
        let mut ticket = f.call("session.coordinate", &a).unwrap();
        ticket["device_id"] = f.device(1)["device_id"].clone();
        let mut bad = ticket.clone();
        bad["relay_token"] = json!("bad");
        connect(&listener, f.s.clone(), &bad, false).await;
        let mut first = connect(&listener, f.s.clone(), &ticket, true).await;
        connect(&listener, f.s.clone(), &ticket, false).await;
        ticket["device_id"] = a["target_device_id"].clone();
        let mut second = connect(&listener, f.s.clone(), &ticket, true).await;
        connect(&listener, f.s.clone(), &ticket, false).await;
        first.write_all(b"ping").await.unwrap();
        second.write_all(b"pong").await.unwrap();
        let mut data = [0; 4];
        first.read_exact(&mut data).await.unwrap();
        assert_eq!(&data, b"pong");
        second.read_exact(&mut data).await.unwrap();
        assert_eq!(&data, b"ping");
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn expired_and_revoked_tickets_fail() {
    let f = Fixture::new(false);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut a = f.call("group.join", &f.device(1)).unwrap();
    f.call("group.join", &f.device(2)).unwrap();
    a["target_device_id"] = f.device(2)["device_id"].clone();
    for expired in [true, false] {
        let mut ticket = f.call("session.coordinate", &a).unwrap();
        ticket["device_id"] = f.device(1)["device_id"].clone();
        if expired {
            f.s.tickets.expire_all();
        } else {
            f.call("admin.member.revoke", &f.admin(2)).unwrap();
        }
        connect(&listener, f.s.clone(), &ticket, false).await;
    }
}

#[tokio::test]
async fn member_permissions_cli_persists_all_grants() -> Result<()> {
    let f = Fixture::new(false);
    let device = f.device(1);
    f.call("group.join", &device)?;
    let args = [
        "member", "set-permissions", "--data-dir", f.dir.to_str().unwrap(),
        "--group-id", f.group["group_id"].as_str().unwrap(),
        "--device-id", device["device_id"].as_str().unwrap(),
        "--allow-input", "true", "--allow-video", "false",
        "--allow-audio", "true", "--allow-file", "false",
        "--allow-pen", "true", "--allow-annotate", "false",
    ].map(str::to_owned);
    assert!(cli::run_args(args[..args.len() - 2].to_vec()).await.is_err());
    cli::run_args(args.into()).await?;
    let list = f.call("group.members", &f.admin(1))?;
    assert_eq!(list["members"][0]["permissions"], json!({
        "allow_input":true, "allow_video":false, "allow_audio":true,
        "allow_file":false, "allow_pen":true, "allow_annotate":false
    }));
    Ok(())
}
