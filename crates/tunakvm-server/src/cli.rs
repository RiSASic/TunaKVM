use super::*;
pub async fn run() -> Result<()> {
    run_args(std::env::args().skip(1).collect()).await
}

pub(super) async fn run_args(args: Vec<String>) -> Result<()> {
    let cmd = args
        .iter()
        .take_while(|a| !a.starts_with("--"))
        .cloned()
        .collect::<Vec<_>>()
        .join(" ");
    let mut flags = std::collections::HashMap::new();
    let mut rest = args.iter().skip(cmd.split_whitespace().count());
    while let Some(k) = rest.next() {
        let value = if k == "--require-approval" {
            "true"
        } else {
            rest.next().context("missing option value")?.as_str()
        };
        ensure!(
            !value.starts_with("--") && flags.insert(k.as_str(), value).is_none(),
            "invalid option"
        );
    }
    let dir = flags.remove("--data-dir").context("expected --data-dir")?;
    let mut p = json!({});
    let method=match cmd.as_str(){
 "init"|"group create"=>{
 p["group_name"]=json!(flags.remove(if cmd=="init"{"--group-name"}else{"--name"}));
 p["require_approval"]=json!(flags.remove("--require-approval").is_some());
 if cmd=="init"&&p["group_name"].is_null(){""}else{"admin.group.create"}
 }
 "status"=>"server.health",
 "group list"=>"admin.group.list",
 "group rotate-key"=>"admin.group.rotate_key",
 "member list"=>"group.members",
 "member approve"=>"admin.member.approve",
 "member reject"=>"admin.member.reject",
 "member set-permissions"=>"admin.member.set_permissions",
 "member revoke"=>"admin.member.revoke",
 "serve"=>"",
 _=>bail!("expected init, serve, status, group create|list|rotate-key or member list|approve|reject|revoke|set-permissions")
 };
    if cmd.starts_with("member ") || cmd == "group rotate-key" {
        p["group_id"] = json!(flags.remove("--group-id"));
    }
    if method.starts_with("admin.member.") {
        p["device_id"] = json!(flags.remove("--device-id"));
    }
    if cmd == "member set-permissions" {
        let mut permissions = json!({});
        for name in ["input", "video", "audio", "file", "pen", "annotate"] {
            let option = format!("--allow-{name}");
            let value = flags.remove(option.as_str())
                .with_context(|| format!("missing {option} true|false"))?;
            permissions[format!("allow_{name}")] = json!(value.parse::<bool>()
                .with_context(|| format!("{option} expects true or false"))?);
        }
        p["permissions"] = permissions;
    }
    let (mut bind, mut relay, mut health) = ("127.0.0.1:24880", "127.0.0.1:24881", None);
    if cmd == "serve" {
        bind = flags.remove("--bind").unwrap_or(bind);
        relay = flags.remove("--relay-bind").unwrap_or(relay);
        health = flags.remove("--health-bind");
    }
    ensure!(flags.is_empty(), "unknown option");
    let server = Server::open(dir.as_ref(), cmd == "init", relay.into())?;
    if cmd == "serve" {
        return net::serve(server.into(), bind, health).await;
    }
    p["admin_token"] = json!(server.admin);
    let mut result = if method.is_empty() {
        json!({})
    } else {
        server.rpc(method, &p, "local")?
    };
    if cmd == "init" {
        result["server_fingerprint"] = json!(server.fingerprint);
    }
    println!("{result}");
    Ok(())
}
