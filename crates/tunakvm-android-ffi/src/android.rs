use jni::{
    objects::{JClass, JObject, JString, JValue},
    sys::{jboolean, jlong},
    JNIEnv,
};
use super::client::{classify_error, Client, ClientConfig};
use std::{
    collections::BTreeMap,
    net::{Ipv4Addr, SocketAddr},
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
};

static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
static CLIENTS: OnceLock<Mutex<BTreeMap<u64, Client>>> = OnceLock::new();
static NEXT: AtomicU64 = AtomicU64::new(1);

fn runtime() -> &'static tokio::runtime::Runtime {
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("Android client runtime")
    })
}

#[no_mangle]
pub extern "system" fn Java_org_tunakvm_bridge_NativeBridge_releaseFrame(
    _env: JNIEnv,
    _class: JClass,
    id: jlong,
) -> jboolean {
    super::release_frame(id as u64) as jboolean
}

#[no_mangle]
pub extern "system" fn Java_org_tunakvm_bridge_NativeBridge_validateInput(
    mut env: JNIEnv,
    _class: JClass,
    json: JString,
) -> jboolean {
    let result = (|| -> anyhow::Result<()> {
        let text: String = env.get_string(&json)?.into();
        super::validate_input(&text)?;
        Ok(())
    })();
    if let Err(e) = result {
        let _ = env.throw_new("java/lang/IllegalArgumentException", format!("{e:#}"));
        0
    } else {
        1
    }
}

