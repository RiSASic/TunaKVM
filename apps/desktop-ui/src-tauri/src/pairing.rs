//! 基于自定义连接密钥的双向互信配对（零额外第三方加密依赖）：
//! - 纯 Rust 实现 FIPS 180-4 SHA-256 与 RFC 2104 HMAC-SHA256，与后端 `tunakvm_protocol::transport::fingerprint` 完全一致。
//! - 两台电脑在 24873 端口同时发起连接并监听，无需区分先后顺序；通过挑战-响应 HMAC 校验双方密钥一致后交换 `device.der` 公钥证书与计算机名，绝不传输明文密钥。

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const PAIR_TCP_PORT: u16 = 24873;
const QUIC_DEFAULT_PORT: u16 = 24872;
const MAX_PAIR_FRAME: usize = 64 * 1024;
const PAIR_TIMEOUT_SECS: u64 = 120;
const PROBE_INTERVAL_MS: u64 = 1000;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use tokio::sync::Notify;

struct PairingCancelHub {
    gen: AtomicU64,
    notify: Notify,
}

fn cancel_hub() -> &'static PairingCancelHub {
    static HUB: OnceLock<PairingCancelHub> = OnceLock::new();
    HUB.get_or_init(|| PairingCancelHub {
        gen: AtomicU64::new(0),
        notify: Notify::new(),
    })
}

/// 取消当前正在等待的配对任务，立即释放 24873 端口
pub fn cancel_active_pairing() {
    let hub = cancel_hub();
    hub.gen.fetch_add(1, Ordering::SeqCst);
    hub.notify.notify_waiters();
}

enum HandshakeErr {
    KeyMismatch(String),
    Transient,
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyPairOutcome {
    pub peer_id: String,
    pub peer_name: String,
    pub peer_address: String,
    pub cert_path: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct HelloPacket {
    nonce_hex: String,
    computer_name: String,
    listen_port: u16,
    cert_hex: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct ProofPacket {
    mac_hex: String,
}

/// 纯 Rust FIPS 180-4 SHA-256
pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k_block = [0u8; 64];
    if key.len() > 64 {
        let hashed = sha256(key);
        k_block[..32].copy_from_slice(&hashed);
    } else {
        k_block[..key.len()].copy_from_slice(key);
    }

    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= k_block[i];
        opad[i] ^= k_block[i];
    }

    let mut inner = Vec::with_capacity(64 + msg.len());
    inner.extend_from_slice(&ipad);
    inner.extend_from_slice(msg);
    let inner_hash = sha256(&inner);

    let mut outer = Vec::with_capacity(96);
    outer.extend_from_slice(&opad);
    outer.extend_from_slice(&inner_hash);
    sha256(&outer)
}

pub fn hex_encode(bytes: &[u8]) -> String {
    const LUT: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(LUT[(b >> 4) as usize] as char);
        s.push(LUT[(b & 0x0f) as usize] as char);
    }
    s
}

