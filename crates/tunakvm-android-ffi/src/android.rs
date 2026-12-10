use jni::{
    objects::{JClass, JString},
    sys::{jboolean, jlong},
    JNIEnv,
};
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

use super::client::{Client, ClientConfig};
use jni::objects::{JObject, JValue};
use std::{
    collections::BTreeMap,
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
            let _ = env.throw_new("java/lang/IllegalStateException", format!("{e:#}"));
            0
        }
    }
}
#[no_mangle]
pub extern "system" fn Java_org_tunakvm_bridge_NativeBridge_sendInput(
    mut env: JNIEnv,
    _class: JClass,
    id: jlong,
    json: JString,
) -> jboolean {
    let result = (|| -> anyhow::Result<()> {
        let text: String = env.get_string(&json)?.into();
        let frame = super::validate_input(&text)?;
        let clients = CLIENTS.get_or_init(Default::default).lock().unwrap();
        let client = clients
            .get(&(id as u64))
            .ok_or_else(|| anyhow::anyhow!("unknown native client"))?;
        anyhow::ensure!(
            client.input_gate.load(Ordering::Acquire),
            "input focus has been released; explicitly request it again"
        );
        client.input.try_send(frame)?;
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
        let (cert, key) = tunakvm_protocol::transport::generate_identity()?;
        use std::io::Write;
        for (name, bytes) in [("private.der", key), ("device.der", cert)] {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path.join(name))?;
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
fn boolean_result(env: &mut JNIEnv, result: anyhow::Result<()>) -> jboolean {
    match result {
        Ok(()) => 1,
        Err(e) => {
            let _ = env.throw_new("java/lang/IllegalStateException", format!("{e:#}"));
            0
        }
    }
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
        let cert = std::fs::read(dir.join("device.der"))?;
        let key = std::fs::read(dir.join("private.der"))?;
        let address = p["address"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("address missing"))?
            .parse()?;
        let secret = p["key"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("key missing"))?;
        let output = dir.join("trusted-host.der");
        anyhow::ensure!(!output.exists(), "refusing to overwrite enrolled host");
        let peer = runtime().block_on(async {
            tokio::time::timeout(
                std::time::Duration::from_secs(60),
                tunakvm_protocol::pairing::connect(address, &cert, &key, secret),
            )
            .await?
        })?;
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&output)?;
        f.write_all(&peer)?;
        f.sync_all()?;
        Ok(serde_json::json!({"fingerprint":tunakvm_protocol::transport::fingerprint(&peer),"certificate":output}).to_string())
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
    let result = command(id, super::client::Command::Focus(active != 0));
    boolean_result(&mut env, result)
}