#[no_mangle]
pub extern "system" fn Java_org_tunakvm_bridge_NativeBridge_connect(
    mut env: JNIEnv,
    _class: JClass,
    json: JString,
    callback: JObject,
) -> jlong {
    let result = (|| -> anyhow::Result<u64> {
        let text: String = env.get_string(&json)?.into();
        let config: ClientConfig = serde_json::from_str(&text)?;
        let vm = Arc::new(env.get_java_vm()?);
        let callback = Arc::new(env.new_global_ref(callback)?);
        let media_vm = vm.clone();
        let media_callback = callback.clone();
        let media = Arc::new(
            move |unit: tunakvm_protocol::media::VideoUnit,
                  bytes: Vec<u8>,
                  session: u64|
                  -> anyhow::Result<()> {
                let (id, pointer, size) = super::retain_frame(bytes)?;
                let result = (|| -> anyhow::Result<()> {
                    let mut env = media_vm.attach_current_thread()?;
                    let buffer = unsafe { env.new_direct_byte_buffer(pointer, size) }?;
                    let codec = env.new_string(match unit.codec {
                        tunakvm_protocol::capability::Codec::Hevc => "video/hevc",
                        _ => "video/avc",
                    })?;
                    let flags =
                        (if unit.config { 2 } else { 0 }) | (if unit.keyframe { 1 } else { 0 });
                    env.call_method(
                        media_callback.as_obj(),
                        "onVideoFrame",
                        "(Ljava/nio/ByteBuffer;JLjava/lang/String;JIJ)V",
                        &[
                            JValue::Object(buffer.as_ref()),
                            JValue::Long(id as i64),
                            JValue::Object(codec.as_ref()),
                            JValue::Long(unit.pts_us as i64),
                            JValue::Int(flags),
                            JValue::Long(session as i64),
                        ],
                    )?;
                    Ok(())
                })();
                if result.is_err() {
                    super::release_frame(id);
                }
                result
            },
        );
        let data_vm = vm.clone();
        let data_callback = callback.clone();
        let data = Arc::new(move |mime: &str, bytes: Vec<u8>| -> anyhow::Result<()> {
            let mut env = data_vm.attach_current_thread()?;
            let mime = env.new_string(mime)?;
            let array = env.byte_array_from_slice(&bytes)?;
            env.call_method(
                data_callback.as_obj(),
                "onData",
                "(Ljava/lang/String;[B)V",
                &[
                    JValue::Object(mime.as_ref()),
                    JValue::Object(array.as_ref()),
                ],
            )?;
            Ok(())
        });
        let state = Arc::new(move |value: serde_json::Value| {
            let result = (|| -> anyhow::Result<()> {
                let mut env = vm.attach_current_thread()?;
                let json = env.new_string(value.to_string())?;
                env.call_method(
                    callback.as_obj(),
                    "onState",
                    "(Ljava/lang/String;)V",
                    &[JValue::Object(json.as_ref())],
                )?;
                Ok(())
            })();
            if result.is_err() {
                if let Ok(env) = vm.attach_current_thread() {
                    let _ = env.exception_clear();
                }
            }
        });
        let mut clients = CLIENTS.get_or_init(Default::default).lock().unwrap();
        anyhow::ensure!(clients.len() < 4, "too many native clients");
        let client = Client::start(runtime(), config, media, state, data)?;
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        clients.insert(id, client);
        Ok(id)
    })();
    match result {
        Ok(id) => id as jlong,
        Err(e) => {
            let (_, msg) = classify_error(&e);
            let _ = env.throw_new("java/lang/IllegalStateException", msg);
            0
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_org_tunakvm_bridge_NativeBridge_reconnectNow(
    _env: JNIEnv,
    _class: JClass,
    id: jlong,
) -> jboolean {
    let clients = CLIENTS.get_or_init(Default::default).lock().unwrap();
    if let Some(client) = clients.get(&(id as u64)) {
        client.trigger_reconnect();
        1
    } else {
        0
    }
}

#[no_mangle]
pub extern "system" fn Java_org_tunakvm_bridge_NativeBridge_sendInput(
    mut env: JNIEnv,
    _class: JClass,
    id: jlong,
    json: JString,
) -> jboolean {
    let text: String = match env.get_string(&json) {
        Ok(s) => s.into(),
        Err(_) => return 0,
    };
    let Ok(frame) = super::validate_input(&text) else {
        return 0;
    };
    let clients = CLIENTS.get_or_init(Default::default).lock().unwrap();
    let Some(client) = clients.get(&(id as u64)) else {
        return 0;
    };
    // Never throw a fatal IllegalStateException onto the Android UI thread when input focus
    // is temporarily released or reconnecting; simply drop and return false.
    let grant=client.input_gate.load(Ordering::Acquire);
    if grant==0 {
        return 0;
    }
    if client.input.try_send((grant,frame)).is_ok() {
        1
    } else {
        0
    }
}

#[no_mangle]
pub extern "system" fn Java_org_tunakvm_bridge_NativeBridge_requestHostStream(
    mut env: JNIEnv,
    _class: JClass,
    id: jlong,
    mode: JString,
    width: jni::sys::jint,
    height: jni::sys::jint,
    fps: jni::sys::jint,
    mbps: jni::sys::jint,
) -> jboolean {
    let result = (|| -> anyhow::Result<()> {
        let mode: String = env.get_string(&mode)?.into();
        command(
            id,
            super::client::Command::RequestHostStream {
                mode,
                width: width.max(640) as u32,
                height: height.clamp(480,2160) as u32,
                fps: fps.clamp(24,144) as u32,
                mbps: mbps.clamp(0,50) as u32,
            },
        )
    })();
    boolean_result(&mut env, result)
}

#[no_mangle]
pub extern "system" fn Java_org_tunakvm_bridge_NativeBridge_disconnect(
    _env: JNIEnv,
    _class: JClass,
    id: jlong,
) {
    if let Some(client) = CLIENTS
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .remove(&(id as u64))
    {
        client.stop();
    }
}

/// Idempotently creates the local device identity (device.der + private.der).
/// Preserves existing identity if already present; refuses to silently overwrite a partial state.
#[no_mangle]
pub extern "system" fn Java_org_tunakvm_bridge_NativeBridge_createIdentity(
    mut env: JNIEnv,
    _class: JClass,
    path: JString,
) -> jboolean {
    let result = (|| -> anyhow::Result<()> {
        let text: String = env.get_string(&path)?.into();
        let path = std::path::Path::new(&text);
        std::fs::create_dir_all(path)?;
        let cert_path = path.join("device.der");
        let key_path = path.join("private.der");
        if cert_path.is_file() && key_path.is_file() {
            return Ok(());
        }
        anyhow::ensure!(
            cert_path.exists() == key_path.exists(),
            "partial device identity detected; refusing to overwrite"
        );
        let (cert, key) = tunakvm_protocol::transport::generate_identity()?;
        use std::io::Write;
        for (file_path, bytes) in [(key_path, key), (cert_path, cert)] {
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut file = opts.open(&file_path)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }
        Ok(())
    })();
    if let Err(e) = result {
        let _ = env.throw_new("java/lang/IllegalStateException", format!("{e:#}"));
        0
    } else {
        1
    }
}

#[no_mangle]
pub extern "system" fn Java_org_tunakvm_bridge_NativeBridge_getIdentityFingerprint(
    mut env: JNIEnv,
    _class: JClass,
    path: JString,
) -> jni::sys::jstring {
    let result = (|| -> anyhow::Result<String> {
        let text: String = env.get_string(&path)?.into();
        let cert = std::fs::read(std::path::Path::new(&text).join("device.der"))?;
        Ok(tunakvm_protocol::transport::fingerprint(&cert))
    })();
    match result {
        Ok(v) => env
            .new_string(v)
            .map(|s| s.into_raw())
            .unwrap_or(std::ptr::null_mut()),
        Err(e) => {
            let _ = env.throw_new("java/lang/IllegalStateException", format!("{e:#}"));
            std::ptr::null_mut()
        }
    }
}

fn boolean_result(env: &mut JNIEnv, result: anyhow::Result<()>) -> jboolean {
    match result {
        Ok(()) => 1,
        Err(e) => {
            let _ = env.throw_new("java/lang/IllegalStateException", format!("{e:#}"));
            0
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_org_tunakvm_bridge_NativeBridge_sendCamera(
    mut env: JNIEnv, _class:JClass, id:jlong, bytes:jni::objects::JByteArray,
)->jboolean {
    let result=(|| -> anyhow::Result<()> {
        let frame=env.convert_byte_array(bytes)?;
        anyhow::ensure!(frame.len()<=98304,"oversize camera frame");
        let clients=CLIENTS.get_or_init(Default::default).lock().unwrap();
        let client=clients.get(&(id as u64)).ok_or_else(||anyhow::anyhow!("unknown camera client"))?;
        client.camera.send_replace(frame);
        Ok(())
    })();
    boolean_result(&mut env,result)
}

#[cfg(unix)]
#[no_mangle]
pub extern "system" fn Java_org_tunakvm_bridge_NativeBridge_sendFile(
    mut env:JNIEnv, _class:JClass, id:jlong, name:JString, fd:jni::sys::jint,
)->jboolean {
    let result=(|| -> anyhow::Result<()> {
        use std::os::fd::BorrowedFd;
        let name:String=env.get_string(&name)?.into();
        anyhow::ensure!(fd>=0 && !name.is_empty() && name.encode_utf16().count()<260
            && !name.ends_with(['.', ' ']) && !name.contains(['/', '\\', ':', '*', '?', '"', '<','>','|'])
            && !name.chars().any(char::is_control),"invalid file name");
        // Kotlin holds the ParcelFileDescriptor open throughout this JNI call.
        let owned=unsafe { BorrowedFd::borrow_raw(fd) }.try_clone_to_owned()?;
        let file=std::fs::File::from(owned);
        let meta=file.metadata()?;
        anyhow::ensure!(meta.is_file(),"a seekable regular file is required");
        command(id,super::client::Command::File{name,file,size:meta.len(),modified:meta.modified()?})
    })();
    boolean_result(&mut env,result)
}

fn command(id: jlong, command: super::client::Command) -> anyhow::Result<()> {
    let clients = CLIENTS.get_or_init(Default::default).lock().unwrap();
    clients
        .get(&(id as u64))
        .ok_or_else(|| anyhow::anyhow!("unknown native client"))?
        .control
        .try_send(command)?;
    Ok(())
}

#[no_mangle]
pub extern "system" fn Java_org_tunakvm_bridge_NativeBridge_discover(
    mut env: JNIEnv,
    _class: JClass,
    target: JString,
    timeout: jlong,
) -> jni::sys::jstring {
    let result = (|| -> anyhow::Result<String> {
        let target: String = env.get_string(&target)?.into();
        let value = runtime().block_on(tunakvm_protocol::discovery::discover(
            target.parse()?,
            timeout as u64,
        ))?;
        Ok(serde_json::to_string(&value)?)
    })();
    match result {
        Ok(v) => env
            .new_string(v)
            .map(|s| s.into_raw())
            .unwrap_or(std::ptr::null_mut()),
        Err(e) => {
            let _ = env.throw_new("java/lang/IllegalStateException", format!("{e:#}"));
            std::ptr::null_mut()
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_org_tunakvm_bridge_NativeBridge_discoverDetailed(
    mut env: JNIEnv,
    _class: JClass,
    request_json: JString,
) -> jni::sys::jstring {
    let result = (|| -> anyhow::Result<String> {
        let raw: String = env.get_string(&request_json)?.into();
        let req: serde_json::Value = serde_json::from_str(&raw)?;
        let timeout_ms = req["timeout_ms"].as_u64().unwrap_or(1500).clamp(50, 5000);
        let mut extra_ifaces = Vec::new();
        if let Some(arr) = req["interfaces"].as_array() {
            for item in arr {
                let name = item["name"].as_str().unwrap_or("wifi").to_string();
                let local_ip = item["local_ip"].as_str().and_then(|s| s.parse::<Ipv4Addr>().ok());
                let broadcast = item["broadcast"].as_str().and_then(|s| s.parse::<Ipv4Addr>().ok());
                if let (Some(local_ip), Some(broadcast)) = (local_ip, broadcast) {
                    extra_ifaces.push(tunakvm_protocol::discovery::InterfaceTarget {
                        name,
                        local_ip,
                        broadcast,
                    });
                }
            }
        }
        let mut known = Vec::new();
        if let Some(arr) = req["known_addresses"].as_array() {
            for item in arr {
                if let Some(s) = item.as_str() {
                    if let Ok(sa) = s.parse::<SocketAddr>() {
                        known.push(sa);
                    } else if let Ok(ip) = s.parse::<std::net::IpAddr>() {
                        known.push(SocketAddr::new(ip, tunakvm_protocol::discovery::PORT));
                    }
                }
            }
        }
        let report = runtime().block_on(tunakvm_protocol::discovery::discover_with_report(
            extra_ifaces,
            known,
            None,
            timeout_ms,
        ))?;
        Ok(serde_json::to_string(&report)?)
    })();
    match result {
        Ok(v) => env
            .new_string(v)
            .map(|s| s.into_raw())
            .unwrap_or(std::ptr::null_mut()),
        Err(e) => {
            let _ = env.throw_new("java/lang/IllegalStateException", format!("{e:#}"));
            std::ptr::null_mut()
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_org_tunakvm_bridge_NativeBridge_pairWithKey(
    mut env: JNIEnv,
    _class: JClass,
    config: JString,
) -> jni::sys::jstring {
    let result = (|| -> anyhow::Result<String> {
        let config: String = env.get_string(&config)?.into();
        let p: serde_json::Value = serde_json::from_str(&config)?;
        let dir = std::path::Path::new(
            p["identity_dir"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("identity_dir missing"))?,
        );
        let cert = std::fs::read(dir.join("device.der"))
            .map_err(|e| anyhow::anyhow!("tls_cert_failed: cannot read local device.der: {e}"))?;
        let key = std::fs::read(dir.join("private.der"))
            .map_err(|e| anyhow::anyhow!("tls_cert_failed: cannot read local private.der: {e}"))?;
        let raw_addr = p["address"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("invalid_address: address missing"))?;
        let address: SocketAddr = raw_addr
            .parse()
            .map_err(|e| anyhow::anyhow!("invalid_address: {raw_addr} ({e})"))?;
        let secret = p["key"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("spake2_failed: key missing"))?;
        let own_name = p["alias"].as_str().unwrap_or("Android").to_string();
        // Dual-stack pairing: concurrently speak Desktop UI protocol (TCP 24873 tunakvm-custom-key-pair-v1)
        // AND CLI protocol (UDP 24873 QUIC SPAKE2), so Android pairs seamlessly with Windows/macOS UI and CLI.
        let (peer, remote_name, remote_port) = runtime().block_on(async {
            tokio::time::timeout(std::time::Duration::from_secs(60), async {
                let tcp_fut = tunakvm_protocol::pairing::pair_custom_key_tcp(
                    address, &cert, &own_name, secret,
                );
                let udp_fut = async {
                    let p_cert = tunakvm_protocol::pairing::connect(address, &cert, &key, secret).await?;
                    Ok::<(Vec<u8>, String, u16), anyhow::Error>((p_cert, String::new(), 24872))
                };
                tokio::pin!(tcp_fut);
                tokio::pin!(udp_fut);
                let mut udp_done_err: Option<anyhow::Error> = None;
                let mut tcp_done_err: Option<anyhow::Error> = None;
                loop {
                    tokio::select! {
                        r = &mut tcp_fut, if tcp_done_err.is_none() => {
                            match r {
                                Ok(v) => return Ok(v),
                                Err(e) if e.to_string().contains("mismatch") => return Err(e),
                                Err(e) => {
                                    tcp_done_err = Some(e);
                                    if udp_done_err.is_some() {
                                        return Err(tcp_done_err.unwrap());
                                    }
                                }
                            }
                        }
                        r = &mut udp_fut, if udp_done_err.is_none() => {
                            match r {
                                Ok(v) => return Ok(v),
                                Err(e) if e.to_string().contains("mismatch") => return Err(e),
                                Err(e) => {
                                    udp_done_err = Some(e);
                                    if tcp_done_err.is_some() {
                                        return Err(udp_done_err.unwrap());
                                    }
                                }
                            }
                        }
                    }
                }
            })
            .await
            .map_err(|_| anyhow::anyhow!("port_closed: 配对超时（60秒未完成握手，请确认对方已点击「立即连接并保存」且输入相同密钥）"))?
        })?;
        let fp = tunakvm_protocol::transport::fingerprint(&peer);
        // Save per-peer certificate into peers_dir/<fingerprint>.der so multiple hosts can be enrolled safely.
        let output: PathBuf = if let Some(explicit) = p["peer_cert_out"].as_str() {
            PathBuf::from(explicit)
        } else if let Some(peers_dir) = p["peers_dir"].as_str() {
            PathBuf::from(peers_dir).join(format!("{fp}.der"))
        } else {
            let parent = dir.parent().unwrap_or(dir);
            parent.join("peers").join(format!("{fp}.der"))
        };
        if let Some(parent) = output.parent() {
            std::fs::create_dir_all(parent)?;
        }
        use std::io::Write;
        let tmp = output.with_extension("der.tmp");
        {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(&peer)?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, &output)?;
        let cert_hex: String = peer.iter().map(|b| format!("{b:02x}")).collect();
        Ok(serde_json::json!({
            "fingerprint": fp,
            "certificate_path": output.to_string_lossy(),
            "certificate": output.to_string_lossy(),
            "certificate_hex": cert_hex,
            "peer_name": remote_name,
            "port": remote_port,
        })
        .to_string())
    })();
    match result {
        Ok(v) => env
            .new_string(v)
            .map(|s| s.into_raw())
            .unwrap_or(std::ptr::null_mut()),
        Err(e) => {
            let (stage, msg) = classify_error(&e);
            let _ = env.throw_new("java/lang/IllegalStateException", format!("[{stage}] {msg}"));
            std::ptr::null_mut()
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_org_tunakvm_bridge_NativeBridge_setAudio(
    mut env: JNIEnv,
    _class: JClass,
    id: jlong,
    send: jboolean,
    receive: jboolean,
) -> jboolean {
    let result = command(
        id,
        super::client::Command::Audio {
            send: send != 0,
            receive: receive != 0,
        },
    );
    boolean_result(&mut env, result)
}

#[no_mangle]
pub extern "system" fn Java_org_tunakvm_bridge_NativeBridge_sendAudioPcm(
    mut env: JNIEnv,
    _class: JClass,
    id: jlong,
    bytes: jni::objects::JByteArray,
) -> jboolean {
    let result = (|| -> anyhow::Result<()> {
        let bytes = env.convert_byte_array(bytes)?;
        anyhow::ensure!(
            !bytes.is_empty() && bytes.len() <= 1152 && bytes.len() % 4 == 0,
            "audio requires <=1152 bytes of 48kHz stereo s16le PCM"
        );
        command(id, super::client::Command::Pcm(bytes))
    })();
    boolean_result(&mut env, result)
}

#[no_mangle]
pub extern "system" fn Java_org_tunakvm_bridge_NativeBridge_sendClipboard(
    mut env: JNIEnv,
    _class: JClass,
    id: jlong,
    mime: JString,
    bytes: jni::objects::JByteArray,
) -> jboolean {
    let result = (|| -> anyhow::Result<()> {
        let mime: String = env.get_string(&mime)?.into();
        anyhow::ensure!(
            ["text/plain", "image/png"].contains(&mime.as_str()),
            "unsupported clipboard MIME"
        );
        let bytes = env.convert_byte_array(bytes)?;
        anyhow::ensure!(bytes.len() <= 16 * 1024 * 1024, "clipboard size limit");
        command(id, super::client::Command::Clipboard { mime, bytes })
    })();
    boolean_result(&mut env, result)
}

#[no_mangle]
pub extern "system" fn Java_org_tunakvm_bridge_NativeBridge_requestInputFocus(
    mut env: JNIEnv,
    _class: JClass,
    id: jlong,
    active: jboolean,
) -> jboolean {
    let result=(|| -> anyhow::Result<()> {
        let clients=CLIENTS.get_or_init(Default::default).lock().unwrap();
        let client=clients.get(&(id as u64)).ok_or_else(||anyhow::anyhow!("unknown native client"))?;
        if active==0 { client.input_gate.store(0,Ordering::Release); }
        client.focus.send(active!=0)?;
        Ok(())
    })();
    boolean_result(&mut env, result)
}

/// ACK only after the accessibility UI thread confirmed the matching probe.
/// seq=0 relinquishes control (fraction < 0 for a failed readiness check).
#[no_mangle]
pub extern "system" fn Java_org_tunakvm_bridge_NativeBridge_inputReply(
    _env: JNIEnv, _class: JClass, id: jlong, session: jlong, epoch: jlong,
    seq: jlong, fraction: jni::sys::jdouble,
) -> jboolean {
    command(id, super::client::Command::InputReply {
        session: session as u64, epoch: epoch as u64, seq: seq as u64, fraction,
    }).is_ok() as jboolean
}
