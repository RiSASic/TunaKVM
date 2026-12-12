//! Explicit bounded enrollment only. SPAKE2 protects a pairing code or custom key;
//! key confirmation binds the encrypted channel's two actual certificates.
use super::transport::*;
use anyhow::{bail, Context, Result};
use hmac::{Hmac, Mac};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{pki_types::*, DigitallySignedStruct, DistinguishedName, SignatureScheme};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use spake2::{Ed25519Group, Identity, Password, Spake2};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
#[derive(Debug)]
struct PairingVerifier;

fn signature(
    message: &[u8],
    cert: &CertificateDer<'_>,
    dss: &DigitallySignedStruct,
) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
    rustls::crypto::verify_tls13_signature(
        message,
        cert,
        dss,
        &provider().signature_verification_algorithms,
    )
}
impl ServerCertVerifier for PairingVerifier {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS1.2 disabled".into()))
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        signature(m, c, d)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}
impl ClientCertVerifier for PairingVerifier {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
    fn verify_client_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: UnixTime,
    ) -> std::result::Result<ClientCertVerified, rustls::Error> {
        Ok(ClientCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        ServerCertVerifier::verify_tls12_signature(self, m, c, d)
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        signature(m, c, d)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}
fn endpoint_pair(addr: SocketAddr, cert: &[u8], key: &[u8]) -> Result<quinn::Endpoint> {
    let chain = || vec![CertificateDer::from(cert.to_vec())];
    let keys = || PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.to_vec()));
    let mut s = rustls::ServerConfig::builder_with_provider(Arc::new(provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_client_cert_verifier(Arc::new(PairingVerifier))
        .with_single_cert(chain(), keys())?;
    s.alpn_protocols = vec![b"tunakvm/pair/1".to_vec()];
    let mut e = quinn::Endpoint::server(
        quinn::ServerConfig::with_crypto(Arc::new(
            quinn::crypto::rustls::QuicServerConfig::try_from(s)?,
        )),
        addr,
    )?;
    let mut c = rustls::ClientConfig::builder_with_provider(Arc::new(provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PairingVerifier))
        .with_client_auth_cert(chain(), keys())?;
    c.alpn_protocols = vec![b"tunakvm/pair/1".to_vec()];
    e.set_default_client_config(quinn::ClientConfig::new(Arc::new(
        quinn::crypto::rustls::QuicClientConfig::try_from(c)?,
    )));
    Ok(e)
}
pub fn random_code() -> Result<String> {
    use ring::rand::{SecureRandom, SystemRandom};
    let mut n = [0; 4];
    SystemRandom::new()
        .fill(&mut n)
        .map_err(|_| anyhow::anyhow!("random pairing code generation failed"))?;
    Ok(format!("{:06}", u32::from_le_bytes(n) % 1_000_000))
}
async fn exchange(
    c: &quinn::Connection,
    own_cert: &[u8],
    code: &str,
    initiator: bool,
) -> Result<Vec<u8>> {
    if !((code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()))
        || ((8..=128).contains(&code.len()) && !code.chars().any(char::is_control)))
    {
        bail!(
            "pairing secret requires six digits or 8..128 UTF-8 bytes without control characters"
        );
    }
    let identity = c
        .peer_identity()
        .context("no pairing certificate")?
        .downcast::<Vec<CertificateDer<'static>>>()
        .map_err(|_| anyhow::anyhow!("pair certificate type"))?;
    let peer = identity.first().context("empty certificate")?.to_vec();
    let (mut w, mut r) = if initiator {
        c.open_bi().await?
    } else {
        c.accept_bi().await?
    };
    let password = Password::new(code.as_bytes());
    let a = Identity::new(b"tunakvm-pair-initiator-v1");
    let b = Identity::new(b"tunakvm-pair-listener-v1");
    let (state, msg) = if initiator {
        Spake2::<Ed25519Group>::start_a(&password, &a, &b)
    } else {
        Spake2::<Ed25519Group>::start_b(&password, &a, &b)
    };
    write_frame(&mut w, &msg).await?;
    let other: Vec<u8> = read_frame(&mut r).await?;
    let secret = state
        .finish(&other)
        .map_err(|_| anyhow::anyhow!("SPAKE2 exchange rejected"))?;
    let mut transcript = b"tunakvm-pair-confirm-v1".to_vec();
    if initiator {
        transcript.extend_from_slice(own_cert);
        transcript.extend_from_slice(&peer);
    } else {
        transcript.extend_from_slice(&peer);
        transcript.extend_from_slice(own_cert);
    }
    let proof = |role: u8| -> Result<Vec<u8>> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&secret)?;
        mac.update(&transcript);
        mac.update(&[role]);
        Ok(mac.finalize().into_bytes().to_vec())
    };
    write_frame(&mut w, &proof(if initiator { 0 } else { 1 })?).await?;
    let remote: Vec<u8> = read_frame(&mut r).await?;
    let mut mac = Hmac::<Sha256>::new_from_slice(&secret)?;
    mac.update(&transcript);
    mac.update(&[if initiator { 1 } else { 0 }]);
    mac.verify_slice(&remote)
        .map_err(|_| anyhow::anyhow!("pairing code or channel binding mismatch"))?;
    // Reliable acknowledgement before tearing down enrollment transport.
    write_frame(&mut w, &true).await?;
    let _ = w.finish();
    let ack: bool = read_frame(&mut r).await?;
    if !ack {
        bail!("pair acknowledgement rejected");
    }
    let _ = tokio::time::timeout(Duration::from_millis(250), w.stopped()).await;
    Ok(peer)
}
pub async fn listen(addr: SocketAddr, cert: &[u8], key: &[u8], code: &str) -> Result<Vec<u8>> {
    let e = endpoint_pair(addr, cert, key)?;
    let outcome = tokio::time::timeout(Duration::from_secs(120), async {
        loop {
            let incoming = e.accept().await.context("pair endpoint closed")?;
            let result = tokio::time::timeout(Duration::from_secs(15), async {
                let c = incoming.await?;
                exchange(&c, cert, code, false).await
            })
            .await;
            if let Ok(Ok(peer)) = result {
                return Ok(peer);
            }
        }
    })
    .await;
    tokio::time::sleep(Duration::from_millis(250)).await;
    e.close(0u32.into(), b"pairing complete");
    outcome?
}
pub async fn connect(addr: SocketAddr, cert: &[u8], key: &[u8], code: &str) -> Result<Vec<u8>> {
    if !((code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()))
        || ((8..=128).contains(&code.len()) && !code.chars().any(char::is_control)))
    {
        bail!(
            "pairing secret requires six digits or 8..128 UTF-8 bytes without control characters"
        );
    }
    let e = endpoint_pair("0.0.0.0:0".parse()?, cert, key)?;
    let result = tokio::time::timeout(Duration::from_secs(120), async {
        loop {
            let attempt = tokio::time::timeout(Duration::from_secs(10), async {
                let c = e.connect(addr, "tunakvm")?.await?;
                exchange(&c, cert, code, true).await
            })
            .await;
            match attempt {
                Ok(Ok(peer)) => return Ok::<Vec<u8>, anyhow::Error>(peer),
                Ok(Err(err))
                    if err
                        .to_string()
                        .contains("pairing code or channel binding mismatch") =>
                {
                    return Err(err);
                }
                _ => {}
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    })
    .await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    e.close(0u32.into(), b"pairing complete");
    result?
}

#[derive(Debug, Serialize, Deserialize)]
struct TcpHelloPacket {
    nonce_hex: String,
    computer_name: String,
    listen_port: u16,
    cert_hex: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct TcpProofPacket {
    mac_hex: String,
}

async fn tcp_write_packet<T: Serialize>(stream: &mut TcpStream, val: &T) -> Result<()> {
    let data = serde_json::to_vec(val)?;
    if data.len() > 64 * 1024 {
        bail!("pairing packet too large");
    }
    stream.write_all(&(data.len() as u32).to_le_bytes()).await?;
    stream.write_all(&data).await?;
    stream.flush().await?;
    Ok(())
}

async fn tcp_read_packet<T: for<'de> Deserialize<'de>>(stream: &mut TcpStream) -> Result<T> {
    let mut len_buf = [0u8; 4];
    stream.read_exact(&mut len_buf).await?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > 64 * 1024 {
        bail!("invalid pairing frame length: {len}");
    }
    let mut buf = vec![0u8; len];
    stream.read_exact(&mut buf).await?;
    Ok(serde_json::from_slice(&buf)?)
}

fn tcp_pair_transcript(
    init_nonce: &str,
    resp_nonce: &str,
    init_cert: &[u8],
    resp_cert: &[u8],
    role: u8,
) -> Vec<u8> {
    let mut msg = Vec::with_capacity(64 + init_cert.len() + resp_cert.len());
    msg.extend_from_slice(b"tunakvm-custom-key-pair-v1|");
    msg.extend_from_slice(init_nonce.as_bytes());
    msg.push(b'|');
    msg.extend_from_slice(resp_nonce.as_bytes());
    msg.push(b'|');
    msg.extend_from_slice(init_cert);
    msg.extend_from_slice(resp_cert);
    msg.push(role);
    msg
}

async fn tcp_pair_handshake(
    mut stream: TcpStream,
    own_cert: &[u8],
    own_name: &str,
    secret_key: &str,
    initiator: bool,
) -> Result<(Vec<u8>, String, u16)> {
    use ring::rand::{SecureRandom, SystemRandom};
    let mut nonce_bytes = [0u8; 16];
    SystemRandom::new()
        .fill(&mut nonce_bytes)
        .map_err(|_| anyhow::anyhow!("nonce generation failed"))?;
    let own_nonce = hex::encode(nonce_bytes);
    let own_hello = TcpHelloPacket {
        nonce_hex: own_nonce.clone(),
        computer_name: own_name.to_string(),
        listen_port: 24872,
        cert_hex: hex::encode(own_cert),
    };
    let peer_hello: TcpHelloPacket = if initiator {
        tcp_write_packet(&mut stream, &own_hello).await?;
        tcp_read_packet(&mut stream).await?
    } else {
        let h = tcp_read_packet(&mut stream).await?;
        tcp_write_packet(&mut stream, &own_hello).await?;
        h
    };
    let peer_cert = hex::decode(&peer_hello.cert_hex).context("invalid peer cert_hex")?;
    if peer_cert.len() < 32 {
        bail!("peer certificate too short");
    }
    let key = Sha256::digest(secret_key.trim().as_bytes());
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
    let mut mac_own = Hmac::<Sha256>::new_from_slice(&key)?;
    mac_own.update(&tcp_pair_transcript(
        init_nonce, resp_nonce, init_cert, resp_cert, own_role,
    ));
    let own_mac_hex = hex::encode(mac_own.finalize().into_bytes());

    let mut mac_exp = Hmac::<Sha256>::new_from_slice(&key)?;
    mac_exp.update(&tcp_pair_transcript(
        init_nonce, resp_nonce, init_cert, resp_cert, peer_role,
    ));
    let expected_hex = hex::encode(mac_exp.finalize().into_bytes());

    let peer_proof: TcpProofPacket = if initiator {
        tcp_write_packet(&mut stream, &TcpProofPacket { mac_hex: own_mac_hex }).await?;
        tcp_read_packet(&mut stream).await?
    } else {
        let p = tcp_read_packet(&mut stream).await?;
        tcp_write_packet(&mut stream, &TcpProofPacket { mac_hex: own_mac_hex }).await?;
        p
    };

    let mut diff = peer_proof.mac_hex.len() ^ expected_hex.len();
    for (a, b) in peer_proof.mac_hex.bytes().zip(expected_hex.bytes()) {
        diff |= (a ^ b) as usize;
    }
    if diff != 0 {
        bail!("pairing code or channel binding mismatch: 连接密钥不匹配");
    }
    Ok((peer_cert, peer_hello.computer_name, peer_hello.listen_port))
}

/// Wire-compatible with Desktop UI `tunakvm-custom-key-pair-v1` (TCP 24873).
/// Concurrently dials `addr` and listens on TCP 24873 so either side can initiate first.
pub async fn pair_custom_key_tcp(
    addr: SocketAddr,
    own_cert: &[u8],
    own_name: &str,
    secret_key: &str,
) -> Result<(Vec<u8>, String, u16)> {
    let secret_a = secret_key.to_string();
    let cert_a = own_cert.to_vec();
    let name_a = own_name.to_string();
    let dial_fut = async move {
        loop {
            if let Ok(Ok(stream)) =
                tokio::time::timeout(Duration::from_secs(2), TcpStream::connect(addr)).await
            {
                match tokio::time::timeout(
                    Duration::from_secs(8),
                    tcp_pair_handshake(stream, &cert_a, &name_a, &secret_a, true),
                )
                .await
                {
                    Ok(Ok(res)) => return Ok::<_, anyhow::Error>(res),
                    Ok(Err(e)) if e.to_string().contains("mismatch") => return Err(e),
                    _ => {}
                }
            }
            tokio::time::sleep(Duration::from_millis(800)).await;
        }
    };

    let secret_b = secret_key.to_string();
    let cert_b = own_cert.to_vec();
    let name_b = own_name.to_string();
    let listen_fut = async move {
        let Ok(listener) = TcpListener::bind(("0.0.0.0", addr.port())).await else {
            return std::future::pending::<Result<(Vec<u8>, String, u16)>>().await;
        };
        loop {
            if let Ok((stream, _)) = listener.accept().await {
                match tokio::time::timeout(
                    Duration::from_secs(8),
                    tcp_pair_handshake(stream, &cert_b, &name_b, &secret_b, false),
                )
                .await
                {
                    Ok(Ok(res)) => return Ok(res),
                    Ok(Err(e)) if e.to_string().contains("mismatch") => return Err(e),
                    _ => {}
                }
            }
        }
    };

    tokio::select! {
        r = dial_fut => r,
        r = listen_fut => r,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    async fn attempt(
        code_a: &str,
        code_b: &str,
        wrong_binding: bool,
    ) -> Result<(Result<Vec<u8>>, Result<Vec<u8>>)> {
        let (a, ak) = generate_identity()?;
        let (b, bk) = generate_identity()?;
        let ea = endpoint_pair("127.0.0.1:0".parse()?, &a, &ak)?;
        let eb = endpoint_pair("127.0.0.1:0".parse()?, &b, &bk)?;
        let ca = ea.connect(eb.local_addr()?, "tunakvm")?;
        let cb = async { eb.accept().await.unwrap().await };
        let (ca, cb) = tokio::join!(ca, cb);
        let ca = ca?;
        let cb = cb?;
        let bound = if wrong_binding {
            b"substituted certificate".as_slice()
        } else {
            a.as_slice()
        };
        let result = tokio::time::timeout(Duration::from_secs(3), async {
            tokio::join!(
                exchange(&ca, bound, code_a, true),
                exchange(&cb, &b, code_b, false)
            )
        })
        .await?;
        ea.close(0u32.into(), b"test");
        eb.close(0u32.into(), b"test");
        Ok(result)
    }
    #[tokio::test]
    async fn pake_authenticates_code_and_channel_binding() -> Result<()> {
        let (a, b) = attempt("123456", "123456", false).await?;
        assert!(a.is_ok() && b.is_ok());
        let (a, b) = attempt("123456", "654321", false).await?;
        assert!(a.is_err() && b.is_err());
        let (a, b) = attempt("123456", "123456", true).await?;
        assert!(a.is_err() && b.is_err());
        Ok(())
    }
}