pub fn hex_decode(s: &str) -> Result<Vec<u8>> {
    if s.len() % 2 != 0 {
        bail!("invalid hex length");
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    let bytes = s.as_bytes();
    for i in (0..bytes.len()).step_by(2) {
        let hi = from_hex_digit(bytes[i])?;
        let lo = from_hex_digit(bytes[i + 1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn from_hex_digit(b: u8) -> Result<u8> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => bail!("invalid hex char"),
    }
}

pub fn cert_fingerprint(cert_der: &[u8]) -> String {
    hex_encode(&sha256(cert_der))
}

fn generate_nonce_hex() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let stack_hint = (&nanos as *const u128) as usize;
    let mut seed = Vec::with_capacity(32);
    seed.extend_from_slice(&nanos.to_le_bytes());
    seed.extend_from_slice(&pid.to_le_bytes());
    seed.extend_from_slice(&stack_hint.to_le_bytes());
    let digest = sha256(&seed);
    hex_encode(&digest[..16])
}

async fn write_packet<T: Serialize>(stream: &mut TcpStream, val: &T) -> Result<()> {
    let data = serde_json::to_vec(val)?;
    if data.len() > MAX_PAIR_FRAME {
        bail!("pairing packet too large");
    }
    stream.write_all(&(data.len() as u32).to_le_bytes()).await?;
    stream.write_all(&data).await?;
    stream.flush().await?;
    Ok(())
}

async fn read_packet<T: for<'de> Deserialize<'de>>(stream: &mut TcpStream) -> Result<T> {
    let mut len_buf = [0u8; 4];
    stream.read_exact(&mut len_buf).await?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > MAX_PAIR_FRAME {
        bail!("invalid pairing frame length: {len}");
    }
    let mut buf = vec![0u8; len];
    stream.read_exact(&mut buf).await?;
    Ok(serde_json::from_slice(&buf)?)
}

fn build_transcript(
    initiator_nonce: &str,
    responder_nonce: &str,
    initiator_cert: &[u8],
    responder_cert: &[u8],
    role: u8,
) -> Vec<u8> {
    let mut msg = Vec::with_capacity(64 + initiator_cert.len() + responder_cert.len());
    msg.extend_from_slice(b"tunakvm-custom-key-pair-v1|");
    msg.extend_from_slice(initiator_nonce.as_bytes());
    msg.push(b'|');
    msg.extend_from_slice(responder_nonce.as_bytes());
    msg.push(b'|');
    msg.extend_from_slice(initiator_cert);
    msg.extend_from_slice(responder_cert);
    msg.push(role);
    msg
}

async fn run_handshake(
    mut stream: TcpStream,
    own_cert: &[u8],
    own_name: &str,
    secret_key: &str,
    initiator: bool,
) -> std::result::Result<(Vec<u8>, String, u16), HandshakeErr> {
    let key = sha256(secret_key.trim().as_bytes());
    let own_nonce = generate_nonce_hex();
    let own_hello = HelloPacket {
        nonce_hex: own_nonce.clone(),
        computer_name: own_name.to_string(),
        listen_port: QUIC_DEFAULT_PORT,
        cert_hex: hex_encode(own_cert),
    };

    let peer_hello: HelloPacket = if initiator {
        write_packet(&mut stream, &own_hello)
            .await
            .map_err(|_| HandshakeErr::Transient)?;
        read_packet(&mut stream)
            .await
            .map_err(|_| HandshakeErr::Transient)?
    } else {
        let h = read_packet(&mut stream)
            .await
            .map_err(|_| HandshakeErr::Transient)?;
        write_packet(&mut stream, &own_hello)
            .await
            .map_err(|_| HandshakeErr::Transient)?;
        h
    };

    let peer_cert = hex_decode(&peer_hello.cert_hex)
        .map_err(|_| HandshakeErr::Transient)?;
    if peer_cert.len() < 32 {
        return Err(HandshakeErr::Transient);
    }

    let (init_nonce, resp_nonce, init_cert, resp_cert) = if initiator {
        (
            own_nonce.as_str(),
            peer_hello.nonce_hex.as_str(),
            own_cert,
            peer_cert.as_slice(),
        )
    } else {
        (
            peer_hello.nonce_hex.as_str(),
            own_nonce.as_str(),
            peer_cert.as_slice(),
            own_cert,
        )
    };

    let own_role = if initiator { 0u8 } else { 1u8 };
    let peer_role = if initiator { 1u8 } else { 0u8 };

    let own_mac = hmac_sha256(
        &key,
        &build_transcript(init_nonce, resp_nonce, init_cert, resp_cert, own_role),
    );
    let expected_peer_mac = hmac_sha256(
        &key,
        &build_transcript(init_nonce, resp_nonce, init_cert, resp_cert, peer_role),
    );

    let peer_proof: ProofPacket = if initiator {
        write_packet(
            &mut stream,
            &ProofPacket {
                mac_hex: hex_encode(&own_mac),
            },
        )
        .await
        .map_err(|_| HandshakeErr::Transient)?;
        read_packet(&mut stream)
            .await
            .map_err(|_| HandshakeErr::Transient)?
    } else {
        let p = read_packet(&mut stream)
            .await
            .map_err(|_| HandshakeErr::Transient)?;
        write_packet(
            &mut stream,
            &ProofPacket {
                mac_hex: hex_encode(&own_mac),
            },
        )
        .await
        .map_err(|_| HandshakeErr::Transient)?;
        p
    };

    let expected_hex = hex_encode(&expected_peer_mac);
    // 常量时间等价比较
    let mut diff = peer_proof.mac_hex.len() ^ expected_hex.len();
    for (a, b) in peer_proof.mac_hex.bytes().zip(expected_hex.bytes()) {
        diff |= (a ^ b) as usize;
    }
    if diff != 0 {
        return Err(HandshakeErr::KeyMismatch(
            "连接密钥不匹配，请确认两台电脑输入了完全相同的自定义密钥".into(),
        ));
    }

    Ok((peer_cert, peer_hello.computer_name, peer_hello.listen_port))
}

/// 确保本机设备身份证书（`device.der`）已初始化
pub fn ensure_local_identity(daemon_exe: &str, identity_dir: &Path) -> Result<Vec<u8>> {
    let cert_path = identity_dir.join("device.der");
    if cert_path.exists() {
        return std::fs::read(&cert_path).context("读取本机设备证书失败");
    }
    std::fs::create_dir_all(identity_dir)?;
    let cli_path = locate_cli(daemon_exe);
    if !cli_path.exists() {
        bail!("未找到同目录的 tunakvm-cli.exe，无法初始化本机身份证书");
    }
    let mut cmd = Command::new(&cli_path);
    cmd.args(["identity", &identity_dir.to_string_lossy()])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.output().context("调用 tunakvm-cli identity 失败")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("初始化本机身份失败: {}", err.trim());
    }
    std::fs::read(&cert_path).context("初始化后仍未读取到 device.der")
}

fn locate_cli(daemon_exe: &str) -> PathBuf {
    let base = Path::new(daemon_exe)
        .parent()
        .unwrap_or_else(|| Path::new("."));
    #[cfg(windows)]
    let name = "tunakvm-cli.exe";
    #[cfg(not(windows))]
    let name = "tunakvm-cli";
    base.join(name)
}

/// 使用「对方局域网 IP + 自定义连接密钥」执行异步双向互信配对：
/// - 取消旧版 25 秒短超时与 3 次配对锁死限制，提供最长 120 秒等待窗口；
/// - 后台每 1 秒自动探测对方 24873 端口并同时监听入站连接，任意先后顺序点击「立即连接并保存」后 3 秒内完成双向证书交换。
pub async fn pair_with_custom_key(
    daemon_exe: &str,
    config_path: &str,
    target_ip_raw: &str,
    secret_key: &str,
    alias: Option<String>,
) -> Result<KeyPairOutcome> {
    let clean_ip = target_ip_raw
        .trim()
        .split(':')
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if clean_ip.is_empty() {
        bail!("请输入对方电脑的局域网 IP 地址");
    }
    if secret_key.trim().is_empty() {
        bail!("请输入自定义连接密钥");
    }

    // 取消上一次可能残留的配对会话，确保 24873 端口立即可用
    let hub = cancel_hub();
    let my_gen = hub.gen.fetch_add(1, Ordering::SeqCst) + 1;
    hub.notify.notify_waiters();
    tokio::time::sleep(Duration::from_millis(80)).await;

    let cfg_path = PathBuf::from(config_path);
    let cfg_dir = cfg_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let identity_dir = cfg_dir.join(".identity");
    let own_cert = ensure_local_identity(daemon_exe, &identity_dir)?;
    let own_name = crate::system::get_local_host_info().computer_name;

    let connect_addr: SocketAddr = format!("{clean_ip}:{PAIR_TCP_PORT}")
        .parse()
        .context("对方局域网 IP 格式不正确，例如 192.168.1.20")?;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(PAIR_TIMEOUT_SECS);

    let secret_init = secret_key.to_string();
    let own_cert_init = own_cert.clone();
    let own_name_init = own_name.clone();

    let initiator_fut = async move {
        loop {
            if tokio::time::Instant::now() >= deadline {
                bail!("等待对方连接超时（120 秒），请确认另一台电脑已点击「立即连接并保存」且处于同一局域网");
            }
            let iter_start = tokio::time::Instant::now();
            if let Ok(Ok(stream)) =
                tokio::time::timeout(Duration::from_secs(2), TcpStream::connect(connect_addr)).await
            {
                match tokio::time::timeout(
                    Duration::from_secs(8),
                    run_handshake(stream, &own_cert_init, &own_name_init, &secret_init, true),
                )
                .await
                {
                    Ok(Ok(res)) => return Ok(res),
                    Ok(Err(HandshakeErr::KeyMismatch(msg))) => bail!(msg),
                    Ok(Err(HandshakeErr::Transient)) | Err(_) => {}
                }
            }
            let elapsed = iter_start.elapsed();
            if elapsed < Duration::from_millis(PROBE_INTERVAL_MS) {
                tokio::time::sleep(Duration::from_millis(PROBE_INTERVAL_MS) - elapsed).await;
            }
        }
    };

    let secret_resp = secret_key.to_string();
    let own_cert_resp = own_cert.clone();
    let own_name_resp = own_name.clone();

    let responder_fut = async move {
        let listener = loop {
            if tokio::time::Instant::now() >= deadline {
                bail!("等待对方接入超时（120 秒）");
            }
            match TcpListener::bind(("0.0.0.0", PAIR_TCP_PORT)).await {
                Ok(l) => break l,
                Err(_) => tokio::time::sleep(Duration::from_millis(500)).await,
            }
        };
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                bail!("等待对方接入超时（120 秒）");
            }
            let accepted = match tokio::time::timeout(remaining, listener.accept()).await {
                Ok(Ok((stream, _))) => stream,
                Ok(Err(_)) => {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    continue;
                }
                Err(_) => bail!("等待对方接入超时（120 秒）"),
            };
            match tokio::time::timeout(
                Duration::from_secs(8),
                run_handshake(accepted, &own_cert_resp, &own_name_resp, &secret_resp, false),
            )
            .await
            {
                Ok(Ok(res)) => return Ok(res),
                Ok(Err(HandshakeErr::KeyMismatch(msg))) => bail!(msg),
                Ok(Err(HandshakeErr::Transient)) | Err(_) => continue,
            }
        }
    };

    let cancel_fut = async move {
        loop {
            if hub.gen.load(Ordering::SeqCst) != my_gen {
                break;
            }
            hub.notify.notified().await;
        }
    };

    let (peer_cert, remote_computer_name, peer_port) = tokio::select! {
        _ = cancel_fut => bail!("已取消本次配对等待"),
        res = initiator_fut => res?,
        res = responder_fut => res?,
    };

    let peer_fp = cert_fingerprint(&peer_cert);
    let peer_addr = format!("{clean_ip}:{peer_port}");
    let display_name = alias
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            if remote_computer_name.trim().is_empty() {
                format!("电脑 {clean_ip}")
            } else {
                remote_computer_name
            }
        });

    let cert_path = crate::daemon::enroll_trusted_peer(
        config_path,
        &peer_addr,
        &peer_fp,
        &peer_cert,
        Some(&display_name),
    )?;

    Ok(KeyPairOutcome {
        peer_id: peer_fp,
        peer_name: display_name,
        peer_address: peer_addr,
        cert_path,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_and_hmac_vectors() {
        // FIPS 180-4 "abc"
        assert_eq!(
            hex_encode(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        // RFC 4231 Test Case 2: key = "Jefe", data = "what do ya want for nothing?"
        assert_eq!(
            hex_encode(&hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }
}
