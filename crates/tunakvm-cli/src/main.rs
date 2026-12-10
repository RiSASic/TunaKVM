use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let a: Vec<_> = std::env::args().skip(1).collect();
    if a.is_empty() || a.first().is_some_and(|x| x == "--help" || x == "help") {
        println!("TunaKVM CLI\nmode get|set <coop|extend|takeover> [--target <peer_id>]\ntopology set-edge <peer_id> <left|right|top|bottom>\naudio transceiver --send <bool> --receive <bool> [--mute-local <bool>]\nusb list [--all]\nstatus | topology | switch <peer_id|local> | release\nclipboard status|cancel|resume|clear-cache\naudio list-devices|status|route <mix|focus|local>|configure <json>|set-peer <id> --gain <0..2> --mute <bool>\nusb list|authorize <fingerprint> <allow|deny>|assign <fingerprint> <peer_id|local>\ndisplay list|probe [monitor] [--write-test]|set-input <monitor> <hex>|set-brightness <monitor> <0..100>|set-power <monitor> <hex>\nscene list|status|apply <name>\nidentity <directory> | pair-listen|pair-connect <identity-dir> <address> <peer-cert-output>\nrpc <method> [params-json] | hash <file>\nprobe --output <file> | safety-status");
        return Ok(());
    }
    if a.first().is_some_and(|x| x == "--version") {
        println!("tunakvm-cli {} protocol=2", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if a.first().is_some_and(|s| s == "hash") {
        use std::io::Read;
        let path = a.get(1).context("hash <file>")?;
        let mut file = std::fs::File::open(path)?;
        let mut hash = blake3::Hasher::new();
        let mut buffer = vec![0; 1024 * 1024];
        let mut bytes = 0u64;
        loop {
            let n = file.read(&mut buffer)?;
            if n == 0 {
                break;
            };
            hash.update(&buffer[..n]);
            bytes += n as u64;
        }
        println!(
            "{}",
            json!({"path":path,"bytes":bytes,"blake3":hash.finalize().to_hex().to_string()})
        );
        return Ok(());
    }
    if a.first().is_some_and(|s| s == "discover") {
        let address = a
            .get(1)
            .map(String::as_str)
            .unwrap_or("255.255.255.255:24874")
            .parse()?;
        let timeout = a.get(2).map(|s| s.parse()).transpose()?.unwrap_or(1000);
        println!(
            "{}",
            serde_json::to_string_pretty(
                &tunakvm_protocol::discovery::discover(address, timeout).await?
            )?
        );
        return Ok(());
    }
    #[cfg(unix)]
    if a.first().is_some_and(|s| s == "identity") {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::path::Path::new(a.get(1).context("identity <directory>")?);
        std::fs::create_dir_all(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        let (c, _) = tunakvm_core::config::identity(dir, |b| Ok(b.to_vec()), |b| Ok(b.to_vec()))?;
        std::fs::set_permissions(
            dir.join("device.key.dpapi"),
            std::fs::Permissions::from_mode(0o600),
        )?;
        println!(
            "{}",
            json!({"node_id":tunakvm_protocol::transport::fingerprint(&c),"certificate":dir.join("device.der"),"key_protection":"filesystem_0600"})
        );
        return Ok(());
    }
    if a.first()
        .is_some_and(|x| x == "pair-listen" || x == "pair-connect")
    {
        let dir = std::path::Path::new(
            a.get(1)
                .context("pair-listen|pair-connect <identity-dir> <address> <peer-cert-output>")?,
        );
        let addr = a.get(2).context("pairing address required")?.parse()?;
        let pair_seconds = a
            .iter()
            .position(|v| v == "--auto-exit-secs")
            .map(|i| {
                a.get(i + 1)
                    .context("pairing lifetime")?
                    .parse::<u64>()
                    .map_err(anyhow::Error::from)
            })
            .transpose()?
            .unwrap_or(120);
        anyhow::ensure!(
            (1..=120).contains(&pair_seconds),
            "pairing lifetime outside 1..120 seconds"
        );
        let out = a.get(3).context("peer certificate destination required")?;
        if std::path::Path::new(out).exists() {
            bail!("pairing cannot overwrite an existing trusted certificate");
        }
        let (c, k) = tunakvm_core::config::identity(
            dir,
            |b| {
                #[cfg(windows)]
                {
                    return tunakvm_platform::windows::input::crypt(b, true);
                }
                #[cfg(not(windows))]
                {
                    Ok(b.to_vec())
                }
            },
            |b| {
                #[cfg(windows)]
                {
                    return tunakvm_platform::windows::input::crypt(b, false);
                }
                #[cfg(not(windows))]
                {
                    Ok(b.to_vec())
                }
            },
        )?;
        let peer = if a[0] == "pair-listen" {
            let code = match std::env::var("TUNAKVM_PAIRING_KEY") {
                Ok(key) => key,
                Err(_) => tunakvm_protocol::pairing::random_code()?,
            };
            if std::env::var_os("TUNAKVM_PAIRING_KEY").is_some() {
                eprintln!("Custom-key pairing open for {pair_seconds} seconds");
            } else {
                eprintln!("Pairing code: {code} ({pair_seconds} seconds)");
            }
            tokio::time::timeout(
                std::time::Duration::from_secs(pair_seconds),
                tunakvm_protocol::pairing::listen(addr, &c, &k, &code),
            )
            .await??
        } else {
            eprintln!("Enter the pairing code or custom key shown on the other computer:");
            let mut code = String::new();
            if let Ok(key) = std::env::var("TUNAKVM_PAIRING_KEY") {
                code = key
            } else {
                std::io::stdin().read_line(&mut code)?;
            }
            tokio::time::timeout(
                std::time::Duration::from_secs(pair_seconds),
                tunakvm_protocol::pairing::connect(addr, &c, &k, code.trim()),
            )
            .await??
        };
        {
            use std::io::Write;
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(out)?
                .write_all(&peer)?;
        }
        println!(
            "{}",
            json!({"fingerprint":tunakvm_protocol::transport::fingerprint(&peer),"certificate":out})
        );
        return Ok(());
    }

    #[cfg(windows)]
    {
        use tunakvm_platform::windows::{input, ipc};
        if a.first().is_some_and(|s| s == "video") && a.get(1).is_some_and(|s| s == "pattern") {
            anyhow::ensure!(a.len()>=8,"video pattern x y width height --auto-exit-secs 1..60 [--input-witness] [--ready-report path]");
            let (mut seconds, mut witness, mut report) = (None, false, None);
            let mut i = 6;
            while i < a.len() {
                match a[i].as_str() {
                    "--auto-exit-secs" => {
                        seconds = Some(a.get(i + 1).context("pattern lifetime")?.parse::<u64>()?);
                        i += 2;
                    }
                    "--input-witness" => {
                        witness = true;
                        i += 1;
                    }
                    "--ready-report" => {
                        report = Some(std::path::Path::new(
                            a.get(i + 1).context("pattern ready report")?,
                        ));
                        i += 2;
                    }
                    _ => bail!("unknown pattern option"),
                }
            }
            println!(
                "{}",
                tunakvm_platform::windows::video_pattern::run(
                    a[2].parse()?,
                    a[3].parse()?,
                    a[4].parse()?,
                    a[5].parse()?,
                    seconds.context("--auto-exit-secs required")?,
                    witness,
                    report
                )?
            );
            return Ok(());
        }
        if a.first().is_some_and(|s| s == "video") && a.get(1).is_some_and(|s| s == "encode-test") {
            anyhow::ensure!(
                a.len() == 4 && a[2] == "--auto-exit-secs",
                "video encode-test --auto-exit-secs <1..60>"
            );
            println!(
                "{}",
                tunakvm_platform::windows::media_foundation::encode_test(a[3].parse()?)?
            );
            return Ok(());
        }
        if a.first().is_some_and(|s| s == "video") && a.get(1).is_some_and(|s| s == "codecs") {
            println!("{}", tunakvm_platform::windows::media_foundation::probe()?);
            return Ok(());
        }
        if a.first().is_some_and(|x| x == "audio") {
            if a.get(1).is_some_and(|s| s == "tone-test") {
                tunakvm_platform::windows::wasapi::test_tone(
                    a.get(2).context("tone duration required")?.parse()?,
                )?;
                println!("{}", json!({"played":true}));
                return Ok(());
            }
            if a.get(1).is_some_and(|s| s == "endpoint-state") {
                println!("{}", tunakvm_platform::windows::wasapi::endpoint_state()?);
                return Ok(());
            }
        }
        if a.first().is_some_and(|x| x == "safety-status") {
            input::dpi_init()?;
            println!(
                "{}",
                serde_json::to_string_pretty(&input::safety_status()?)?
            );
            return Ok(());
        }
        if a.first().is_some_and(|x| x == "witness") {
            return tunakvm_platform::windows::witness::run(
                std::path::Path::new(a.get(1).context("witness <output-file> [seconds]")?),
                a.get(2).map(|x| x.parse()).transpose()?.unwrap_or(30),
            );
        }
        if a.first().is_some_and(|x| x == "identity") {
            let dir = std::path::Path::new(a.get(1).context("identity <directory>")?);
            let (c, _) = tunakvm_core::config::identity(
                dir,
                |b| input::crypt(b, true),
                |b| input::crypt(b, false),
            )?;
            println!(
                "{}",
                json!({"node_id":tunakvm_protocol::transport::fingerprint(&c),"certificate":dir.join("device.der")})
            );
            return Ok(());
        }
        if a.first().is_some_and(|x| x == "probe") {
            input::dpi_init()?;
            if a.len() != 3 || a[1] != "--output" {
                bail!("probe --output <file>");
            }
            std::fs::write(
                &a[2],
                serde_json::to_vec_pretty(&tunakvm_platform::windows::probe()?)?,
            )?;
            return Ok(());
        }
        if a.first().is_some_and(|s| s == "clipboard") {
            if a.get(1).is_some_and(|s| s == "formats-test") {
                println!(
                    "{}",
                    tunakvm_platform::windows::ole_clipboard::offer_formats(
                        a.get(2).map(String::as_str).unwrap_or("test")
                    )?
                );
                return Ok(());
            }
            if a.get(1).is_some_and(|s| s == "inspect-test") {
                println!(
                    "{}",
                    tunakvm_platform::windows::ole_clipboard::inspect_formats()?
                );
                return Ok(());
            }
        }
        if a.first().is_some_and(|x| x == "clipboard")
            && a.get(1)
                .is_some_and(|x| x == "offer-test" || x == "pull-test")
        {
            let path =
                std::path::PathBuf::from(a.get(2).context("clipboard test command requires path")?);
            if a[1] == "offer-test" {
                tunakvm_platform::windows::ole_clipboard::offer_paths(&[path])?;
                println!("{}", json!({"copied":true}));
            } else {
                println!(
                    "{}",
                    tunakvm_platform::windows::ole_clipboard::pull_to(&path)?
                );
            }
            return Ok(());
        }
    }
    {
        let (method, params) = match a.first().map(String::as_str) {
            Some("permissions") => ("permissions.get", json!({})),
            Some("keyboard") => match a.get(1).map(String::as_str) {
                Some("get") => ("keyboard.mapping.get", json!({})),
                Some("set") => (
                    "keyboard.mapping.set",
                    json!({"mode":a.get(2).context("keyboard set raw|smart")?}),
                ),
                _ => bail!("keyboard get|set raw|smart"),
            },
            Some("mode") => match a.get(1).map(String::as_str) {
                Some("get") => ("mode.get", json!({})),
                Some("set") => {
                    let mut p = json!({"mode":a.get(2).context("mode required")?});
                    let mut i = 3;
                    while i < a.len() {
                        let value = a.get(i + 1).context("mode option requires a value")?;
                        let key=match a[i].as_str(){"--target"=>"target","--display"=>"display_id","--codec"=>"codec",_=>bail!("mode set <coop|extend|takeover> [--target <peer_id>] [--display <display_id>]")};
                        p[key] = json!(value);
                        i += 2;
                    }
                    ("mode.set", p)
                }
                _ => bail!("mode get|set"),
            },
            Some("scene") => match a.get(1).map(String::as_str) {
                Some("list") => ("scene.list", json!({})),
                Some("status") => ("scene.status", json!({})),
                Some("apply") => (
                    "scene.apply",
                    json!({"name":a.get(2).context("scene name required")?}),
                ),
                _ => bail!("scene list|status|apply"),
            },
            Some("display") => match a.get(1).map(String::as_str) {
                Some("enumerate") => ("display.enumerate", json!({})),
                Some("create") => (
                    "display.create",
                    json!({"spec":serde_json::from_str::<Value>(a.get(2).context("display create <spec-json>")?)?}),
                ),
                Some("assign") => (
                    "display.assign",
                    json!({"display_id":a.get(2).context("display ID required")?,"sink_peer_id":a.get(3).context("sink required")?,"generation":a.get(4).map(|s|s.parse::<u64>()).transpose()?}),
                ),
                Some("resize") => (
                    "display.resize",
                    json!({"display_id":a.get(2).context("display ID required")?,"spec":serde_json::from_str::<Value>(a.get(3).context("spec required")?)?,"generation":a.get(4).map(|s|s.parse::<u64>()).transpose()?}),
                ),
                Some("destroy") => (
                    "display.destroy",
                    json!({"display_id":a.get(2).context("display ID required")?,"generation":a.get(3).map(|s|s.parse::<u64>()).transpose()?}),
                ),
                Some("start") => (
                    "display.stream.start",
                    json!({"display_id":a.get(2).context("display ID required")?,"mode":a.get(3).map(String::as_str).unwrap_or("extend"),"codec":a.get(4)}),
                ),
                Some("stop") => (
                    "display.stream.stop",
                    json!({"display_id":a.get(2).context("display ID required")?}),
                ),
                Some("list") => ("display.list", json!({})),
                Some("probe") => (
                    "display.probe",
                    json!({"monitor":a.get(2).filter(|s|!s.starts_with("--")),"write_test":a.iter().any(|s|s=="--write-test")}),
                ),
                Some("set-input") | Some("set-brightness") | Some("set-power") => {
                    let sub = a[1].as_str();
                    let value = a
                        .get(3)
                        .context("display command requires monitor and value")?;
                    let value = if sub == "set-brightness" {
                        value.parse::<u32>()?
                    } else {
                        u32::from_str_radix(value.trim_start_matches("0x"), 16)?
                    };
                    let method = match sub {
                        "set-input" => "display.set-input",
                        "set-brightness" => "display.set-brightness",
                        _ => "display.set-vcp",
                    };
                    (
                        method,
                        json!({"monitor":a.get(2).context("monitor required")?,"value":value,"code":0xd6}),
                    )
                }
                _ => bail!("display list|probe|set-input|set-brightness|set-power"),
            },
            Some("usb") => match a.get(1).map(String::as_str) {
                Some("list") => (
                    "usb.list",
                    json!({"include_system":a.iter().any(|s|s=="--all")}),
                ),
                Some("authorize") => {
                    let allow = match a.get(3).map(String::as_str) {
                        Some("allow") => true,
                        Some("deny") => false,
                        _ => bail!("usb authorize <fingerprint> allow|deny"),
                    };
                    (
                        "usb.authorize",
                        json!({"fingerprint":a.get(2).context("fingerprint required")?,"allow":allow}),
                    )
                }
                Some("assign") => (
                    "usb.assign",
                    json!({"fingerprint":a.get(2).context("fingerprint required")?,"target":a.get(3).context("target required")?}),
                ),
                _ => bail!("usb list|authorize|assign"),
            },
            Some("audio") => match a.get(1).map(String::as_str) {
                Some("list-devices") => ("audio.list-devices", json!({})),
                Some("status") => ("audio.status", json!({})),
                Some("transceiver") => {
                    let mut p = json!({});
                    let mut i = 2;
                    while i < a.len() {
                        let v: bool = a.get(i + 1).context("missing boolean value")?.parse()?;
                        let key = match a[i].as_str() {
                            "--send" => "send_enabled",
                            "--receive" => "receive_enabled",
                            "--mute-local" => "mute_local_on_send",
                            _ => bail!("unknown transceiver option"),
                        };
                        p[key] = json!(v);
                        i += 2;
                    }
                    if !p["send_enabled"].is_boolean() || !p["receive_enabled"].is_boolean() {
                        bail!("--send and --receive are required");
                    }
                    ("audio.set_transceiver", p)
                }
                Some("route") => (
                    "audio.route",
                    json!({"mode":a.get(2).context("audio route mix|focus|local")?}),
                ),
                Some("configure") => (
                    "audio.configure",
                    serde_json::from_str(a.get(2).context("audio configure <settings-json>")?)?,
                ),
                Some("set-peer") => {
                    let mut p = json!({"peer":a.get(2).context("peer required")?});
                    let mut i = 3;
                    while i < a.len() {
                        let v = a.get(i + 1).context("missing audio option value")?;
                        match a[i].as_str() {
                            "--gain" => p["gain"] = json!(v.parse::<f32>()?),
                            "--mute" => p["mute"] = json!(v.parse::<bool>()?),
                            "--output" => p["output"] = json!(v),
                            _ => bail!("unknown audio option"),
                        };
                        i += 2;
                    }
                    ("audio.set-peer", p)
                }
                _ => bail!("audio list-devices|status|route|configure|set-peer"),
            },
            Some("clipboard") => {
                let sub = a.get(1).context("clipboard status|cancel|clear-cache")?;
                match sub.as_str() {
                    "status" => ("clipboard.status", json!({})),
                    "cancel" => ("clipboard.cancel", json!({})),
                    "resume" => ("clipboard.resume", json!({})),
                    "clear-cache" => ("clipboard.clear-cache", json!({})),
                    _ => bail!("unknown clipboard command"),
                }
            }
            Some("status") => ("status", json!({})),
            Some("topology") if a.len() == 1 => ("topology", json!({})),
            Some("topology") if a.len() == 4 && a[1] == "set-edge" => (
                "topology.set_peer_edge",
                json!({"peer_id":a[2],"edge":a[3]}),
            ),
            Some("release") => ("release", json!({})),
            Some("switch") => (
                "switch",
                json!({"target":a.get(1).context("switch <peer_id|local>")?}),
            ),
            Some("inject-test") => {
                let mut p = json!({});
                let mut i = 1;
                while i < a.len() {
                    let flag = &a[i];
                    let val = a.get(i + 1).context("missing inject-test value")?;
                    match flag.as_str() {
                        "--dx" => p["dx"] = json!(val.parse::<i32>()?),
                        "--dy" => p["dy"] = json!(val.parse::<i32>()?),
                        "--key" => p["key"] = json!(val.parse::<u16>()?),
                        "--events" => p["events"] = serde_json::from_str(val)?,
                        _ => bail!("unknown test option"),
                    };
                    i += 2;
                }
                ("inject-test", p)
            }
            Some("rpc") => {
                let m = a.get(1).context("rpc <method> [params-json]")?;
                let p = a
                    .get(2)
                    .map(|x| serde_json::from_str::<Value>(x))
                    .transpose()?
                    .unwrap_or(json!({}));
                (m.as_str(), p)
            }
            _ => {
                bail!("usage: status|topology|switch|release|inject-test|identity|trust|probe|rpc")
            }
        };
        #[cfg(windows)]
        let mut pipe = tunakvm_platform::windows::ipc::client().await?;
        #[cfg(unix)]
        let mut pipe = tunakvm_platform::unix::ipc::client().await?;
        let request = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params});
        tunakvm_protocol::transport::write_frame(&mut pipe, &request).await?;
        let reply: Value = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            tunakvm_protocol::transport::read_frame(&mut pipe),
        )
        .await??;
        println!("{}", serde_json::to_string_pretty(&reply)?);
        if reply.get("error").is_some() {
            bail!("RPC failed");
        }
        return Ok(());
    }
}
